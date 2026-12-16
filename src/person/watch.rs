use crate::ipc::client::{self, ClientError};
use crate::protocol::{Request, Response};
use langspan_core::{Command, Outcome, RecordedEvent, StateSummary};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

fn summary_command(root: Option<&str>) -> Command {
    Command::StateSummary {
        root: root.map(str::to_owned),
        from_ms: crate::time::midnight_now_ms(crate::store::wall_now_ms()),
    }
}

fn summary(state: &Path, root: Option<&str>) -> Result<Option<StateSummary>, crate::Error> {
    match client::call(state, &Request::new("read", summary_command(root))) {
        Ok(Response {
            outcome: Outcome::StateSummary { summary, .. },
            ..
        }) => Ok(Some(summary)),
        Err(ClientError::Refused(_)) => Ok(None),
        Ok(Response {
            outcome: Outcome::Error { code, .. },
            ..
        }) if code == "invalid_request" || code == "unsupported_version" => Ok(None),
        Ok(other) => Err(format!("state summary request failed: {:?}", other.outcome).into()),
        Err(error) => Err(error.into()),
    }
}

pub fn status_json(state: &Path, response: &Response) -> Result<String, crate::Error> {
    #[derive(Serialize)]
    struct Status<'a> {
        #[serde(flatten)]
        response: &'a Response,
        summary: Option<StateSummary>,
    }
    Ok(serde_json::to_string(&Status {
        response,
        summary: summary(state, None)?,
    })?)
}

fn events(state: &Path, after: u64, limit: u32) -> Result<Vec<RecordedEvent>, crate::Error> {
    match client::call(
        state,
        &Request::new("read", Command::Events { after, limit }),
    )?
    .outcome
    {
        Outcome::Events { events } => Ok(events),
        other => Err(format!("event page request failed: {other:?}").into()),
    }
}

pub(crate) fn head_seq(state: &Path) -> Result<u64, crate::Error> {
    let (mut low, mut high) = (0, 1u64);
    while !events(state, high, 1)?.is_empty() {
        low = high;
        high = high.saturating_mul(2);
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if events(state, middle, 1)?.is_empty() {
            high = middle;
        } else {
            low = middle;
        }
    }
    Ok(events(state, low, 1)?.first().map_or(low, |e| e.seq))
}

fn line(out: &mut impl Write, value: Value) -> io::Result<()> {
    writeln!(out, "{value}")?;
    out.flush()
}

#[cfg(unix)]
fn reader_closed(out: &io::StdoutLock<'_>) -> io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(out, PollFlags::OUT)];
    match poll(&mut fds, Some(&Timespec::default())) {
        Ok(_) => Ok(fds.first().is_some_and(|fd| {
            fd.revents()
                .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL)
        })),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn stream(
    state: &Path,
    root: Option<&str>,
    mut remaining: u64,
    out: &mut io::StdoutLock<'_>,
) -> Result<u8, crate::Error> {
    let mut seq = head_seq(state)?;
    if remaining == 0 {
        return Ok(0);
    }
    let read_summary = || {
        summary(state, root)?.ok_or_else(|| {
            crate::Error::from(
                "The coordinator needs the state_summary capability to watch events.",
            )
        })
    };
    line(
        out,
        json!({"type":"snapshot","seq":seq,"summary":read_summary()?}),
    )?;
    remaining -= 1;
    while remaining > 0 {
        crate::process::bounded::wait_for_deadline(Instant::now() + Duration::from_millis(500));
        #[cfg(unix)]
        if reader_closed(out)? {
            return Ok(0);
        }
        let page = events(state, seq, 100)?;
        if page.is_empty() {
            continue;
        }
        let current = read_summary()?;
        for event in page {
            seq = event.seq;
            let event = serde_json::to_value(event.event)?;
            let event_type = event
                .get("type")
                .and_then(Value::as_str)
                .ok_or("persisted event has no type")?;
            line(
                out,
                json!({"type":"event","seq":seq,"event_type":event_type,"summary":current}),
            )?;
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
    }
    Ok(0)
}

pub fn watch(
    state: &Path,
    root: Option<&str>,
    limit: u64,
    out: &mut io::StdoutLock<'_>,
) -> Result<u8, crate::Error> {
    let root = root.map(std::path::absolute).transpose()?;
    let root = root.as_deref().map(Path::to_string_lossy);
    let result = match stream(state, root.as_deref(), limit, out) {
        Err(e) if matches!(e.downcast_ref(), Some(ClientError::Unavailable(_))) => {
            line(out, json!({"type":"unavailable"}))
                .map(|()| 1)
                .map_err(Into::into)
        }
        other => other,
    };
    match result {
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|io| io.kind() == io::ErrorKind::BrokenPipe) =>
        {
            Ok(0)
        }
        other => other,
    }
}
