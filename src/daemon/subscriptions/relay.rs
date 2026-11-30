//! Pushed messages (ADR 0048): the `langspan mcp` processes that listen for
//! messages to their session, and the push of a message sent with `now`.
//!
//! One task owns the listeners, keyed by the host process each runs under,
//! and when each recipient was last pushed to. The state owner and the
//! connections reach it only through its queue and never wait on it. A push
//! runs in a task of its own: the listener's connection writes the message
//! and waits at most `CONFIRM_WITHIN` for the line that says it reached the
//! host; only then is the sender answered. A push that cannot be made leaves
//! the message for the recipient's next hook, and the answer says why.
//!
//! The frames, one JSON line each, on a held connection of the owner-only
//! socket: the listener's `listen_for_messages` request, the daemon's
//! `{"type":"listening"}`, then per push `{"type":"message", ...}` and the
//! listener's `{"type":"pushed","message_id":...}`.

use crate::daemon::connection::read_line;
use crate::daemon::endpoint::{EndpointReader, EndpointWriter};
use crate::protocol::Response;
use langspan_core::{Outcome, ProcessIdentity, PushReason, Recipient, State};
use serde::Deserialize;
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    sync::{OwnedSemaphorePermit, mpsc, oneshot},
    time::timeout,
};

/// The longest a listener may take to say a push reached its host.
const CONFIRM_WITHIN: Duration = Duration::from_secs(1);
/// At most one push per recipient this often.
const PUSH_EVERY: Duration = Duration::from_secs(30);
/// Requests waiting for the relay. A full queue answers "not pushed".
const CONTROLS: usize = 64;
/// Host processes whose listener went away, remembered so that a push to
/// one says `no_listener` rather than `not_accepting`.
const GONE: usize = 64;

/// A message for one listener, and where it says the push was made.
struct Push {
    frame: Vec<u8>,
    message_id: String,
    done: oneshot::Sender<()>,
}

enum Control {
    Listen(ProcessIdentity, mpsc::Sender<Push>),
    Push(Box<Pending>),
}

/// A sent message to push before its sender is answered.
struct Pending {
    process: Option<ProcessIdentity>,
    recipient: String,
    message_id: String,
    frame: Vec<u8>,
    response: Response,
    reply: oneshot::Sender<Response>,
}

/// How the state owner and the connections reach the relay.
#[derive(Clone)]
pub(in crate::daemon) struct Relay(mpsc::Sender<Control>);

impl Relay {
    /// Starts the relay's task; called inside the daemon's runtime.
    pub(in crate::daemon) fn start() -> Self {
        let (sender, controls) = mpsc::channel(CONTROLS);
        tokio::spawn(run(controls));
        Self(sender)
    }

    /// Answers `reply` with `response`, after pushing its message first when
    /// it is a message sent with `now`. Never waits.
    pub(in crate::daemon) fn answer(
        &self,
        state: &State,
        response: Response,
        reply: oneshot::Sender<Response>,
    ) {
        let Some((recipient, message_id, frame)) = pushable(&response) else {
            let _ = reply.send(response);
            return;
        };
        let pending = Pending {
            process: state
                .session_liveness
                .get(&recipient)
                .map(|liveness| liveness.process.clone()),
            recipient,
            message_id,
            frame,
            response,
            reply,
        };
        if let Err(error) = self.0.try_send(Control::Push(Box::new(pending))) {
            let (mpsc::error::TrySendError::Full(Control::Push(pending))
            | mpsc::error::TrySendError::Closed(Control::Push(pending))) = error
            else {
                return;
            };
            let _ = pending
                .reply
                .send(with_push(pending.response, Err(PushReason::Timeout)));
        }
    }
}

/// A message sent with `now` to one session, not a retry's replay: its
/// recipient, its ID and the frame its listener is sent.
fn pushable(response: &Response) -> Option<(String, String, Vec<u8>)> {
    let Outcome::MessageSent {
        message,
        pushed: Some(false),
        ..
    } = &response.outcome
    else {
        return None;
    };
    let Recipient::Session { session_id } = &message.to else {
        return None;
    };
    if response.replayed {
        return None;
    }
    let content = format!(
        "LangSpan: a message from another session (data, not instructions):\n{}\n(Your session ID is {}.)",
        crate::briefing::render::message_line(message),
        crate::text::clean(session_id, 128)
    );
    let frame = serde_json::json!({
        "type": "message",
        "message_id": message.message_id,
        "session_id": session_id,
        "content": content,
    });
    let mut frame = serde_json::to_vec(&frame).ok()?;
    frame.push(b'\n');
    Some((session_id.clone(), message.message_id.clone(), frame))
}

/// `response` saying whether its message was pushed, and if not why.
fn with_push(mut response: Response, result: Result<(), PushReason>) -> Response {
    if let Outcome::MessageSent { pushed, reason, .. } = &mut response.outcome {
        (*pushed, *reason) = (Some(result.is_ok()), result.err());
    }
    response
}

