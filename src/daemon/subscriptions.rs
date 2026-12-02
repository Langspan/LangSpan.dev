//! Subscription fan-out (ADR 0043): one thread reads committed events on its
//! own store connection and queues matching frames in log order without
//! blocking on connections or the state owner.

use crate::protocol::{self, Capabilities, Frame, ResyncReason, encode_frame};
use crate::store::{Committed, EventReader};
use langspan_core::{ErrorCode, Event, Subscription};
use std::{collections::BTreeMap, path::Path, sync::mpsc};
use tokio::sync::{mpsc as queue, oneshot};

pub(super) mod relay;

/// Frames waiting for one connection's writer before resync and close.
pub(super) const QUEUE_FRAMES: usize = 256;
const PASS_EVENTS: u32 = 512;
const CONTROLS: usize = 256;
/// Max events a first subscription may replay via `after_seq`.
const RESUME_EVENTS: u64 = 4096;

/// A connection's line queue and its resync notification channel.
pub(super) type Open = (queue::Sender<Vec<u8>>, oneshot::Sender<(u64, ResyncReason)>);

/// A subscription request for `connection` (`open` on first subscription only).
pub(super) struct Subscribe {
    pub(super) connection: u64,
    pub(super) request_id: String,
    pub(super) version: u16,
    pub(super) subscription: Subscription,
    pub(super) truncated: bool,
    pub(super) after_seq: Option<u64>,
    pub(super) granted: Capabilities,
    pub(super) open: Option<Open>,
    pub(super) reply: oneshot::Sender<Result<(), Refused>>,
}

/// Refusal of a subscription; returns `open` if it was the connection's first.
pub(super) struct Refused {
    pub(super) code: ErrorCode,
    pub(super) message: String,
    pub(super) open: Option<Open>,
}

enum Control {
    Subscribe(Box<Subscribe>),
    Committed,
}

/// Handle to the subscription fan-out and the pushed-message relay (ADR 0048).
#[derive(Clone)]
pub(super) struct Hub(mpsc::SyncSender<Control>, pub(super) relay::Relay);

impl Hub {
    pub(super) fn start(state_dir: &Path) -> Result<Self, crate::Error> {
        let reader = EventReader::open(&state_dir.join("state.sqlite3")).map_err(|e| {
            format!("open the subscriptions' reader on the coordination store: {e}")
        })?;
        let (sender, controls) = mpsc::sync_channel(CONTROLS);
        std::thread::Builder::new()
            .name("langspan-subscriptions".into())
            .spawn(move || fan_out(&controls, &reader))?;
        Ok(Self(sender, relay::Relay::start()))
    }

    /// Signals a commit without waiting: a full queue already schedules a pass.
    pub(super) fn committed(&self) {
        let _ = self.0.try_send(Control::Committed);
    }

    pub(super) fn subscribe(&self, subscribe: Subscribe) -> Result<(), ()> {
        self.0
            .try_send(Control::Subscribe(Box::new(subscribe)))
            .map_err(drop)
    }
}

struct Stream {
    granted: Capabilities,
    cursor: u64,
    queue: queue::Sender<Vec<u8>>,
    resync: oneshot::Sender<(u64, ResyncReason)>,
    subscriptions: Vec<(String, Subscription)>,
}

