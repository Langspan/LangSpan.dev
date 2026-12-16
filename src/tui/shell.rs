use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Padding},
};

use super::{drawer, map};
use super::{
    header,
    model::{App, LAYOUTS},
    motion::Palette,
    new_swarm, onboarding, progress,
};

pub(crate) const MIN_SIZE: (u16, u16) = (58, 14);

struct Action {
    hint: Option<&'static str>,
    help: Option<(&'static str, &'static str)>,
    keep: u8,
}

fn actions(app: &App) -> Vec<Action> {
    let selectable = app.visible().get(app.selection).is_some();
    let open = drawer_open(app);
    let summary = app.summary();
    let finished = summary.settled + summary.snoozed > 0;
    let act = |hint, help, keep| Action { hint, help, keep };
    [
        (
            selectable,
            act(Some("↑↓ select"), Some(("↑ ↓", "select an agent")), 4),
        ),
        (
            selectable && !open,
            act(
                Some("⏎ details"),
                Some(("⏎", "details: why it's waiting, what happened")),
                3,
            ),
        ),
        (open, act(Some("PgUp/PgDn scroll"), None, 2)),
        (
            true,
            act(
                open.then_some("Esc close"),
                Some(("Esc", "close details or this panel")),
                3,
            ),
        ),
        (true, act(None, Some(("1  2", "Progress · Map")), 0)),
        (!open, act(Some("? keys"), None, 1)),
        (
            true,
            act(
                (!open).then_some("n new swarm"),
                Some(("n", "start a new swarm")),
                2,
            ),
        ),
        (finished, act(None, Some(("s", "show finished agents")), 0)),
        (
            true,
            act(
                Some("q quit"),
                Some(("q", "quit (agents keep running)")),
                u8::MAX,
            ),
        ),
    ]
    .into_iter()
    .filter_map(|(on, action)| on.then_some(action))
    .collect()
}

pub(super) fn pluralize(count: u32, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

pub(super) fn width(text: &str) -> usize {
    Line::from(text).width()
}

fn edges(text: &str, head: usize, tail: usize) -> String {
    let take = |chars: &mut dyn Iterator<Item = char>, mut room: usize| {
        chars
            .take_while(|c| match room.checked_sub(width(&c.to_string())) {
                Some(rest) => {
                    room = rest;
                    true
                }
                None => false,
            })
            .collect::<String>()
    };
    let prefix = take(&mut text.chars(), head);
    let suffix: String = take(&mut text.chars().rev(), tail).chars().rev().collect();
    format!("{prefix}…{suffix}")
}

pub(super) fn truncate_end(text: &str, limit: usize) -> String {
    match limit {
        _ if width(text) <= limit => text.into(),
        0 => String::new(),
        _ => edges(text, limit - 1, 0),
    }
}

pub(super) fn truncate_middle(text: &str, limit: usize) -> String {
    match limit {
        _ if width(text) <= limit => text.into(),
        0 => String::new(),
        _ => edges(text, (limit - 1) / 2, limit / 2),
    }
}

pub(super) fn column(area: Rect, x: u16, w: u16) -> Rect {
    let x = x.min(area.width);
    Rect::new(area.x + x, area.y, w.min(area.width - x), area.height)
}

pub(super) fn rows(area: Rect, y: u16, h: u16) -> Rect {
    let y = y.min(area.height);
    Rect::new(area.x, area.y + y, area.width, h.min(area.height - y))
}

pub(super) fn put<'a>(frame: &mut Frame, area: Rect, y: u16, line: impl Into<Line<'a>>) {
    if y < area.height {
        frame.render_widget(line.into(), rows(area, y, 1));
    }
}

fn drawer_open(app: &App) -> bool {
    app.expanded && app.visible().get(app.selection).is_some()
}

pub(super) fn hint_row(app: &App, room: usize) -> String {
    let mut units: Vec<(&str, u8)> = actions(app)
        .iter()
        .filter_map(|a| a.hint.map(|hint| (hint, a.keep)))
        .collect();
    let join = |units: &[(&str, u8)]| {
        units
            .iter()
            .map(|(hint, _)| *hint)
            .collect::<Vec<_>>()
            .join("  ")
    };
    while width(&join(&units)) > room {
        let Some(drop) = units
            .iter()
            .enumerate()
            .filter(|(_, (_, keep))| *keep < u8::MAX)
            .min_by_key(|(i, (_, keep))| (*keep, usize::MAX - i))
            .map(|(i, _)| i)
        else {
            break;
        };
        units.remove(drop);
    }
    truncate_end(&join(&units), room)
}

pub(super) fn keys_overlay(frame: &mut Frame, body: Rect, app: &App) {
    if !app.help {
        return;
    }
    let title = "Keys";
    let mut lines: Vec<Line> = actions(app)
        .iter()
        .filter_map(|a| a.help)
        .map(|(key, action)| {
            Line::from(vec![
                Span::styled(format!("{key:<8}"), app.palette.accent().bold()),
                Span::raw(action),
            ])
        })
        .collect();
    let room = usize::from(body.height.saturating_sub(2));
    if lines.len() > room {
        let quit = lines.pop();
        lines.truncate(room.saturating_sub(1));
        lines.extend(quit);
    } else if lines.len() + 2 <= room {
        lines.push(Line::default());
        lines.push(Line::from("Any key closes this.").dim());
        if lines.len() + 2 <= room {
            lines.insert(0, Line::default());
            lines.push(Line::default());
        }
    }
    let inner = lines.iter().map(Line::width).max().unwrap_or(0);
    let w = u16::try_from(inner.max(width(title) + 2) + 4)
        .unwrap_or(u16::MAX)
        .min(body.width);
    let h = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(body.height);
    let x = body.x + (body.width - w) / 2;
    let y = body.y + (body.height - h) / 2;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    let inside = panel(frame, rect, title, app.palette.accent());
    for (row, line) in lines.into_iter().enumerate() {
        put(frame, inside, row as u16, line);
    }
}

