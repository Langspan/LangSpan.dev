//! One client connection, on the owner-only local endpoint (a Unix socket,
//! or a named pipe on Windows: `endpoint`) or the WebSocket (ADR 0043,
//! "Transport"). A socket connection carries one request and its
//! answer, as every hook sends. One whose request is `subscribe`, and
//! every WebSocket connection, is held: it carries requests, their
//! answers and the frames pushed to its subscriptions until the client
//! closes it.

use super::endpoint::{EndpointReader, EndpointWriter, Listener};
use super::index_worker::{TRANSFER_WAIT, is_transfer};
use super::subscriptions::{Hub, Open, QUEUE_FRAMES, Subscribe, resync_line};
use super::unix::{Activity, Config, Job, error, unsupported_version};
use super::websocket;
use crate::protocol::{
    self, Capabilities, Link, MAX_FRAME_BYTES, PROTOCOL_VERSION, Request, SUBSCRIPTIONS,
    SubscribeCommand, SubscribeRequest,
};
use crate::store::EventReader;
use langspan_core::{Command, ErrorCode, Outcome, Subscription, validate_request_id};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc as queue, oneshot},
    time::timeout,
};

/// Held connections, on either listener. Each holds one of these instead
/// of a request slot, so subscribers never crowd out the hooks; `held` in
/// `Context` starts with this many.
pub(super) const MAX_HELD: usize = 64;
/// Subscriptions on one held connection.
pub(super) const PER_CONNECTION: usize = 64;
/// Files watched as one subscription's dependents.
const MAX_DEPENDENTS: usize = 256;

/// What every connection needs, cloned into each.
#[derive(Clone)]
pub(super) struct Context {
    pub(super) sender: mpsc::SyncSender<Job>,
    pub(super) config: Config,
    pub(super) directory: PathBuf,
    pub(super) hub: Hub,
    pub(super) slots: Arc<Semaphore>,
    pub(super) held: Arc<Semaphore>,
    pub(super) activity: Activity,
}

impl Context {
    pub(super) fn new(
        sender: mpsc::SyncSender<Job>,
        config: Config,
        directory: PathBuf,
        hub: Hub,
        (slots, held): (Arc<Semaphore>, Arc<Semaphore>),
        activity: Activity,
    ) -> Self {
        Self {
            sender,
            config,
            directory,
            hub,
            slots,
            held,
            activity,
        }
    }
}

/// Accepts the owner's connections on the local endpoint for ever.
pub(super) async fn accept_socket(
    mut listener: Listener,
    context: Context,
) -> Result<(), crate::Error> {
    loop {
        let accepted = listener.accept().await?;
        context.activity.touch();
        let Some(stream) = accepted else {
            continue;
        };
        let Ok(permit) = context.slots.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let context = context.clone();
        tokio::spawn(async move {
            serve_socket(stream, permit, &context).await;
            context.activity.touch();
        });
    }
}

/// Why a request frame could not be read.
enum ReadFailure {
    Frame(io::Error),
    Timeout,
}

/// One newline-terminated frame of at most `MAX_FRAME_BYTES`; `None` at the
/// end of the stream.
pub(super) async fn read_line(
    reader: &mut BufReader<EndpointReader>,
) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    (&mut *reader)
        .take((MAX_FRAME_BYTES + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .await?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.len() > MAX_FRAME_BYTES || bytes.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected newline-terminated JSON <=64 KiB",
        ));
    }
    Ok(Some(bytes))
}

