use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
};

use super::{
    header::lead,
    model::{App, Bucket, STAGES, Worker},
    shell::{column, panel, put, rows, truncate_end, truncate_middle, width},
};

const HOSTS: [(&str, &str); 5] = [
    ("Claude Code", "claude"),
    ("Codex", "codex"),
    ("Grok Build", "grok"),
    ("Antigravity", "agy"),
    ("Cursor", "cursor"),
];

pub(super) fn host(worker: &Worker, narrow: bool) -> &str {
    HOSTS.get(worker.harness).map_or_else(
        || worker.display_name(),
        |(full, short)| if narrow { short } else { full },
    )
}

pub(super) fn render(frame: &mut Frame, body: Rect, app: &App, wide: bool) {
    let data = app.data();
    if data.workers.is_empty() {
        let s = app.summary();
        let nobody = [s.active, s.waiting, s.needs_human, s.total] == [0; 4];
        empty(frame, body, app, nobody);
        return;
    }
    let ids = app.visible();
    let selected = ids.get(app.selection).copied();
    let high = (0..STAGES.len())
        .map(|stage| ids.iter().filter(|&&i| stage_of(app, i) == stage).count())
        .max()
        .unwrap_or(0);
    let need = (high * 3 + 3 + usize::from(wide)) as u16;
    let content = rows(body, 0, need.max(6).min(body.height));
    let strip = !app.expanded && selected.is_some() && content.height >= 6 && wide;
    let height = content.height - u16::from(strip);
    let inner = panel(
        frame,
        rows(content, 0, height),
        "Progress",
        app.palette.focus(false),
    );
    board(frame, inner, app, &ids, selected);
    if let Some(worker) = selected
        .filter(|_| strip)
        .and_then(|id| data.workers.get(id))
    {
        let info = format!(
            "▸ {} · {} · {}",
            host(worker, false),
            worker.display_file(),
            worker.safety()
        );
        let area = column(content, 2, inner.width);
        put(
            frame,
            area,
            height,
            truncate_end(&info, area.width.into()).dim(),
        );
    }
}

fn stage_of(app: &App, id: usize) -> usize {
    app.data().workers.get(id).map_or(usize::MAX, |w| w.stage)
}

pub(super) fn needs_you(frame: &mut Frame, body: Rect, app: &App, needs: u32) -> u16 {
    let mut alerts: Vec<(usize, &Worker)> = app
        .data()
        .workers
        .iter()
        .enumerate()
        .filter(|(_, w)| w.state.bucket() == Bucket::NeedsYou)
        .collect();
    alerts.sort_by_key(|(_, w)| w.priority());
    if u32::try_from(alerts.len()) != Ok(needs) {
        alerts.clear();
    }
    let room = usize::from(body.height.saturating_sub(8)).max(1);
    let shown = alerts.len().clamp(1, room);
    let height = shown as u16 + 2;
    let border = app.palette.ink(Some(Color::Magenta));
    let pane = panel(frame, rows(body, 0, height), "Needs you", border);
    if alerts.is_empty() {
        put(
            frame,
            pane,
            0,
            Span::styled(lead(needs), app.palette.attention()),
        );
    }
    for (row, (id, worker)) in alerts.iter().take(shown).enumerate() {
        let room = usize::from(pane.width).saturating_sub(1);
        let line = if row + 1 == shown && alerts.len() > shown {
            Line::from(format!("… and {} more", alerts.len() - row)).dim()
        } else {
            let text = format!(" {:<12} {}", host(worker, false), worker.explanation());
            Line::from(vec![
                app.palette.state_glyph(&app.motion, *id, worker.state),
                Span::raw(truncate_end(&text, room)),
            ])
        };
        put(frame, pane, row as u16, line);
    }
    height
}

