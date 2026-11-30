//! The landing queue in the Value view (issue #814): the landings waiting
//! now for the integration branch to turn green and how long each has
//! waited, and of those that ran, how many landed and how long they waited,
//! in the last 24 hours, the 24 before, and one by one over the windows.

use serde_json::{Value, json};

use serde::{Deserialize, Serialize};

use super::windows::{self, Span};

/// A queued landing that ran: the record the landing queue keeps of it in
/// `land-queue/ran/`, and what this section counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RanLanding {
    pub(crate) commits: usize,
    pub(crate) queued_ms: u64,
    pub(crate) ran_ms: u64,
    /// The landing's result, such as `landed` or `conflict`, or `not_run`
    /// when it could not run.
    pub(crate) result: String,
}

/// The landing queue as read from the state directory: each landing waiting
/// now, oldest first, as its commit count and the time it was queued, and
/// those that ran.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Queue {
    /// Where the queue is kept, named as the section's source.
    pub(crate) directory: std::path::PathBuf,
    pub(crate) waiting: Vec<(usize, u64)>,
    pub(crate) ran: Vec<RanLanding>,
}

/// The most ran landings listed one by one, newest first.
const LISTED: usize = 50;

fn figures(ran: &[&RanLanding]) -> Value {
    let waits: Vec<u64> = (ran.iter())
        .map(|r| r.ran_ms.saturating_sub(r.queued_ms))
        .collect();
    json!({
        "ran": ran.len(),
        "landed": ran.iter().filter(|r| r.result == "landed").count(),
        "wait_median_ms": windows::median(waits.clone()),
        "wait_max_ms": waits.iter().max(),
    })
}

fn within(queue: &Queue, span: Span) -> Vec<&RanLanding> {
    (queue.ran.iter())
        .filter(|r| span.holds(r.ran_ms))
        .collect()
}

/// The section at `now_ms`.
pub(super) fn section(queue: &Queue, now_ms: u64) -> Value {
    let source = format!("the landing queue in {}", queue.directory.display());
    let [day, before] = windows::days(now_ms);
    let since = windows::first(now_ms);
    let waited = |queued_ms: u64| now_ms.saturating_sub(queued_ms);
    let waiting: Vec<Value> = (queue.waiting.iter())
        .map(|&(commits, queued_ms)| {
            json!({"commits": commits, "queued_ms": queued_ms, "waited_ms": waited(queued_ms)})
        })
        .collect();
    let mut ran: Vec<&RanLanding> = (queue.ran.iter())
        .filter(|r| r.ran_ms >= since && r.ran_ms <= now_ms)
        .collect();
    ran.sort_by_key(|r| std::cmp::Reverse(r.ran_ms));
    let listed: Vec<Value> = (ran.iter().take(LISTED))
        .map(|r| {
            json!({"commits": r.commits, "queued_ms": r.queued_ms, "ran_ms": r.ran_ms,
                "waited_ms": r.ran_ms.saturating_sub(r.queued_ms), "result": r.result})
        })
        .collect();
    json!({
        "source": source,
        "state": "ok",
        "waiting": waiting,
        "longest_waiting_ms": queue.waiting.iter().map(|&(_, at)| waited(at)).max(),
        "last_24h": figures(&within(queue, day)),
        "previous_24h": figures(&within(queue, before)),
        "ran": listed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;
    /// 2026-11-25T20:30Z.
    const NOW: u64 = 1_795_638_600_000;

    fn ran(minutes_ago: u64, waited: u64, result: &str) -> RanLanding {
        let ran_ms = NOW - minutes_ago * MIN;
        RanLanding {
            commits: 1,
            queued_ms: ran_ms - waited * MIN,
            ran_ms,
            result: result.into(),
        }
    }

    /// Each day counts the landings that ran in it, how many landed and
    /// how long they waited; the waiting ones show how long so far, and
    /// the list is newest first within the 7 days.
    #[test]
    fn the_queue_shows_what_waits_and_how_long_each_ran_one_waited() {
        let queue = Queue {
            directory: "/state/land-queue".into(),
            waiting: vec![(2, NOW - 30 * MIN), (1, NOW - 5 * MIN)],
            ran: vec![
                ran(60, 10, "landed"),
                ran(120, 40, "conflict"),
                ran(90, 20, "landed"),
                ran(26 * 60, 7, "landed"),
                ran(9 * 24 * 60, 1, "landed"),
            ],
        };
        let page = section(&queue, NOW);
        let day = &page["last_24h"];
        assert_eq!(
            (&day["ran"], &day["landed"], &day["wait_max_ms"]),
            (&json!(3), &json!(2), &json!(40 * MIN))
        );
        assert_eq!(day["wait_median_ms"], 20 * MIN);
        assert_eq!(
            (
                &page["previous_24h"]["ran"],
                &page["previous_24h"]["wait_max_ms"]
            ),
            (&json!(1), &json!(7 * MIN))
        );
        let waited: Vec<_> = (page["waiting"].as_array().unwrap().iter())
            .map(|w| w["waited_ms"].clone())
            .collect();
        assert_eq!(waited, [json!(30 * MIN), json!(5 * MIN)]);
        assert_eq!(page["longest_waiting_ms"], 30 * MIN);
        let listed: Vec<_> = (page["ran"].as_array().unwrap().iter())
            .map(|r| (r["waited_ms"].clone(), r["result"].clone()))
            .collect();
        assert_eq!(listed.len(), 4, "the one 9 days ago is outside the 7");
        assert_eq!(listed[0], (json!(10 * MIN), json!("landed")));
        assert_eq!(listed[3], (json!(7 * MIN), json!("landed")));
    }

    /// An empty queue answers with no figure to divide or compare.
    #[test]
    fn an_empty_queue_has_nothing_waiting_and_no_wait() {
        let page = section(&Queue::default(), NOW);
        assert_eq!(page["waiting"], json!([]));
        assert_eq!(page["longest_waiting_ms"], Value::Null);
        assert_eq!(
            (
                &page["last_24h"]["ran"],
                &page["last_24h"]["wait_median_ms"]
            ),
            (&json!(0), &Value::Null)
        );
    }
}