async fn serve_socket(
    (reader, mut writer): (EndpointReader, EndpointWriter),
    permit: OwnedSemaphorePermit,
    context: &Context,
) {
    let io_timeout = Duration::from_millis(context.config.io_timeout_ms);
    let mut reader = BufReader::new(reader);
    let read = match timeout(io_timeout, read_line(&mut reader)).await {
        Ok(Ok(Some(bytes))) => Ok(bytes),
        Ok(Ok(None)) => Err(ReadFailure::Frame(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected newline-terminated JSON <=64 KiB",
        ))),
        Ok(Err(e)) => Err(ReadFailure::Frame(e)),
        Err(_) => Err(ReadFailure::Timeout),
    };
    if let Ok(bytes) = &read
        && is_subscribe(bytes)
    {
        drop(permit);
        let first = bytes.clone();
        let Ok(held) = context.held.clone().try_acquire_owned() else {
            let full = refusal(&first, ErrorCode::SubscriptionsFull, full_message());
            let _ = timeout(io_timeout, writer.write_all(&full)).await;
            return;
        };
        let frames = (Reader::Socket(reader), Writer::Socket(writer));
        hold(frames, held, Some(first), context).await;
        return;
    }
    // A `langspan mcp` process listening for pushed messages (ADR 0048).
    if let Ok(bytes) = &read
        && super::subscriptions::relay::is_listen(bytes)
    {
        drop(permit);
        let Ok(held) = context.held.clone().try_acquire_owned() else {
            let full = refusal(bytes, ErrorCode::SubscriptionsFull, full_message());
            let _ = timeout(io_timeout, writer.write_all(&full)).await;
            return;
        };
        let relay = (bytes.as_slice(), &context.hub.1, io_timeout);
        super::subscriptions::relay::listen(reader, writer, held, relay).await;
        return;
    }
    if let Ok(bytes) = &read
        && is_batch(bytes)
    {
        serve_batch(reader, writer, bytes.clone(), permit, context).await;
        return;
    }
    let bytes = answer(read, context).await;
    let _ = timeout(io_timeout, writer.write_all(&bytes)).await;
}

/// Distinguishes one batched connection from another inside the owner actor.
static NEXT_BATCH_OWNER: AtomicU64 = AtomicU64::new(1);

enum BatchPhase {
    Call(Box<Request>),
    Pause,
    Finish,
}

fn is_batch(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Envelope {
        op: String,
    }
    serde_json::from_slice::<Envelope>(bytes).is_ok_and(|frame| frame.op == "batch")
}

fn batch_phase(bytes: &[u8]) -> Option<BatchPhase> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Frame {
        op: String,
        phase: String,
        request: Option<Request>,
    }
    let frame = serde_json::from_slice::<Frame>(bytes).ok()?;
    if frame.op != "batch" {
        return None;
    }
    match (frame.phase.as_str(), frame.request) {
        ("call", Some(request)) => Some(BatchPhase::Call(Box::new(request))),
        ("pause", None) => Some(BatchPhase::Pause),
        ("finish", None) => Some(BatchPhase::Finish),
        _ => None,
    }
}

fn batch_ack(reply: &crate::protocol::Response, can_commit: bool) -> Vec<u8> {
    let payload = match &reply.outcome {
        Outcome::Error { code, message } => serde_json::json!({
            "ok": false,
            "committed": false,
            "code": code,
            "message": message,
        }),
        _ => serde_json::json!({
            "ok": true,
            "committed": can_commit && reply.replayed,
        }),
    };
    protocol::encode(&payload).unwrap_or_default()
}

fn enqueue_abort(context: &Context, owner: u64) {
    let (tx, _rx) = oneshot::channel();
    let job = super::unix::hook_batch::job(
        Request::new(String::from("batch-abort"), Command::Status),
        tx,
        super::unix::BatchStep::Abort(owner),
    );
    if let Err(mpsc::TrySendError::Full(job)) = context.sender.try_send(job) {
        let sender = context.sender.clone();
        tokio::task::spawn_blocking(move || {
            let _ = sender.send(job);
        });
    }
}

async fn submit_batch(
    context: &Context,
    request: Request,
    step: super::unix::BatchStep,
) -> crate::protocol::Response {
    let id = request.request_id.clone();
    let (tx, rx) = oneshot::channel();
    let wait = Duration::from_millis(context.config.request_timeout_ms);
    match context
        .sender
        .try_send(super::unix::hook_batch::job(request, tx, step))
    {
        Ok(()) => match timeout(wait, rx).await {
            Ok(Ok(reply)) => reply,
            _ => error(
                id,
                0,
                ErrorCode::CoordinationUnavailable,
                "request outcome is unknown; retry the identical request ID",
            ),
        },
        Err(_) => error(
            id,
            0,
            ErrorCode::CoordinationUnavailable,
            "coordinator queue unavailable; retry the identical request ID",
        ),
    }
}