pub(super) fn panel(frame: &mut Frame, area: Rect, title: &str, border: Style) -> Rect {
    let block = Block::bordered()
        .padding(Padding::horizontal(1))
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title(Span::styled(format!(" {title} "), Style::default().bold()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

pub fn render(frame: &mut Frame, app: &App) {
    if let Some(setup) = &app.onboarding {
        onboarding::render(frame, setup, app.palette);
        if let Some(error) = &app.setup_error {
            render_setup_error(frame, error, app.palette);
        }
        return;
    }
    let screen = frame.area();
    if screen.width < MIN_SIZE.0 || screen.height < MIN_SIZE.1 {
        let note = format!(
            "Terminal too small · make it at least {}×{}",
            MIN_SIZE.0, MIN_SIZE.1
        );
        let y = screen.height.saturating_sub(1) / 2;
        let note = if width(&note) > usize::from(screen.width) {
            format!("Resize to {}×{}", MIN_SIZE.0, MIN_SIZE.1)
        } else {
            note
        };
        put(frame, screen, y, Line::from(note).centered().dim());
        return;
    }
    let area = column(screen, 1, screen.width - 2);
    tabs(frame, area, app);
    header::render(frame, rows(area, 1, 2), app);
    put(
        frame,
        area,
        area.height - 1,
        Line::from(hint_row(app, area.width.into())).dim(),
    );
    let summary = app.summary();
    let tucked = app.layout == 0 && !drawer_open(app) && summary.settled + summary.snoozed > 0;
    if tucked {
        let (done, later) = if app.show_hidden {
            ("✓ ", "◷ ")
        } else {
            ("", "")
        };
        let note = format!(
            "s  {done}{} settled · {later}{} snoozed",
            summary.settled, summary.snoozed
        );
        put(frame, area, area.height - 2, Line::from(note).dim());
    }
    let body_area = rows(area, 3, area.height - 4 - u16::from(tucked));
    let mut body = body_area;
    if summary.needs_human > 0 {
        let height = progress::needs_you(frame, body, app, summary.needs_human);
        body = rows(body, height, body.height.saturating_sub(height));
    }
    if let Some(text) = &app.data().notice {
        let height = banner(frame, body, app, text);
        body = rows(body, height, body.height.saturating_sub(height));
    }
    let wide = screen.width >= 120;
    let content = drawer::content(body, app, wide);
    if app.layout == 0 {
        progress::render(frame, content, app, screen.width > 80);
    } else {
        let fit = map::height(app).min(content.height);
        let map_area = if drawer_open(app) {
            content
        } else {
            rows(content, 0, fit)
        };
        map::render(frame, map_area, app);
    }
    drawer::render(frame, body, app, wide);
    keys_overlay(frame, rows(area, 1, area.height - 2), app);
    if let Some(swarm) = &app.new_swarm {
        new_swarm::render(frame, body_area, swarm, app.palette);
    }
    if let Some(error) = app.launch_error() {
        render_setup_error(frame, error, app.palette);
    }
}

fn render_setup_error(frame: &mut Frame, error: &str, palette: Palette) {
    let area = frame.area();
    if area.width < 20 || area.height < 4 {
        return;
    }
    let text = truncate_end(&format!(" ! {error}"), area.width.into());
    put(
        frame,
        area,
        area.height - 2,
        Line::from(text).style(palette.ink(Some(Color::Red))),
    );
}

fn banner(frame: &mut Frame, body: Rect, app: &App, text: &str) -> u16 {
    let room = usize::from(body.width.saturating_sub(2));
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let full = lines
            .last()
            .is_some_and(|row| !row.is_empty() && width(row) + 1 + width(word) > room);
        if full {
            lines.push(String::new());
        }
        if let Some(row) = lines.last_mut() {
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
        }
    }
    let ink = app.palette.ink(Some(Color::Yellow));
    for (y, row) in lines.iter().enumerate() {
        let line = Line::from(vec![Span::styled("▌ ", ink), Span::raw(row.clone())]);
        put(frame, body, y as u16, line);
    }
    lines.len() as u16 + 1
}

fn tabs(frame: &mut Frame, area: Rect, app: &App) {
    put(
        frame,
        area,
        0,
        Span::styled("◆ LangSpan", app.palette.accent().bold()),
    );
    let conflicts = app.data().conflicts();
    let spans: Vec<Span> = LAYOUTS
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let flagged = i == 1 && conflicts > 0;
            let text = match flagged {
                true => format!("  {} {label} ·{conflicts}", i + 1),
                false => format!("  {} {label}", i + 1),
            };
            let style = match (flagged, app.layout == i) {
                (true, true) => app.palette.ink(Some(Color::Yellow)).bold().reversed(),
                (true, false) => app.palette.ink(Some(Color::Yellow)).bold(),
                (false, true) => app.palette.accent().bold(),
                (false, false) => Style::default().dim(),
            };
            Span::styled(text, style)
        })
        .collect();
    put(frame, area, 0, Line::from(spans).right_aligned());
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wired;
