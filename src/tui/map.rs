use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
};

use super::{
    model::{App, Fixture, State, Worker},
    shell::{column, panel, put, rows, truncate_end, truncate_middle, width},
};

fn is_root(data: &Fixture, id: usize) -> bool {
    data.workers.get(id).is_some_and(|w| w.wait.is_none())
        && data
            .workers
            .iter()
            .any(|child| child.wait.is_some_and(|edge| edge.owner == id))
}

fn roots(data: &Fixture, ids: &[usize]) -> usize {
    ids.iter().filter(|&&id| is_root(data, id)).count()
}

pub(super) fn height(app: &App) -> u16 {
    let data = app.data();
    let ids = data.map_order();
    (ids.len() + roots(data, &ids).saturating_sub(1) + 4) as u16
}

fn suffix(worker: &Worker, narrow: bool) -> &'static str {
    match worker.state {
        _ if worker.switching_owner && narrow => " Switching task owner",
        _ if worker.switching_owner => " · Switching task owner",
        _ if worker.wait.is_some() => " (paused · waiting)",
        _ if worker.live.wait_kind == Some(langspan_core::WaitKind::Permission) => {
            " · permission prompt"
        }
        _ if worker.live.wait_kind == Some(langspan_core::WaitKind::Question) => " · question",
        State::Moving => " · editing",
        State::Hold => " · needs your OK",
        State::Stalled => " · stuck",
        State::Failed => " · checks failed",
        State::Idle => " · idle",
        State::Settled => " · finished",
        State::Soaking => " · watching",
        State::Waiting => " · waiting",
    }
}

fn node(app: &App, area: Rect, ids: &[usize], pos: usize) -> Option<Line<'static>> {
    let data = app.data();
    let id = *ids.get(pos)?;
    let worker = data.workers.get(id)?;
    let connector = worker.wait.map_or("", |_| "──✗ ");
    let tail = suffix(worker, area.width < 60);
    let name = worker.display_name();
    let glyph = app.palette.state_glyph(&app.motion, id, worker.state);
    let badge = width(&format!("[{} {name}] ", glyph.content));
    let file = worker.display_file();
    let fixed = 6 + width(connector) + badge + width(tail) + width(file).min(8);
    let prefix = worker.wait.map_or_else(String::new, |edge| {
        let sibling = ids.get(pos + 1).is_some_and(|&next| {
            data.workers
                .get(next)
                .and_then(|w| w.wait)
                .is_some_and(|e| e.owner == edge.owner)
        });
        let branch = if sibling { "├─" } else { "└─" };
        let room = usize::from(area.width).saturating_sub(fixed);
        let label = worker.wait_label().unwrap_or_default();
        format!("  {branch} {} ", truncate_end(&label, room))
    });
    let used = width(&prefix) + width(connector) + badge + width(tail);
    let path = truncate_middle(file, usize::from(area.width).saturating_sub(used));
    let name = match is_root(data, id) {
        true => Span::raw(name.to_owned()).bold(),
        false => Span::raw(name.to_owned()),
    };
    let line = Line::from(vec![
        prefix.dim(),
        Span::styled(connector, app.palette.ink(Some(Color::Yellow))),
        Span::raw("["),
        glyph,
        Span::raw(" "),
        name,
        Span::raw(format!("] {path}")),
        Span::raw(tail).dim(),
    ]);
    let edge_changed = app.motion.recent_change.is_some_and(|(changed, _)| {
        data.workers
            .get(changed)
            .and_then(|w| w.wait)
            .is_some_and(|edge| changed == id || edge.owner == id)
            && app.motion.is_recent(changed)
            && app.palette.color
    });
    Some(match edge_changed {
        true => line.underlined(),
        false => line,
    })
}

pub(super) fn render(frame: &mut Frame, area: Rect, app: &App) {
    let data = app.data();
    let ids = data.map_order();
    let selected = ids.get(app.selection).copied();
    let spaced = ids.len() + roots(data, &ids).saturating_sub(1) + 2;
    let separate = usize::from(area.height) >= spaced;
    let inner = if area.height > 7 && usize::from(area.height) >= spaced + 2 {
        panel(frame, area, "Active dependencies", app.palette.focus(false))
    } else {
        column(area, 1, area.width.saturating_sub(2))
    };
    if ids.is_empty() {
        put(frame, inner, 0, "Nothing is being edited right now".dim());
        return;
    }
    let mut lines: Vec<(Option<usize>, Line)> = Vec::new();
    let mut islands = false;
    for (pos, &id) in ids.iter().enumerate() {
        let root = is_root(data, id);
        let contested = root || data.workers.get(id).is_some_and(|w| w.wait.is_some());
        if !contested && !islands {
            islands = true;
            lines.push((None, Line::default()));
            lines.push((None, Line::from("Independent (no overlap)").dim()));
        }
        if separate && root && lines.iter().any(|(id, _)| id.is_some()) {
            lines.push((None, Line::default()));
        }
        if let Some(line) = node(app, inner, &ids, pos) {
            lines.push((Some(id), line));
        }
    }
    let start = lines
        .iter()
        .position(|(id, _)| id.is_some() && *id == selected)
        .map_or(0, |i| (i + 1).saturating_sub(inner.height.into()));
    for (y, (id, line)) in lines
        .into_iter()
        .skip(start)
        .take(inner.height.into())
        .enumerate()
    {
        put(frame, inner, y as u16, line);
        if id.is_some() && id == selected {
            frame
                .buffer_mut()
                .set_style(rows(inner, y as u16, 1), Style::default().reversed());
        }
    }
}

#[cfg(test)]
mod tests;