/// The hook's requests, optional pause, and finish, on one connection.
/// The permit stays held so the hook keeps its request slot. Any drop,
/// timeout or malformed frame before finish discards the staged commands.
async fn serve_batch(
    mut reader: BufReader<EndpointReader>,
    mut writer: EndpointWriter,
    first: Vec<u8>,
    _permit: OwnedSemaphorePermit,
    context: &Context,
) {
    let owner = NEXT_BATCH_OWNER.fetch_add(1, Ordering::Relaxed);
    let io_timeout = Duration::from_millis(context.config.io_timeout_ms);
    let mut pending = Some(first);
    loop {
        let bytes = match pending.take() {
            Some(bytes) => bytes,
            None => match timeout(io_timeout, read_line(&mut reader)).await {
                Ok(Ok(Some(bytes))) => bytes,
                _ => {
                    enqueue_abort(context, owner);
                    return;
                }
            },
        };
        match batch_phase(&bytes) {
            Some(BatchPhase::Call(request)) => {
                let mut request = *request;
                let asked = request.version;
                let named = request.capabilities.clone();
                let mut reply =
                    if !(protocol::OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&asked) {
                        error(
                            request.request_id,
                            0,
                            ErrorCode::UnsupportedVersion,
                            unsupported_version(),
                        )
                    } else {
                        crate::text::redact::redact_command(&mut request.command);
                        submit_batch(context, request, super::unix::BatchStep::Call(owner)).await
                    };
                let encode_version = if protocol::answers(asked) {
                    asked
                } else {
                    PROTOCOL_VERSION
                };
                reply.version = encode_version;
                let granted = protocol::Capabilities::negotiate(encode_version, named.as_deref());
                let frame = protocol::encode_chained(
                    granted,
                    named.as_deref(),
                    &reply,
                    &BTreeMap::new(),
                )
                .or_else(|_| {
                    let mut too_large = error(
                        reply.request_id,
                        reply.generation,
                        ErrorCode::ResponseTooLarge,
                        "response exceeds 64 KiB; reduce the event page size, or page the state with `status --all`",
                    );
                    too_large.version = encode_version;
                    protocol::encode(&too_large)
                })
                .unwrap_or_default();
                if timeout(io_timeout, writer.write_all(&frame)).await.is_err() {
                    enqueue_abort(context, owner);
                    return;
                }
            }
            Some(BatchPhase::Pause) => {
                let reply = submit_batch(
                    context,
                    Request::new(String::from("batch-pause"), Command::Status),
                    super::unix::BatchStep::Pause(owner),
                )
                .await;
                let ok = !matches!(reply.outcome, Outcome::Error { .. });
                let frame = batch_ack(&reply, false);
                let _ = timeout(io_timeout, writer.write_all(&frame)).await;
                if !ok {
                    enqueue_abort(context, owner);
                    return;
                }
            }
            Some(BatchPhase::Finish) => {
                let reply = submit_batch(
                    context,
                    Request::new(String::from("batch-finish"), Command::Status),
                    super::unix::BatchStep::Finish(owner),
                )
                .await;
                let frame = batch_ack(&reply, true);
                let _ = timeout(io_timeout, writer.write_all(&frame)).await;
                return;
            }
            None => {
                let reply = error(
                    String::new(),
                    0,
                    ErrorCode::InvalidRequest,
                    invalid_request(),
                );
                let frame = protocol::encode(&reply).unwrap_or_default();
                let _ = timeout(io_timeout, writer.write_all(&frame)).await;
                enqueue_abort(context, owner);
                return;
            }
        }
    }
}

fn full_message() -> String {
    format!(
        "the coordinator holds {MAX_HELD} open connections already; close one, or read events with `events --after` instead"
    )
}

/// Whether a frame asks to subscribe. Only its `op` is read here.
fn is_subscribe(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Op {
        op: String,
    }
    #[derive(Deserialize)]
    struct Envelope {
        command: Op,
    }
    serde_json::from_slice::<Envelope>(bytes).is_ok_and(|frame| frame.command.op == "subscribe")
}