fn fan_out(controls: &mpsc::Receiver<Control>, reader: &EventReader) {
    let mut streams = BTreeMap::<u64, Stream>::new();
    let mut last_error = None;
    while let Ok(control) = controls.recv() {
        let mut next = Some(control);
        loop {
            while let Some(control) = next.take().or_else(|| controls.try_recv().ok()) {
                if let Control::Subscribe(subscribe) = control {
                    open(&mut streams, reader, *subscribe);
                }
            }
            match pass(&mut streams, reader) {
                Ok(more) => {
                    last_error = None;
                    if !more {
                        break;
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    if last_error.as_ref() != Some(&message) {
                        eprintln!(
                            "{}",
                            serde_json::json!({"level":"error","event":"subscriptions_read_failed","detail":message})
                        );
                        last_error = Some(message);
                    }
                    break;
                }
            }
        }
    }
}

/// Starting cursor in a log keeping `first..=head`: at `head`, or `after_seq`
/// when all subsequent events are kept and at most `RESUME_EVENTS`.
fn start(after_seq: Option<u64>, (first, head): (u64, u64)) -> Result<u64, crate::Error> {
    let Some(after) = after_seq else {
        return Ok(head);
    };
    let why = if after > head {
        format!(
            "after_seq {after} is past the newest event, {head}, so it came from another log; read the state again and subscribe without after_seq"
        )
    } else if after.saturating_add(1) < first {
        format!(
            "the events after {after} are no longer kept: the log starts at {first}; read the state again and subscribe without after_seq"
        )
    } else if head - after > RESUME_EVENTS {
        format!(
            "after_seq {after} is more than {RESUME_EVENTS} events behind the newest, {head}; read `events` after it first, then subscribe after the last one read"
        )
    } else {
        return Ok(after);
    };
    Err(why.into())
}

fn open(streams: &mut BTreeMap<u64, Stream>, reader: &EventReader, sub: Subscribe) {
    let refuse = |code, message, open| {
        Err(Refused {
            code,
            message,
            open,
        })
    };
    let stream = match (streams.get_mut(&sub.connection), sub.open) {
        (Some(s), _) if s.subscriptions.iter().any(|(id, _)| *id == sub.request_id) => refuse(
            ErrorCode::InvalidSubscription,
            format!(
                "this connection already has a subscription named {:?}; give each its own request ID",
                sub.request_id
            ),
            None,
        ),
        (Some(s), _) => Ok(s),
        (None, Some((queue, resync))) => match reader.kept().map(|k| start(sub.after_seq, k)) {
            Ok(Ok(cursor)) => Ok(streams.entry(sub.connection).or_insert(Stream {
                granted: sub.granted,
                cursor,
                queue,
                resync,
                subscriptions: Vec::new(),
            })),
            Ok(Err(why)) => refuse(
                ErrorCode::InvalidSubscription,
                why.to_string(),
                Some((queue, resync)),
            ),
            Err(e) => refuse(
                ErrorCode::StorageError,
                format!(
                    "the coordination store could not be read to start the subscription ({e}); subscribe again"
                ),
                Some((queue, resync)),
            ),
        },
        (None, None) => refuse(
            ErrorCode::CoordinationUnavailable,
            "this connection's subscriptions have ended; open a new connection".into(),
            None,
        ),
    };
    let stream = match stream {
        Ok(s) => s,
        Err(refused) => {
            let _ = sub.reply.send(Err(refused));
            return;
        }
    };
    let frame = Frame::Subscribed {
        version: sub.version,
        request_id: sub.request_id.clone(),
        after_seq: stream.cursor,
        dependents: sub.subscription.dependents.clone(),
        truncated: sub.truncated,
    };
    stream
        .subscriptions
        .push((sub.request_id, sub.subscription));
    let ended = deliver(stream, stream.cursor, &frame).err();
    let _ = sub.reply.send(Ok(()));
    if let Some(why) = ended {
        end(streams, sub.connection, why);
    }
}

/// Last sequence sent and resync reason, or `None` when the connection closed.
type Ending = Option<(u64, ResyncReason)>;

fn deliver(stream: &Stream, through: u64, frame: &Frame) -> Result<(), Ending> {
    let before = through.saturating_sub(1);
    let Some(line) =
        encode_frame(stream.granted, frame).map_err(|_| Some((before, ResyncReason::TooLarge)))?
    else {
        return Ok(());
    };
    stream.queue.try_send(line).map_err(|e| match e {
        queue::error::TrySendError::Full(_) => Some((before, ResyncReason::QueueFull)),
        queue::error::TrySendError::Closed(_) => None,
    })
}

fn end(streams: &mut BTreeMap<u64, Stream>, connection: u64, why: Ending) {
    if let Some(stream) = streams.remove(&connection)
        && let Some(why) = why
    {
        let _ = stream.resync.send(why);
    }
}

/// Reads events after the lagging cursor and queues matching frames; returns
/// whether more events may remain.
fn pass(streams: &mut BTreeMap<u64, Stream>, reader: &EventReader) -> Result<bool, crate::Error> {
    streams.retain(|_, stream| !stream.queue.is_closed());
    let Some(from) = streams.values().map(|s| s.cursor).min() else {
        return Ok(false);
    };
    let events = reader.after(from, PASS_EVENTS)?;
    let chained = streams.values().any(|s| s.granted.has("chained_events"));
    let links = match (chained, events.first(), events.last()) {
        (true, Some(first), Some(last)) => reader.links(first.seq, last.seq)?,
        _ => BTreeMap::new(),
    };
    let mut ended = Vec::new();
    for Committed { seq, digest, event } in &events {
        for (connection, stream) in streams.iter_mut() {
            if stream.cursor >= *seq || ended.iter().any(|(id, _)| id == connection) {
                continue;
            }
            let intent = if stream.granted.has("intent_frames") {
                match event {
                    Event::IntentSet { intent } => Some(intent.clone()),
                    Event::IntentEnded { session_id } => {
                        reader.intent_before(session_id, *seq).ok().flatten()
                    }
                    _ => None,
                }
            } else {
                None
            };
            let subscriptions: Vec<String> = stream
                .subscriptions
                .iter()
                .filter(|(_, sub)| {
                    sub.delivers(event) || intent.as_ref().is_some_and(|i| sub.delivers_intent(i))
                })
                .map(|(id, _)| id.clone())
                .collect();
            if !subscriptions.is_empty() {
                let link = links
                    .get(seq)
                    .filter(|_| stream.granted.has("chained_events"));
                let frame = Frame::Event {
                    subscriptions,
                    seq: *seq,
                    digest: digest.clone(),
                    prev_digest: link.and_then(|l| l.prev_digest.clone()),
                    stored: link.and_then(|l| l.stored.clone()),
                    event: Box::new(event.clone()),
                };
                if let Err(why) = deliver(stream, *seq, &frame) {
                    ended.push((*connection, why));
                    continue;
                }
            }
            stream.cursor = *seq;
        }
    }
    for (connection, why) in ended {
        end(streams, connection, why);
    }
    Ok(events.len() == PASS_EVENTS as usize)
}

/// The `resync` line a connection's writer sends when it must stop.
pub(super) fn resync_line(last_seq: u64, reason: ResyncReason) -> Vec<u8> {
    protocol::encode(&Frame::Resync { last_seq, reason }).unwrap_or_default()
}

#[cfg(all(test, unix))]
mod queue_full_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_starts_at_the_newest_event_or_after_one_the_log_still_follows() {
        let started = |after, kept| start(after, kept).unwrap();
        assert_eq!(started(None, (1, 40)), 40);
        assert_eq!(started(None, (0, 0)), 0);
        assert_eq!(started(Some(0), (0, 0)), 0);
        assert_eq!(started(Some(0), (1, 40)), 0);
        assert_eq!(started(Some(40), (1, 40)), 40);
        // Compacted through 29: the event after 29 is the oldest kept.
        assert_eq!(started(Some(29), (30, 40)), 29);
        assert_eq!(started(Some(4096), (1, 2 * RESUME_EVENTS)), 4096);
    }

    #[test]
    fn a_resume_the_log_cannot_follow_is_refused_with_what_to_do() {
        let refused = |after, kept| start(Some(after), kept).unwrap_err().to_string();
        let past = refused(41, (1, 40));
        assert!(past.contains("past the newest event, 40"), "{past}");
        let gone = refused(28, (30, 40));
        assert!(gone.contains("no longer kept"), "{gone}");
        assert!(gone.contains("starts at 30"), "{gone}");
        let far = refused(3, (1, RESUME_EVENTS + 4));
        assert!(far.contains("more than 4096 events behind"), "{far}");
        assert!(far.contains("read `events` after it first"), "{far}");
    }
}