fn empty(frame: &mut Frame, body: Rect, app: &App, nobody: bool) {
    let text = if app.unavailable {
        "Workspace state is unavailable"
    } else if nobody {
        "No agents are working here yet"
    } else {
        "Agent details are not available yet"
    };
    let w = (width(text) as u16 + 6).min(body.width);
    let h = 5.min(body.height);
    let area = Rect::new(
        body.x + (body.width - w) / 2,
        body.y + (body.height - h) / 2,
        w,
        h,
    );
    let inner = panel(frame, area, "Workspace", Style::default().dim());
    put(frame, inner, 1, Line::from(text).centered());
}

fn lanes(area: Rect, count: u16) -> Vec<Rect> {
    let usable = u32::from(area.width.saturating_sub(2 * (count - 1)));
    (0..count)
        .map(|i| {
            let x = usable * u32::from(i) / u32::from(count);
            let end = usable * u32::from(i + 1) / u32::from(count);
            column(area, x as u16 + 2 * i, (end - x) as u16)
        })
        .collect()
}

fn track(app: &App, worker: &Worker) -> Line<'static> {
    let mut spans: Vec<Span> = (0..STAGES.len())
        .map(|i| match i.cmp(&worker.stage) {
            std::cmp::Ordering::Equal => {
                Span::styled("▰", app.palette.ink(worker.state.mark().2).bold())
            }
            std::cmp::Ordering::Less => "▰".dim(),
            std::cmp::Ordering::Greater => "▱".dim(),
        })
        .collect();
    let age = match worker.minutes_in_stage {
        0 => " now".to_owned(),
        m => format!(" {m}m"),
    };
    spans.push(age.dim());
    Line::from(spans)
}

fn board(frame: &mut Frame, area: Rect, app: &App, ids: &[usize], selected: Option<usize>) {
    let workers = &app.data().workers;
    let per_stage: Vec<Vec<usize>> = (0..STAGES.len())
        .map(|stage| {
            ids.iter()
                .copied()
                .filter(|&i| stage_of(app, i) == stage)
                .collect()
        })
        .collect();
    let high = per_stage.iter().map(Vec::len).max().unwrap_or(0);
    let step = usize::from(area.height.saturating_sub(1))
        .checked_div(high)
        .unwrap_or(1)
        .clamp(1, 4);
    for ((label, items), lane) in STAGES
        .iter()
        .zip(&per_stage)
        .zip(lanes(area, STAGES.len() as u16))
    {
        let count = items.len();
        let mut number = Span::raw(count.to_string()).dim();
        if count >= 3 && count == high {
            number = number.bold();
        }
        let bar = count
            .min(4)
            .min(usize::from(lane.width).saturating_sub(width(label) + 4));
        put(
            frame,
            lane,
            0,
            Line::from(vec![
                format!("{label} ").dim(),
                number,
                format!(" {}", "━".repeat(bar)).dim(),
            ]),
        );
        let fits = usize::from(lane.height.saturating_sub(1)) / step;
        let offset = items
            .iter()
            .position(|&i| Some(i) == selected)
            .map_or(0, |pos| (pos + 1).saturating_sub(fits));
        for (row, &id) in items.iter().skip(offset).enumerate() {
            let Some(worker) = workers.get(id) else {
                continue;
            };
            let y = 1 + (row * step) as u16;
            let name = host(worker, lane.width < 13);
            let room = usize::from(lane.width).saturating_sub(2);
            let glyph = app.palette.state_glyph(&app.motion, id, worker.state);
            put(
                frame,
                lane,
                y,
                Line::from(vec![
                    glyph,
                    Span::raw(format!(" {}", truncate_end(name, room))),
                ]),
            );
            if Some(id) == selected {
                frame
                    .buffer_mut()
                    .set_style(rows(lane, y, 1), Style::default().reversed());
            }
            if step >= 2 {
                let line = if worker.switching_owner {
                    let note = if lane.width >= 20 {
                        "Switching task owner"
                    } else {
                        "Switching owner"
                    };
                    Line::from(truncate_end(note, lane.width.into())).dim()
                } else {
                    track(app, worker)
                };
                put(frame, lane, y + 1, line);
            }
            if step >= 3 {
                let file = truncate_middle(worker.display_file(), lane.width.into());
                put(frame, lane, y + 2, Line::from(file).dim());
            }
        }
    }
}