/// Why a request that does not parse as a typed request is refused.
fn invalid_request() -> String {
    format!(
        "expected a typed request of protocol version {} to {PROTOCOL_VERSION}; unknown fields are rejected, so send only the fields that version defines",
        protocol::OLDEST_PROTOCOL_VERSION
    )
}

/// Why `command` is refused, when it is an owner grant and the owner's
/// `config.json` doesn't allow owner grants now (issue #335, ADR 0039).
/// The file is read again for each one, so the owner turns the setting
/// on and off without a restart; a file that can't be read refuses.
pub(in crate::daemon) fn owner_grant_refusal(
    directory: &Path,
    command: &Command,
) -> Option<String> {
    let effect = langspan_core::owner_grant_effect(command)?;
    let path = directory.join("config.json");
    let path = path.display();
    match Config::read(directory) {
        Ok(Config {
            owner_grants: true, ..
        }) => None,
        Ok(_) => Some(format!(
            "this command {effect}, which needs the owner's own action: set \"owner_grants\": true in {path}, run the command again, then set it back to false"
        )),
        Err(error) => Some(format!(
            "this command {effect}, which needs \"owner_grants\": true in {path}, and that file could not be read ({error}); fix it, then run the command again"
        )),
    }
}

/// The answer frame to one request frame, from the state owner.
async fn answer(read: Result<Vec<u8>, ReadFailure>, context: &Context) -> Vec<u8> {
    let (sender, config, directory) = (&context.sender, &context.config, &context.directory);
    // Answered in the version the client asked in, and in that
    // version's shape; a request that does not parse, in the version it
    // names when the daemon answers that one.
    // So are the capabilities it named, of a request that does not
    // parse too, so that its client can ask again with those granted
    // (ADR 0037).
    let mut asked = PROTOCOL_VERSION;
    let mut named: Option<Vec<String>> = None;
    let mut reply = match read {
        Ok(bytes) => match serde_json::from_slice::<Request>(&bytes) {
            Ok(mut request) => 'reply: {
                asked = request.version;
                named.clone_from(&request.capabilities);
                // Clients redact before sending; a client that did not
                // still cannot have a secret recorded.
                crate::text::redact::redact_command(&mut request.command);
                let id = request.request_id.clone();
                if let Some(message) = owner_grant_refusal(directory, &request.command) {
                    eprintln!(
                        "{}",
                        serde_json::json!({"level":"warn","event":"owner_grant_refused","request_id":id})
                    );
                    break 'reply error(id, 0, ErrorCode::OwnerGrantOff, message);
                }
                let transfer = is_transfer(&request.command);
                let (tx, rx) = oneshot::channel();
                match sender.try_send(Job::new(request, tx)) {
                    Ok(()) => {
                        let wait = if transfer {
                            TRANSFER_WAIT
                        } else {
                            Duration::from_millis(config.request_timeout_ms)
                        };
                        match timeout(wait, rx).await {
                            Ok(Ok(reply)) => reply,
                            _ => error(
                                id,
                                0,
                                ErrorCode::CoordinationUnavailable,
                                "request outcome is unknown; retry the identical request ID",
                            ),
                        }
                    }
                    Err(_) => error(
                        id,
                        0,
                        ErrorCode::CoordinationUnavailable,
                        "coordinator queue unavailable; retry the identical request ID",
                    ),
                }
            }
            Err(_) => {
                let request = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
                let field = |key| request.as_ref().and_then(|request| request.get(key));
                if let Some(version) = field("version")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|version| u16::try_from(version).ok())
                {
                    asked = version;
                }
                named = field("capabilities")
                    .and_then(|names| serde_json::from_value(names.clone()).ok());
                error(
                    String::new(),
                    0,
                    ErrorCode::InvalidRequest,
                    invalid_request(),
                )
            }
        },
        Err(ReadFailure::Frame(e)) => {
            error(String::new(), 0, ErrorCode::InvalidFrame, e.to_string())
        }
        Err(ReadFailure::Timeout) => error(
            String::new(),
            0,
            ErrorCode::ReadTimeout,
            "JSON request was not received before the I/O deadline",
        ),
    };
    if !protocol::answers(asked) {
        asked = PROTOCOL_VERSION;
    }
    reply.version = asked;
    let granted = protocol::Capabilities::negotiate(asked, named.as_deref());
    let links = match chain_links(directory, granted, &reply.outcome).await {
        Ok(links) => links,
        Err(why) => {
            let message = format!(
                "the event log's chain could not be read ({why}); retry the request, or ask without chained_events"
            );
            reply = error(
                reply.request_id,
                reply.generation,
                ErrorCode::StorageError,
                message,
            );
            reply.version = asked;
            BTreeMap::new()
        }
    };
    let bytes = protocol::encode_chained(granted, named.as_deref(), &reply, &links).or_else(|_| {
        let mut too_large = error(
            reply.request_id,
            reply.generation,
            ErrorCode::ResponseTooLarge,
            "response exceeds 64 KiB; reduce the event page size, or page the state with `status --all`",
        );
        too_large.version = asked;
        protocol::encode(&too_large)
    });
    bytes.unwrap_or_default()
}

