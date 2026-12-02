//! Read answers paged within a frame: state records, events, and workspaces.

use super::{MIN_PAGE_BYTES, PAGE_BUDGET_BYTES, Store, StoreResult, shown_event};
use langspan_core::{Event, Outcome, RecordedEvent, StatusRecord, status_records};
use rusqlite::params;

/// Max unread rows scanned beyond `limit` in `event_page`.
const MAX_UNREAD_PER_PAGE: i64 = 10_000;
/// Overhead a `StatusRecord::Part` adds around its escaped text.
const PART_OVERHEAD_BYTES: usize = 96;

fn escaped_char_len(c: char) -> usize {
    match c {
        '"' | '\\' => 2,
        c if u32::from(c) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

/// End byte offset (on a char boundary) and JSON-escaped byte length of the
/// longest prefix of `text[start..]` fitting in `room` bytes.
fn part_end(text: &str, start: usize, room: usize) -> (usize, usize) {
    let budget = room.saturating_sub(PART_OVERHEAD_BYTES);
    let (mut end, mut used) = (start, 0);
    for c in text.get(start..).unwrap_or_default().chars() {
        let size = escaped_char_len(c);
        if used + size > budget {
            break;
        }
        used += size;
        end += c.len_utf8();
    }
    (end, used)
}

/// Bounds a `workspace list` page to `PAGE_BUDGET_BYTES`, keeping at least one.
pub(super) fn workspace_page(
    mut workspaces: Vec<langspan_core::WorkspaceSummary>,
    mut next: Option<String>,
) -> Outcome {
    let mut bytes = 0usize;
    let keep = workspaces
        .iter()
        .take_while(|workspace| {
            let size = serde_json::to_vec(workspace).map_or(usize::MAX, |json| json.len() + 1);
            let first = bytes == 0;
            bytes = bytes.saturating_add(size);
            first || bytes <= PAGE_BUDGET_BYTES
        })
        .count();
    if keep < workspaces.len() {
        workspaces.truncate(keep);
        next = workspaces.last().map(|last| last.workspace_id.clone());
    }
    Outcome::Workspaces { workspaces, next }
}

/// Byte cost of one event with `json_bytes` of shown JSON in an `event_page`.
pub(super) fn event_page_cost(json_bytes: usize, chained: bool) -> usize {
    if chained {
        json_bytes.saturating_mul(2).saturating_add(256)
    } else {
        json_bytes.saturating_add(64)
    }
}

/// Returns whether a single event with `json_bytes` of shown JSON fits an
/// event page, including `chained_events` links (stricter than unchained).
pub fn event_fits_page(json_bytes: usize) -> bool {
    event_page_cost(json_bytes, true) <= PAGE_BUDGET_BYTES
}

/// Identifies a record's JSON across pages so resume restarts if it changed.
fn digest(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Store {
    /// One page of state records after `after`, within `page_bytes` clamped to
    /// `MIN_PAGE_BYTES..=PAGE_BUDGET_BYTES`. Oversized records are emitted as
    /// `StatusRecord::Part` chunks cut from `encode`.
    pub(crate) fn status_page(
        &self,
        after: Option<&str>,
        page_bytes: Option<u32>,
        encode: impl Fn(&StatusRecord) -> Result<String, String>,
    ) -> Outcome {
        let budget = page_bytes.map_or(PAGE_BUDGET_BYTES, |bytes| {
            usize::try_from(bytes)
                .unwrap_or(PAGE_BUDGET_BYTES)
                .clamp(MIN_PAGE_BYTES, PAGE_BUDGET_BYTES)
        });
        let (mut resume, records) = match status_records(&self.state, after) {
            Ok(read) => read,
            Err(error) => {
                return Outcome::Error {
                    code: error.code,
                    message: error.message,
                };
            }
        };
        let (mut page, mut bytes, mut next) = (Vec::new(), 0, None);
        for (position, record) in records {
            let text = match encode(&record) {
                Ok(text) => text,
                Err(error) => {
                    return Outcome::Error {
                        code: "internal".into(),
                        message: format!("a state record could not be encoded: {error}"),
                    };
                }
            };
            let digest = digest(&text);
            let start = match resume.take() {
                Some((at, point))
                    if at == position
                        && point.digest == digest
                        && point.offset < text.len()
                        && text.is_char_boundary(point.offset) =>
                {
                    point.offset
                }
                _ => 0,
            };
            if start == 0 && text.len() < budget {
                if bytes + text.len() + 1 > budget {
                    return Outcome::StatusRecords {
                        records: page,
                        next,
                    };
                }
                bytes += text.len() + 1;
                page.push(record);
                next = Some(position.after());
                continue;
            }
            let (end, escaped) = part_end(&text, start, budget.saturating_sub(bytes));
            if end == start {
                return Outcome::StatusRecords {
                    records: page,
                    next,
                };
            }
            let last = end == text.len();
            page.push(StatusRecord::Part {
                text: text.get(start..end).unwrap_or_default().into(),
                offset: start as u64,
                last,
            });
            if !last {
                return Outcome::StatusRecords {
                    records: page,
                    next: Some(position.within(end, digest)),
                };
            }
            bytes += PART_OVERHEAD_BYTES + escaped;
            next = Some(position.after());
        }
        Outcome::StatusRecords {
            records: page,
            next: None,
        }
    }

    pub(super) fn events(&self, after: u64, limit: u32) -> StoreResult<Outcome> {
        self.event_page(after, limit, |_| true, false)
    }

    /// Reads one page of events after `after` budgeted for `chained_events`.
    pub fn chained_events(&self, after: u64, limit: u32) -> StoreResult<Outcome> {
        self.event_page(after, limit, |_| true, true)
    }

    /// A page of events after `after`, counting only events `reads` accepts
    /// against `limit` and byte budget (issue #259).
    pub(crate) fn event_page(
        &self,
        after: u64,
        limit: u32,
        reads: impl Fn(&Event) -> bool,
        chained: bool,
    ) -> StoreResult<Outcome> {
        if !(1..=1000).contains(&limit) {
            return Ok(Outcome::Error {
                code: "invalid_limit".into(),
                message: "event limit must be between 1 and 1000".into(),
            });
        }
        let after = i64::try_from(after).unwrap_or(i64::MAX);
        let mut statement = self
            .connection
            .prepare("SELECT seq, event_json FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2")?;
        let mut rows = statement.query(params![after, i64::from(limit) + MAX_UNREAD_PER_PAGE])?;
        let mut events = Vec::new();
        let (mut page_bytes, mut read, mut ends) = (0usize, 0, 0);
        while read < limit
            && let Some(row) = rows.next()?
        {
            let seq = u64::try_from(row.get::<_, i64>(0)?)?;
            let stored: String = row.get(1)?;
            let (event, json) = shown_event(serde_json::from_str(&stored)?, stored)?;
            if reads(&event) {
                let cost = event_page_cost(json.len(), chained);
                if page_bytes.saturating_add(cost) > PAGE_BUDGET_BYTES {
                    if read == 0 {
                        return Err("one event exceeds the transport page budget".into());
                    }
                    break;
                }
                page_bytes += cost;
                read += 1;
                ends = events.len() + 1;
            }
            events.push(RecordedEvent { seq, event });
        }
        if read > 0 {
            events.truncate(ends);
        }
        Ok(Outcome::Events { events })
    }
}