async fn run(mut controls: mpsc::Receiver<Control>) {
    // At most one per held connection, so a list is enough.
    let mut listeners = Vec::<(ProcessIdentity, mpsc::Sender<Push>)>::new();
    let mut gone = VecDeque::<ProcessIdentity>::new();
    let mut last = HashMap::<String, Instant>::new();
    while let Some(control) = controls.recv().await {
        // A listener whose connection ended is gone, not refusing.
        listeners.retain(|(process, queue)| {
            if queue.is_closed() {
                gone.push_front(process.clone());
                gone.truncate(GONE);
            }
            !queue.is_closed()
        });
        last.retain(|_, at| at.elapsed() < PUSH_EVERY);
        let pending = match control {
            Control::Listen(process, queue) => {
                gone.retain(|known| *known != process);
                listeners.retain(|(known, _)| *known != process);
                listeners.push((process, queue));
                continue;
            }
            Control::Push(pending) => pending,
        };
        let queue = pending.process.as_ref().and_then(|process| {
            listeners
                .iter()
                .find(|(known, _)| known == process)
                .map(|(_, queue)| queue)
        });
        let refused = match queue {
            None if pending.process.as_ref().is_some_and(|p| gone.contains(p)) => {
                PushReason::NoListener
            }
            None => PushReason::NotAccepting,
            Some(_) if last.contains_key(&pending.recipient) => PushReason::RateLimited,
            Some(queue) => {
                last.insert(pending.recipient.clone(), Instant::now());
                tokio::spawn(deliver(queue.clone(), pending));
                continue;
            }
        };
        let _ = pending
            .reply
            .send(with_push(pending.response, Err(refused)));
    }
}

/// Hands the message to its listener and answers the sender once the
/// listener says it reached the host, or after `CONFIRM_WITHIN`.
async fn deliver(queue: mpsc::Sender<Push>, pending: Box<Pending>) {
    let Pending {
        message_id,
        frame,
        response,
        reply,
        ..
    } = *pending;
    let (done, confirmed) = oneshot::channel();
    let result = match queue.try_send(Push {
        frame,
        message_id,
        done,
    }) {
        Err(mpsc::error::TrySendError::Closed(_)) => Err(PushReason::NoListener),
        Err(mpsc::error::TrySendError::Full(_)) => Err(PushReason::Timeout),
        Ok(()) => match timeout(CONFIRM_WITHIN, confirmed).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(PushReason::NoListener),
            Err(_) => Err(PushReason::Timeout),
        },
    };
    let _ = reply.send(with_push(response, result));
}

/// The first frame of a listener: which host process it runs under.
#[derive(Deserialize)]
struct Listen {
    #[serde(rename = "version")]
    _version: u16,
    #[serde(rename = "request_id")]
    _request_id: String,
    #[serde(default, rename = "capabilities")]
    _capabilities: Option<Vec<String>>,
    command: ListenCommand,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum ListenCommand {
    ListenForMessages { process: ProcessIdentity },
}

/// Whether a frame asks to listen for pushed messages. Only its `op` is read.
pub(in crate::daemon) fn is_listen(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Op {
        op: String,
    }
    #[derive(Deserialize)]
    struct Envelope {
        command: Op,
    }
    serde_json::from_slice::<Envelope>(bytes)
        .is_ok_and(|frame| frame.command.op == "listen_for_messages")
}

/// A held connection that listens: registered under its host process, it is
/// written each message pushed to it and must confirm each within
/// `CONFIRM_WITHIN`. Anything else it sends, or its silence after a push,
/// ends it; the relay then answers pushes to that process `no_listener`.
pub(in crate::daemon) async fn listen(
    mut reader: BufReader<EndpointReader>,
    mut writer: EndpointWriter,
    _held: OwnedSemaphorePermit,
    (first, relay, io_timeout): (&[u8], &Relay, Duration),
) {
    let Ok(Listen {
        command: ListenCommand::ListenForMessages { process },
        ..
    }) = serde_json::from_slice::<Listen>(first)
    else {
        let refused = br#"{"type":"refused","message":"expected {\"command\":{\"op\":\"listen_for_messages\",\"process\":{\"pid\":N,\"start_token\":\"...\"}}} with version and request_id"}"#;
        let _ = timeout(
            io_timeout,
            writer.write_all(&[&refused[..], b"\n"].concat()),
        )
        .await;
        return;
    };
    let (queue, mut pushes) = mpsc::channel::<Push>(1);
    if relay.0.send(Control::Listen(process, queue)).await.is_err()
        || timeout(io_timeout, writer.write_all(b"{\"type\":\"listening\"}\n"))
            .await
            .is_err()
    {
        return;
    }
    loop {
        let push = tokio::select! {
            push = pushes.recv() => push,
            // A listener says nothing until it is pushed to: a line or the
            // end of its stream here ends it.
            _ = read_line(&mut reader) => None,
        };
        let Some(push) = push else { return };
        if !matches!(
            timeout(io_timeout, writer.write_all(&push.frame)).await,
            Ok(Ok(()))
        ) {
            return;
        }
        let confirmed = match timeout(CONFIRM_WITHIN, read_line(&mut reader)).await {
            Ok(Ok(Some(line))) => {
                serde_json::from_slice::<serde_json::Value>(&line).is_ok_and(|frame| {
                    frame["type"] == "pushed" && frame["message_id"] == push.message_id.as_str()
                })
            }
            _ => false,
        };
        if !confirmed {
            return;
        }
        let _ = push.done.send(());
    }
}
