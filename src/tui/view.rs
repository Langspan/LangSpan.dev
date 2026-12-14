use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
};

use super::{
    model::{App, LAYOUTS},
    new_swarm, onboarding,
};

fn pluralize(count: u32, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

fn row_rect(area: Rect, y: u16) -> Rect {
    Rect::new(
        area.x,
        area.y + y,
        area.width,
        1.min(area.height.saturating_sub(y)),
    )
}

fn put<'a>(frame: &mut Frame, area: Rect, y: u16, line: impl Into<Line<'a>>) {
    if y < area.height {
        frame.render_widget(line.into(), row_rect(area, y));
    }
}

pub fn render(frame: &mut Frame, app: &App) {
    if let Some(setup) = &app.onboarding {
        onboarding::render(frame, setup, app.palette);
        if let Some(error) = &app.setup_error {
            let area = frame.area();
            if area.width >= 20 && area.height >= 4 {
                put(
                    frame,
                    area,
                    area.height - 2,
                    Line::from(format!(" ! {error}")).style(app.palette.ink(Some(Color::Red))),
                );
            }
        }
        return;
    }
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let data = app.data();
    let summary = app.summary();
    let conflicts = data.conflicts();
    let tab_progress = format!("1 {}", LAYOUTS.first().copied().unwrap_or("Progress"));
    let tab_map = if conflicts == 0 {
        format!("2 {}", LAYOUTS.get(1).copied().unwrap_or("Map"))
    } else {
        format!(
            "2 {} ·{conflicts}",
            LAYOUTS.get(1).copied().unwrap_or("Map")
        )
    };
    let brand = " ◆ LangSpan";
    let tabs_width =
        Line::from(tab_progress.as_str()).width() + 2 + Line::from(tab_map.as_str()).width();
    let brand_width = Line::from(brand).width();
    let pad = usize::from(area.width).saturating_sub(brand_width + tabs_width);
    let progress_style = if app.layout == 0 {
        app.palette.accent().bold()
    } else {
        app.palette.focus(false)
    };
    let map_style = if app.layout == 1 {
        app.palette.accent().bold()
    } else if conflicts > 0 {
        app.palette.attention()
    } else {
        app.palette.focus(false)
    };
    put(
        frame,
        area,
        0,
        Line::from(vec![
            Span::styled(brand, app.palette.accent().bold()),
            Span::raw(" ".repeat(pad)),
            Span::styled(tab_progress, progress_style),
            Span::raw("  "),
            Span::styled(tab_map, map_style),
        ]),
    );

    let (lead_text, lead_style) = if summary.needs_human == 0 {
        ("✓ All clear".to_string(), app.palette.ok())
    } else {
        (
            format!(
                "! {}",
                pluralize(summary.needs_human, "needs you", "need you")
            ),
            app.palette.attention(),
        )
    };
    put(
        frame,
        area,
        1,
        Line::from(vec![
            Span::raw(" "),
            Span::styled(lead_text, lead_style),
            Span::raw(" · ").dim(),
            Span::raw(summary.active.to_string()).bold(),
            Span::raw(" working"),
            Span::raw(" · ").dim(),
            Span::raw(summary.waiting.to_string()).bold(),
            Span::raw(" waiting"),
        ]),
    );

    let value_line = format!(
        " Today: {} shipped · {} · {}",
        summary.shipped_today,
        pluralize(
            summary.collisions_avoided_today,
            "conflict prevented",
            "conflicts prevented",
        ),
        pluralize(summary.broken_builds_today, "broken build", "broken builds"),
    );
    put(frame, area, 2, Line::from(value_line).dim());

    let visible = app.visible();
    if visible.is_empty() {
        put(frame, area, 4, Line::from(" No active work").dim());
    } else {
        for (row, worker_id) in visible.into_iter().enumerate() {
            let y = 4 + row as u16;
            if y >= area.height {
                break;
            }
            let Some(worker) = data.workers.get(worker_id) else {
                continue;
            };
            let glyph = app
                .palette
                .state_glyph(&app.motion, worker_id, worker.state);
            put(
                frame,
                area,
                y,
                Line::from(vec![
                    Span::raw(" "),
                    glyph,
                    Span::raw(format!(" {}  {}", worker.name, worker.file)),
                ]),
            );
        }
    }
    if let Some(swarm) = &app.new_swarm {
        let body = Rect::new(
            area.x,
            area.y.saturating_add(3),
            area.width,
            area.height.saturating_sub(3),
        );
        if body.width >= 20 && body.height >= 4 {
            new_swarm::render(frame, body, swarm, app.palette);
        }
    }
}