/// The chain's link of each event of `outcome`'s page, for a client
/// granted `chained_events` (ADR 0043, "The audit log"), read beside the
/// state owner as a subscription's events are: a row is never changed once
/// chained, so a read after the page's sees the same links.
async fn chain_links(
    directory: &Path,
    granted: Capabilities,
    outcome: &Outcome,
) -> Result<BTreeMap<u64, Link>, crate::Error> {
    let Outcome::Events { events } = outcome else {
        return Ok(BTreeMap::new());
    };
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Ok(BTreeMap::new());
    };
    if !granted.has("chained_events") {
        return Ok(BTreeMap::new());
    }
    let (first, last, path) = (first.seq, last.seq, directory.join("state.sqlite3"));
    let read = tokio::task::spawn_blocking(move || EventReader::open(&path)?.links(first, last));
    read.await?
}

/// A frame read from a held connection.
pub(super) enum Incoming {
    Text(Vec<u8>),
    Ping(Vec<u8>),
    Closed,
}

/// A frame for a held connection: one line, or a WebSocket pong.
pub(super) enum Outgoing {
    Text(Vec<u8>),
    Pong(Vec<u8>),
}

pub(super) enum Reader {
    Socket(BufReader<EndpointReader>),
    Web(websocket::Reader),
}

impl Reader {
    async fn next(&mut self) -> io::Result<Incoming> {
        match self {
            Self::Socket(reader) => Ok(read_line(reader)
                .await?
                .map_or(Incoming::Closed, Incoming::Text)),
            Self::Web(reader) => reader.next().await,
        }
    }
}

pub(super) enum Writer {
    Socket(EndpointWriter),
    Web(websocket::Sender),
}

impl Writer {
    async fn send(&mut self, frame: &Outgoing) -> io::Result<()> {
        match (self, frame) {
            (Self::Socket(writer), Outgoing::Text(line)) => writer.write_all(line).await,
            (Self::Socket(_), Outgoing::Pong(_)) => Ok(()),
            (Self::Web(writer), frame) => writer.send(frame).await,
        }
    }

