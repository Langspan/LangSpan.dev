//! The subscriptions' fan-out (ADR 0043, "Transport"). One thread reads
//! committed events on a store connection of its own and queues each for
//! the held connections whose subscriptions it touches, in log order. It
//! owns every subscription; the connections and the state owner reach it
//! only through messages, and it never waits on either.

use crate::protocol::{self, Capabilities, Frame, ResyncReason, encode_frame};
use crate::store::{Committed, EventReader};
use langspan_core::{ErrorCode, Event, Intent, Subscription};
use std::{collections::BTreeMap, path::Path, sync::mpsc};
use tokio::sync::{mpsc as queue, oneshot};

pub(super) mod relay;

/// Frames waiting for one connection's writer. When it fills, the
/// connection is sent a resync and closed.
pub(super) const QUEUE_FRAMES: usize = 256;
/// Events read in one pass.
const PASS_EVENTS: u32 = 512;
/// Messages waiting for the fan-out.
const CONTROLS: usize = 256;
/// Events a first subscription may ask for again with `after_seq`. Every
/// stream waits while the fan-out reads them, so a client further behind
/// pages them itself.
const RESUME_EVENTS: u64 = 4096;

/// A connection's queue of lines, and where it learns why the fan-out
/// dropped it.
pub(super) type Open = (queue::Sender<Vec<u8>>, oneshot::Sender<(u64, ResyncReason)>);

/// A subscription for the fan-out to open on `connection`. `open` comes
/// with the connection's first subscription only.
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

/// Why a subscription was not opened; a refused first subscription hands
/// its connection's queue back.
pub(super) struct Refused {
    pub(super) code: ErrorCode,
    pub(super) message: String,
    pub(super) open: Option<Open>,
}

enum Control {
    Subscribe(Box<Subscribe>),
    Committed,
}

/// How the state owner and the connections reach the fan-out, and the
/// relay of pushed messages (ADR 0048), which reaches them the same way.
#[derive(Clone)]
pub(super) struct Hub(mpsc::SyncSender<Control>, pub(super) relay::Relay);

impl Hub {
    /// Opens the fan-out's reader on the store in `state_dir`, which the
    /// owner has opened, and starts its thread.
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

    /// Something may have been committed. Never waits: a full queue
    /// already holds a pass.
    pub(super) fn committed(&self) {
        let _ = self.0.try_send(Control::Committed);
    }

    pub(super) fn subscribe(&self, subscribe: Subscribe) -> Result<(), ()> {
        self.0
            .try_send(Control::Subscribe(Box::new(subscribe)))
            .map_err(drop)
    }
}

/// One held connection's subscriptions and where its stream has reached.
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
                match control {
                    Control::Subscribe(subscribe) => open(&mut streams, reader, *subscribe),
                    Control::Committed => {}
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

/// Where a connection's stream starts in a log that keeps the events
/// `first` to `head`: at the newest event, or after `after_seq` when every
/// event after it is still kept and they are at most `RESUME_EVENTS`.
/// Otherwise why not, and what the client does instead.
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

fn open(streams: &mut BTreeMap<u64, Stream>, reader: &EventReader, subscribe: Subscribe) {
    let Subscribe {
        connection,
        request_id,
        version,
        subscription,
        truncated,
        after_seq,
        granted,
        open,
        reply,
    } = subscribe;
    let refuse = |code, message: String, open| {
        Err(Refused {
            code,
            message,
            open,
        })
    };
    let result = match (streams.get_mut(&connection), open) {
        (Some(stream), _) if stream.subscriptions.iter().any(|(id, _)| *id == request_id) => {
            refuse(
                ErrorCode::InvalidSubscription,
                format!(
                    "this connection already has a subscription named {request_id:?}; give each its own request ID"
                ),
                None,
            )
        }
        (Some(stream), _) => Ok(stream),
        (None, Some((queue, resync))) => match reader.kept().map(|kept| start(after_seq, kept)) {
            Ok(Ok(cursor)) => Ok(streams.entry(connection).or_insert(Stream {
                granted,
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
    let result = result.map(|stream| {
        let dependents = subscription.dependents.clone();
        stream
            .subscriptions
            .push((request_id.clone(), subscription));
        let frame = Frame::Subscribed {
            version,
            request_id,
            after_seq: stream.cursor,
            dependents,
            truncated,
        };
        deliver(stream, stream.cursor, &frame)
    });
    let ended = match &result {
        Ok(Err(why)) => Some(*why),
        _ => None,
    };
    let _ = reply.send(result.map(drop));
    if let Some(why) = ended {
        end(streams, connection, why);
    }
}

/// Why a stream ends: the last sequence it was sent through and the reason,
/// or none when its connection is gone.
type Ending = Option<(u64, ResyncReason)>;

/// Queues `frame`, which accounts for the events up to `through`, for
/// `stream`; why the stream must end when it cannot.
fn deliver(stream: &Stream, through: u64, frame: &Frame) -> Result<(), Ending> {
    let before = through.saturating_sub(1);
    let line = match encode_frame(stream.granted, frame) {
        Ok(Some(line)) => line,
        Ok(None) => return Ok(()),
        Err(_) => return Err(Some((before, ResyncReason::TooLarge))),
    };
    match stream.queue.try_send(line) {
        Ok(()) => Ok(()),
        Err(queue::error::TrySendError::Full(_)) => Err(Some((before, ResyncReason::QueueFull))),
        Err(queue::error::TrySendError::Closed(_)) => Err(None),
    }
}

fn end(streams: &mut BTreeMap<u64, Stream>, connection: u64, why: Ending) {
    if let Some(stream) = streams.remove(&connection)
        && let Some(why) = why
    {
        let _ = stream.resync.send(why);
    }
}

/// Reads the events after the stream furthest behind and queues each for
/// the subscriptions it touches. Whether more remain to read.
fn pass(streams: &mut BTreeMap<u64, Stream>, reader: &EventReader) -> Result<bool, crate::Error> {
    // A connection that ended dropped its queue.
    streams.retain(|_, stream| !stream.queue.is_closed());
    let Some(from) = streams.values().map(|stream| stream.cursor).min() else {
        return Ok(false);
    };
    let events = reader.after(from, PASS_EVENTS)?;
    let chained = streams
        .values()
        .any(|stream| stream.granted.has("chained_events"));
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
            let intent = intent_of(reader, stream.granted, *seq, event);
            let subscriptions: Vec<String> = stream
                .subscriptions
                .iter()
                .filter(|(_, subscription)| {
                    subscription.delivers(event)
                        || intent
                            .as_ref()
                            .is_some_and(|i| subscription.delivers_intent(i))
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
                    prev_digest: link.and_then(|link| link.prev_digest.clone()),
                    stored: link.and_then(|link| link.stored.clone()),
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

/// The intent `event` sets or ends, for a stream granted `intent_frames`
/// (ADR 0047, issue #717); none for any other event. An ended intent is
/// read back from the log, which names only its session.
fn intent_of(
    reader: &EventReader,
    granted: Capabilities,
    seq: u64,
    event: &Event,
) -> Option<Intent> {
    if !granted.has("intent_frames") {
        return None;
    }
    match event {
        Event::IntentSet { intent } => Some(intent.clone()),
        Event::IntentEnded { session_id } => reader.intent_before(session_id, seq).ok().flatten(),
        _ => None,
    }
}

/// The `resync` line a connection's writer sends when it must stop.
pub(super) fn resync_line(last_seq: u64, reason: ResyncReason) -> Vec<u8> {
    protocol::encode(&Frame::Resync { last_seq, reason }).unwrap_or_default()
}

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
