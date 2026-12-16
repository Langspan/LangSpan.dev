use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
};

use super::{
    header::lead,
    model::{App, Bucket, State, Worker},
    shell::{panel, put, rows, truncate_end, truncate_middle, width},
};

pub(super) fn render(frame: &mut Frame, body: Rect, app: &App, _wide: bool) {
    let data = app.data();
    if data.workers.is_empty() {
        let s = app.summary();
        let nobody = [s.active, s.waiting, s.needs_human, s.total] == [0; 4];
        empty(frame, body, app, nobody);
        return;
    }
    let ids = app.visible();
    let selected = ids.get(app.selection).copied();
    let height = (ids.len() as u16 + 2).clamp(3, body.height);
    let inner = panel(
        frame,
        rows(body, 0, height),
        "Agents",
        app.palette.focus(false),
    );
    agent_lanes(frame, inner, app, &ids, selected);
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
            let name = truncate_end(worker.display_name(), 16);
            let hint = if worker.focus_target().is_some() {
                "  w"
            } else {
                ""
            };
            let text = format!(" {name:<16} {}{hint}", worker.explanation());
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

fn agent_lanes(frame: &mut Frame, area: Rect, app: &App, ids: &[usize], selected: Option<usize>) {
    let workers = &app.data().workers;
    let fits = usize::from(area.height).max(1);
    let pos = selected
        .and_then(|id| ids.iter().position(|row| *row == id))
        .unwrap_or(0);
    let start = pos.saturating_sub(fits - 1);
    for (row, &id) in ids.iter().skip(start).take(fits).enumerate() {
        let Some(worker) = workers.get(id) else {
            continue;
        };
        let owner = worker
            .wait
            .and_then(|edge| workers.get(edge.owner))
            .map(Worker::display_name);
        let name = truncate_end(worker.display_name(), 24);
        let file = worker.display_file();
        let mut said = worker.clause(owner);
        if !file.is_empty() && !said.contains(file) {
            said = format!("{said} · {file}");
        }
        let clause = truncate_middle(
            &said,
            usize::from(area.width).saturating_sub(name.len() + 8),
        );
        let mut spans = vec![
            app.palette.state_glyph(&app.motion, id, worker.state),
            Span::raw(format!(" {name}")),
        ];
        if let Some(role) = worker.role() {
            spans.push(Span::raw(format!(" {role}")).dim());
        }
        spans.push(Span::raw(format!("  {clause}")));
        let mut line = Line::from(spans);
        if worker.state == State::Idle {
            line = line.dim();
        }
        let y = row as u16;
        put(frame, area, y, line);
        if Some(id) == selected {
            frame
                .buffer_mut()
                .set_style(rows(area, y, 1), Style::default().reversed());
        }
    }
}
