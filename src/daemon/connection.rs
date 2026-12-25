//! One client connection, on the owner-only Unix socket (`endpoint`; ADR 0043,
//! "Transport"). A connection carries one request and its answer, as every
//! hook sends.

use super::endpoint::{EndpointReader, EndpointWriter, Listener};
use super::unix::{Activity, Config, Job, error, is_question, too_busy};
use crate::protocol::{self, Link, MAX_FRAME_BYTES, PROTOCOL_VERSION, Request, Response};
use crate::store::chain::read_links;
use langspan_core::{Command, ErrorCode, Outcome};
use rustix::process::{Resource, getrlimit};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::oneshot,
    time::timeout,
};

/// What every connection needs, cloned into each.
#[derive(Clone)]
pub(super) struct Context {
    pub(super) sender: mpsc::Sender<Job>,
    pub(super) config: Config,
    pub(super) directory: PathBuf,
    pub(super) activity: Activity,
}

/// Accepts the owner's connections on the local endpoint for ever.
pub(super) async fn accept_socket(
    mut listener: Listener,
    context: Context,
    connected: Arc<()>,
) -> Result<(), crate::Error> {
    crate::ipc::autostart::forget_the_last_start(&context.directory);
    let mut served = tokio::task::JoinSet::new();
    let descriptors = getrlimit(Resource::Nofile).current.unwrap_or(u64::MAX);
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept(), if (served.len() as u64) < descriptors / 2 => accepted,
            Some(_) = served.join_next() => continue,
        };
        context.activity.touch();
        let stream = match accepted {
            Ok(Some(stream)) => stream,
            Ok(None) => continue,
            Err(error) => {
                crate::text::log_line::log_json(
                    &serde_json::json!({"level":"warn","event":"accept_failed","detail":error.to_string()}),
                );
                if served.join_next().await.is_none() {
                    return Err(error.into());
                }
                continue;
            }
        };
        let (context, connected) = (context.clone(), connected.clone());
        served.spawn(async move {
            serve_socket(stream, &context).await;
            context.activity.touch();
            drop(connected);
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

pub(super) async fn serve_socket(
    (reader, mut writer): (EndpointReader, EndpointWriter),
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
    let bytes = tokio::select! {
        biased;
        bytes = answer(read, context) => bytes,
        () = caller_closed(&mut reader, &writer) => return,
    };
    let _ = timeout(io_timeout, writer.write_all(&bytes)).await;
}

async fn caller_closed(reader: &mut BufReader<EndpointReader>, writer: &EndpointWriter) {
    while matches!(reader.fill_buf().await, Ok(more) if !more.is_empty()) {
        let sent = reader.buffer().len();
        reader.consume(sent);
    }
    let closed = writer.ready(tokio::io::Interest::WRITABLE).await;
    if !closed.is_ok_and(|ready| ready.is_write_closed()) {
        std::future::pending::<()>().await;
    }
}

/// Why a request that does not parse as a typed request is refused.
fn invalid_request() -> String {
    format!(
        "This session started before LangSpan was updated. Restart the session. (The coordinator reads only requests of protocol version {PROTOCOL_VERSION} without unknown fields.)"
    )
}

fn asked_in(request: &[u8]) -> u16 {
    #[derive(Deserialize)]
    struct Asked {
        version: u16,
    }
    serde_json::from_slice(request).map_or(PROTOCOL_VERSION, |asked: Asked| asked.version)
}

fn is_of_another_build(reply: &Response) -> bool {
    matches!(&reply.outcome, Outcome::Error { code, .. }
        if code == ErrorCode::UnsupportedVersion.as_str()
            || code == ErrorCode::InvalidRequest.as_str() && reply.request_id.is_empty())
}

const OWNER_CONFIRM_MAX_AGE_MS: u64 = 30_000;
const OWNER_CONFIRM_MAX_CLOCK_SKEW_MS: u64 = 5_000;

#[derive(Serialize, Deserialize)]
struct OwnerConfirmation {
    request_id: String,
    command: serde_json::Value,
    created_ms: u64,
}

fn owner_confirmation_name(request_id: &str) -> String {
    use crate::ids::sha256::{digest, hex};
    format!("owner-confirm-{}.json", hex(&digest(request_id.as_bytes())))
}

pub fn with_owner_confirmation<T>(
    state_dir: &Path,
    request: &Request,
    send: impl FnOnce() -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let mut command_as_sent = request.command.clone();
    crate::text::redact::redact_command(&mut command_as_sent);
    let confirmation = OwnerConfirmation {
        request_id: request.request_id.clone(),
        command: serde_json::to_value(&command_as_sent)?,
        created_ms: crate::store::wall_now_ms(),
    };
    let name = owner_confirmation_name(&request.request_id);
    let bytes = serde_json::to_vec(&confirmation)?;
    crate::fs::local::replace_private(state_dir, &name, &bytes)?;
    let sent = send();
    match std::fs::remove_file(state_dir.join(&name)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => sent,
    }
}

fn take_owner_confirmation(directory: &Path, request_id: &str, command: &Command) -> bool {
    let path = directory.join(owner_confirmation_name(request_id));
    let limit = MAX_FRAME_BYTES as u64 * 2;
    let Ok(Some(bytes)) = crate::fs::local::read_private(&path, limit) else {
        return false;
    };
    let now = crate::store::wall_now_ms();
    let Some(confirmation) = serde_json::from_slice::<OwnerConfirmation>(&bytes)
        .ok()
        .filter(|confirmation| {
            now.saturating_sub(confirmation.created_ms) <= OWNER_CONFIRM_MAX_AGE_MS
                && confirmation.created_ms <= now + OWNER_CONFIRM_MAX_CLOCK_SKEW_MS
        })
    else {
        let _ = std::fs::remove_file(&path);
        return false;
    };
    let confirmed = confirmation.request_id == request_id
        && serde_json::to_value(command).is_ok_and(|command| command == confirmation.command);
    confirmed && std::fs::remove_file(&path).is_ok()
}

/// Why `command` is refused: an owner grant neither confirmed at a terminal
/// (issue #1267) nor allowed by `config.json` now (issue #335, ADR 0039).
/// The file is read again for each one, so the owner turns the setting
/// on and off without a restart; a file that can't be read refuses.
pub(super) fn owner_grant_refusal(
    directory: &Path,
    request_id: &str,
    command: &Command,
) -> Option<String> {
    let effect = langspan_core::owner_grant_effect(command)?;
    if take_owner_confirmation(directory, request_id, command) {
        crate::text::log_line::log_json(
            &serde_json::json!({"level":"info","event":"owner_grant_confirmed","request_id":request_id}),
        );
        return None;
    }
    let path = directory.join("config.json");
    let display = crate::text::clean(&path.to_string_lossy(), usize::MAX);
    match Config::read(directory) {
        Ok(Config {
            owner_grants: true, ..
        }) => None,
        Ok(_) if matches!(path.try_exists(), Ok(false)) => Some(format!(
            "Owner: create the missing file with mode 0600.\n{display}\n\
             From its directory, run:\n\
             (umask 077; set -C; echo '{{\"owner_grants\": true}}' > config.json)\n\
             This command {effect}.\n\
             Then run the command again and set owner_grants back to false."
        )),
        Ok(_) => Some(format!(
            "this command {effect}, which needs the owner's own action: set \"owner_grants\": true in {display}, run the command again, then set it back to false"
        )),
        Err(error)
            if let Some(mode) = error
                .downcast_ref::<crate::fs::local::StatePermissions>()
                .and_then(|reason| reason.owned_file_mode) =>
        {
            Some(format!(
                "Owner: change mode {mode:04o} to 0600.\n{display}\n\
             From its directory, run:\nchmod 600 config.json\n\
             Check that it contains \"owner_grants\": true.\n\
             This command {effect}.\n\
             Then run the command again and set owner_grants back to false."
            ))
        }
        Err(error) => {
            let error = crate::text::clean(&error.to_string(), usize::MAX);
            Some(format!(
                "this command {effect}, which needs \"owner_grants\": true in {display}, and that file could not be read ({error}); fix it, then run the command again"
            ))
        }
    }
}

/// The answer frame to one request frame, from the state owner.
async fn answer(read: Result<Vec<u8>, ReadFailure>, context: &Context) -> Vec<u8> {
    let (sender, config, directory) = (&context.sender, &context.config, &context.directory);
    let mut chained = false;
    let the_only_version_an_older_program_takes = read.as_ref().map_or(PROTOCOL_VERSION, |bytes| {
        asked_in(bytes).min(PROTOCOL_VERSION)
    });
    let mut reply = match read {
        Ok(bytes) => match serde_json::from_slice::<Request>(&bytes) {
            Ok(mut request) => 'reply: {
                chained = request.chained;
                let id = request.request_id.clone();
                let refusal = owner_grant_refusal(directory, &id, &request.command);
                crate::text::redact::redact_command(&mut request.command);
                if let Some(message) = refusal {
                    crate::text::log_line::log_json(
                        &serde_json::json!({"level":"warn","event":"owner_grant_refused","request_id":id}),
                    );
                    break 'reply error(id, 0, ErrorCode::OwnerGrantOff, message);
                }
                let question = is_question(&request.command);
                let (tx, rx) = oneshot::channel();
                let queued_at = Instant::now();
                match sender.send(Job::new(request, tx)) {
                    Ok(()) => {
                        let wait = Duration::from_millis(config.request_timeout_ms);
                        match timeout(wait, rx).await {
                            Ok(Ok(reply)) => reply,
                            outcome => {
                                let event = if outcome.is_err() {
                                    "owner_reply_late"
                                } else {
                                    "owner_reply_dropped"
                                };
                                crate::text::log_line::log_json(&serde_json::json!({
                                    "level": "warn",
                                    "event": event,
                                    "request_id": id,
                                    "queue_age_ms": u64::try_from(queued_at.elapsed().as_millis()).unwrap_or(u64::MAX),
                                }));
                                let why = "the coordinator was too busy to answer in time";
                                too_busy(id, question, why)
                            }
                        }
                    }
                    Err(_) => too_busy(id, question, "the coordinator is stopping"),
                }
            }
            Err(_) => error(
                String::new(),
                0,
                ErrorCode::InvalidRequest,
                invalid_request(),
            ),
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
    if is_of_another_build(&reply) {
        reply.version = the_only_version_an_older_program_takes;
    }
    let links = match chain_links(directory, chained, &reply.outcome).await {
        Ok(links) => links,
        Err(why) => {
            let message = format!(
                "the event log's chain could not be read ({why}); retry the request, or ask without `chained`"
            );
            reply = error(
                reply.request_id,
                reply.generation,
                ErrorCode::StorageError,
                message,
            );
            BTreeMap::new()
        }
    };
    let bytes = protocol::encode_answer(&reply, &links).or_else(|_| {
        let too_large = error(
            reply.request_id,
            reply.generation,
            ErrorCode::ResponseTooLarge,
            "response exceeds 64 KiB; reduce the event page size, or page the state with `status --all`",
        );
        protocol::encode(&too_large)
    });
    bytes.unwrap_or_default()
}

/// The chain's link of each event of `outcome`'s page, for a
/// request with `chained` (ADR 0043, "The audit log"), read beside the
/// state owner: a row is never changed once
/// chained, so a read after the page's sees the same links, but for the rows
/// a compaction deleted in between, which have none.
async fn chain_links(
    directory: &Path,
    chained: bool,
    outcome: &Outcome,
) -> Result<BTreeMap<u64, Link>, crate::Error> {
    let Outcome::Events { events } = outcome else {
        return Ok(BTreeMap::new());
    };
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Ok(BTreeMap::new());
    };
    if !chained {
        return Ok(BTreeMap::new());
    }
    let (first, last, path) = (first.seq, last.seq, directory.join("state.sqlite3"));
    let read = tokio::task::spawn_blocking(move || read_links(&path, first, last));
    read.await?
}

#[cfg(all(test, unix))]
#[path = "../../tests/properties/core_owner_grant.rs"]
mod core_properties;

#[cfg(test)]
mod caller_closed_tests;
