use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding},
};

use super::{drawer, map};
use super::{
    header,
    model::{App, LAYOUTS},
    new_swarm, onboarding, progress,
};

const MIN_SIZE: (u16, u16) = (60, 16);
const HINTS: &str = "↑↓ select  1 Progress  2 Map  n new swarm  q quit";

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

fn hints(app: &App) -> String {
    if drawer_open(app) {
        return "↑↓ select  PgUp/PgDn scroll  Esc close  q quit".into();
    }
    if app.visible().get(app.selection).is_none() {
        return HINTS.into();
    }
    HINTS.replacen("↑↓ select", "↑↓ select  ⏎ details", 1)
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
    let screen = frame.area();
    if screen.width < MIN_SIZE.0 || screen.height < MIN_SIZE.1 {
        let note = format!(
            "Terminal too small · make it at least {}×{}",
            MIN_SIZE.0, MIN_SIZE.1
        );
        let y = screen.height.saturating_sub(1) / 2;
        put(frame, screen, y, Line::from(note).centered().dim());
        return;
    }
    if let Some(setup) = &app.onboarding {
        onboarding::render(frame, setup, app.palette);
        if let Some(error) = &app.onboarding_error {
            let y = screen.height.saturating_sub(2);
            let msg = truncate_end(&format!(" ! {error}"), screen.width.into());
            put(
                frame,
                screen,
                y,
                Line::from(msg).style(app.palette.ink(Some(Color::Red))),
            );
        }
        return;
    }
    let area = column(screen, 1, screen.width - 2);
    tabs(frame, area, app);
    header::render(frame, rows(area, 1, 2), app);
    let footer = match (&app.new_swarm, &app.launch_error) {
        (None, Some(error)) => Line::from(truncate_end(&format!("! {error}"), area.width.into()))
            .style(app.palette.ink(Some(Color::Red))),
        _ => Line::from(truncate_end(HINTS, area.width.into())).dim(),
    };
    put(frame, area, area.height - 1, footer);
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
    let full_body = rows(area, 3, area.height - 4 - u16::from(tucked));
    let mut body = full_body;
    if summary.needs_human > 0 {
        let height = progress::needs_you(frame, body, app, summary.needs_human);
        body = rows(body, height, body.height.saturating_sub(height));
    }
    let wide = screen.width >= 120;
    let content = drawer::content(body, app, wide);
    if app.layout == 0 {
        progress::render(frame, content, app, screen.width > 80);
        drawer::render(frame, body, app, wide);
        put(
            frame,
            area,
            area.height - 1,
            Line::from(format!(
                "{:<width$}",
                truncate_end(&hints(app), area.width.into()),
                width = usize::from(area.width)
            ))
            .dim(),
        );
    } else {
        let fit = map::height(app).min(content.height);
        let map_area = if drawer_open(app) {
            content
        } else {
            rows(content, 0, fit)
        };
        map::render(frame, map_area, app);
        drawer::render(frame, body, app, wide);
        put(
            frame,
            area,
            area.height - 1,
            Line::from(format!(
                "{:<width$}",
                truncate_end(&hints(app), area.width.into()),
                width = usize::from(area.width)
            ))
            .dim(),
        );
    }
    if let Some(swarm) = &app.new_swarm {
        new_swarm::render(frame, full_body, swarm, app.palette);
    };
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