    async fn close(&mut self) {
        if let Self::Web(writer) = self {
            writer.close().await;
        }
    }
}

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// Serves a held connection until the client closes it, a write misses
/// the I/O timeout or the fan-out ends its stream with a resync.
pub(super) async fn hold(
    (mut reader, mut writer): (Reader, Writer),
    _held: OwnedSemaphorePermit,
    first: Option<Vec<u8>>,
    context: &Context,
) {
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    let io_timeout = Duration::from_millis(context.config.io_timeout_ms);
    let (answers, mut answered) = queue::channel::<Outgoing>(4);
    let (frames, mut queued) = queue::channel::<Vec<u8>>(QUEUE_FRAMES);
    let (resync, resynced) = oneshot::channel();
    let mut stream = Stream {
        connection,
        open: Some((frames, resync)),
        subscriptions: 0,
    };
    let read = async {
        let mut next = first;
        loop {
            let bytes = match next.take() {
                Some(bytes) => bytes,
                None => match reader.next().await {
                    Ok(Incoming::Text(bytes)) => bytes,
                    Ok(Incoming::Ping(payload)) => {
                        if answers.send(Outgoing::Pong(payload)).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Ok(Incoming::Closed) => break,
                    Err(e) => {
                        let line = answer(Err(ReadFailure::Frame(e)), context).await;
                        let _ = answers.send(Outgoing::Text(line)).await;
                        break;
                    }
                },
            };
            context.activity.touch();
            let line = if is_subscribe(&bytes) {
                subscribe(&bytes, &mut stream, context).await
            } else {
                Some(answer(Ok(bytes), context).await)
            };
            if let Some(line) = line
                && answers.send(Outgoing::Text(line)).await.is_err()
            {
                break;
            }
        }
    };
    let write = async {
        loop {
            let frame = tokio::select! {
                biased;
                Some(frame) = answered.recv() => frame,
                line = queued.recv() => match line {
                    Some(line) => Outgoing::Text(line),
                    None => break,
                },
            };
            // A write cut off by the timeout may have left part of a frame,
            // so nothing more is written: the client resumes from the last
            // `seq` it read, as after a restart.
            if !matches!(timeout(io_timeout, writer.send(&frame)).await, Ok(Ok(()))) {
                return;
            }
            context.activity.touch();
        }
        // The fan-out dropped the queue: it sent why first, unless it stopped.
        if let Ok((last_seq, reason)) = resynced.await {
            let line = resync_line(last_seq, reason);
            let _ = timeout(io_timeout, writer.send(&Outgoing::Text(line))).await;
        }
    };
    let read_ended = tokio::select! {
        () = read => true,
        () = write => false,
    };
    // The answer to the last request, or to a frame that did not read, is
    // still sent once the client stops writing.
    while read_ended && let Ok(frame) = answered.try_recv() {
        if !matches!(timeout(io_timeout, writer.send(&frame)).await, Ok(Ok(()))) {
            break;
        }
    }
    let _ = timeout(io_timeout, writer.close()).await;
}

/// A held connection's part in its subscriptions: the queue and resync
/// channel, until its first subscription hands them to the fan-out.
struct Stream {
    connection: u64,
    open: Option<Open>,
    subscriptions: usize,
}

/// An error answer to a frame that asked to subscribe, in the version and
/// under the request ID it names when it names them.
fn refusal(bytes: &[u8], code: impl Into<String>, message: impl Into<String>) -> Vec<u8> {
    let frame = serde_json::from_slice::<serde_json::Value>(bytes).ok();
    let field = |key| frame.as_ref().and_then(|frame| frame.get(key));
    let id = field("request_id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| validate_request_id(id).is_ok())
        .unwrap_or_default();
    let mut reply = error(id.into(), 0, code, message);
    reply.version = field("version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|version| u16::try_from(version).ok())
        .filter(|version| protocol::answers(*version))
        .unwrap_or(PROTOCOL_VERSION);
    protocol::encode(&reply).unwrap_or_default()
}

/// Opens a subscription on `stream`: `None` once the fan-out has queued
/// its `subscribed` frame, or the refusal to answer.
async fn subscribe(bytes: &[u8], stream: &mut Stream, context: &Context) -> Option<Vec<u8>> {
    let refuse = |code: ErrorCode, message: String| Some(refusal(bytes, code, message));
    let request: SubscribeRequest = match serde_json::from_slice(bytes) {
        Ok(request) => request,
        Err(e) => {
            return refuse(
                ErrorCode::InvalidRequest,
                format!(
                    "the subscribe request does not read ({e}); {}",
                    invalid_request()
                ),
            );
        }
    };
    if !protocol::answers(request.version) {
        return refuse(ErrorCode::UnsupportedVersion, unsupported_version());
    }
    if let Err(e) = validate_request_id(&request.request_id) {
        return refuse(ErrorCode::InvalidRequestId, e.message);
    }
    if !request
        .capabilities
        .iter()
        .any(|name| name == SUBSCRIPTIONS)
    {
        return refuse(
            ErrorCode::InvalidSubscription,
            format!("name the capability \"{SUBSCRIPTIONS}\" in `capabilities` to subscribe"),
        );
    }
    if stream.subscriptions == PER_CONNECTION {
        return refuse(
            ErrorCode::SubscriptionsFull,
            format!(
                "this connection holds {PER_CONNECTION} subscriptions already; open another connection"
            ),
        );
    }
    let SubscribeCommand::Subscribe {
        workspace_id,
        session_id,
        keys,
        dependents: depth,
        after_seq,
    } = request.command;
    if after_seq.is_some() && stream.open.is_none() {
        return refuse(
            ErrorCode::InvalidSubscription,
            "after_seq is for a connection's first subscription; open another connection to resume from another event".into(),
        );
    }
    let mut subscription = Subscription {
        workspace_id,
        session_id,
        keys,
        dependents: Vec::new(),
    };
    if let Err(e) = subscription.validate(depth) {
        return Some(refusal(bytes, e.code, e.message));
    }
    let truncated = match dependents(&context.directory, &subscription, depth).await {
        Ok((files, truncated)) => {
            subscription.dependents = files;
            truncated
        }
        Err(e) => return refuse(ErrorCode::IndexUnavailable, e.to_string()),
    };
    let granted = Capabilities::negotiate(request.version, Some(&request.capabilities));
    let (reply, replied) = oneshot::channel();
    let open = stream.open.take();
    let opened = open.is_some();
    let sent = context.hub.subscribe(Subscribe {
        connection: stream.connection,
        request_id: request.request_id,
        version: request.version,
        subscription,
        truncated,
        after_seq,
        granted,
        open,
        reply,
    });
    let wait = Duration::from_millis(context.config.request_timeout_ms);
    match (sent, timeout(wait, replied).await) {
        (Ok(()), Ok(Ok(Ok(())))) => {
            stream.subscriptions += 1;
            None
        }
        (Ok(()), Ok(Ok(Err(refused)))) => {
            // A refused first subscription hands the queue back.
            if opened {
                stream.open = refused.open;
            }
            refuse(refused.code, refused.message)
        }
        _ => refuse(
            ErrorCode::CoordinationUnavailable,
            "the subscriptions' fan-out did not answer; open a new connection and subscribe again"
                .into(),
        ),
    }
}

/// The files that depend on `subscription`'s keys through the source index,
/// up to `depth` edges, and whether a bound cut them.
async fn dependents(
    directory: &Path,
    subscription: &Subscription,
    depth: u8,
) -> Result<(Vec<String>, bool), crate::Error> {
    if depth == 0 {
        return Ok((Vec::new(), false));
    }
    let path = directory.join("graph.sqlite3");
    let workspace_id = subscription.workspace_id.clone();
    let mut paths: Vec<String> = subscription
        .keys
        .iter()
        .map(|pattern| pattern.key.path().to_owned())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    let unavailable = |e: &dyn std::fmt::Display| -> crate::Error {
        format!(
            "the source index could not be read for dependents ({e}); subscribe with \"dependents\": 0, or once `langspan graph status` shows the workspace indexed"
        )
        .into()
    };
    tokio::task::spawn_blocking(move || {
        let index = crate::graph::Index::open_reader(&path).map_err(|e| unavailable(&e))?;
        let deadline = Instant::now() + Duration::from_secs(1);
        let (mut files, mut truncated) = (Vec::<String>::new(), false);
        for from in &paths {
            let levels = index
                .impact_levels(&workspace_id, from, u32::from(depth), deadline)
                .map_err(|e| unavailable(&e))?;
            for level in levels {
                truncated |= level.truncated;
                for file in level.files {
                    if !paths.contains(&file.path) && !files.contains(&file.path) {
                        files.push(file.path);
                    }
                }
            }
        }
        truncated |= files.len() > MAX_DEPENDENTS;
        files.truncate(MAX_DEPENDENTS);
        Ok((files, truncated))
    })
    .await
    .map_err(|e| unavailable(&e))?
}
