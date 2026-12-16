use langspan_core::StateSummary;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Sparkline,
};

use super::{
    model::App,
    shell::{column, pluralize, put, rows, truncate_end, width},
};

pub(super) fn lead(needs_human: u32) -> String {
    if needs_human == 0 {
        "✓ All clear".into()
    } else {
        format!("! {}", pluralize(needs_human, "needs you", "need you"))
    }
}

pub(super) fn render(frame: &mut Frame, area: Rect, app: &App) {
    if app.unavailable {
        put(
            frame,
            area,
            0,
            Line::from("Workspace state is unavailable").style(app.palette.attention()),
        );
        return;
    }
    let summary = app.summary();
    headline(frame, area, app, &summary);
    today(frame, rows(area, 1, 1), &summary);
}

fn headline(frame: &mut Frame, area: Rect, app: &App, summary: &StateSummary) {
    let lead = lead(summary.needs_human);
    let style = if summary.needs_human > 0 {
        app.palette.attention()
    } else {
        app.palette.ok()
    };
    let mut spans = vec![Span::styled(lead.clone(), style)];
    let mut used = width(&lead) + 4;
    for (number, label) in [(summary.active, "working"), (summary.waiting, "waiting")] {
        spans.push(" · ".dim());
        spans.push(Span::raw(number.to_string()).bold());
        spans.push(Span::raw(format!(" {label}")));
        used += 4 + number.to_string().len() + label.len();
    }
    put(frame, area, 0, Line::from(spans));
    let measured = app.data().tokens_per_min;
    if measured == 0 {
        return;
    }
    let rate = rate(measured);
    let usage = summary.usage_pct;
    let mut burn = format!(
        "{rate} tok/min{}",
        usage.map_or_else(String::new, |p| format!("  {p}% usage"))
    );
    if used + width(&burn) > usize::from(area.width) {
        burn = format!(
            "{rate}/min{}",
            usage.map_or_else(String::new, |p| format!("  {p}%"))
        );
    }
    let slot = column(area, used as u16, area.width);
    put(
        frame,
        slot,
        0,
        Line::from(truncate_end(&burn, slot.width.into())).dim(),
    );
    let x = used + width(&burn) + 2;
    if usize::from(area.width) >= x + 10 {
        chart(
            frame,
            rows(column(area, x as u16, area.width), 0, 1),
            app,
            usage,
        );
    }
}

fn chart(frame: &mut Frame, area: Rect, app: &App, usage: Option<u8>) {
    let spark = match usage {
        Some(percent) if area.width >= 24 => {
            let filled = usize::from(percent.min(100)) / 10;
            let color = if percent >= 85 {
                Color::Yellow
            } else {
                Color::Green
            };
            put(
                frame,
                area,
                0,
                Line::from(vec![
                    Span::styled("━".repeat(filled), app.palette.ink(Some(color))),
                    Span::raw("┄".repeat(10 - filled)).dim(),
                ]),
            );
            column(area, 12, 24)
        }
        _ => column(area, 0, 24),
    };
    let history = &app.data().history;
    let start = history.len().saturating_sub(usize::from(spark.width));
    frame.render_widget(
        Sparkline::default()
            .data(history.get(start..).unwrap_or_default())
            .style(Style::default().dim()),
        spark,
    );
}

fn today(frame: &mut Frame, area: Rect, summary: &StateSummary) {
    let text = format!(
        "Today: {} shipped · {} · {}",
        summary.shipped_today,
        pluralize(
            summary.collisions_avoided_today,
            "conflict prevented",
            "conflicts prevented",
        ),
        pluralize(summary.broken_builds_today, "broken build", "broken builds"),
    );
    let mut line = Line::default();
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            line.push_span(" ".dim());
        }
        if word.chars().all(|c| c.is_ascii_digit()) {
            line.push_span(Span::raw(word.to_owned()));
        } else {
            line.push_span(word.to_owned().dim());
        }
    }
    put(frame, area, 0, line);
}

fn rate(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else if n.is_multiple_of(1000) {
        format!("{}k", n / 1000)
    } else {
        format!("{:.1}k", n as f64 / 1000.)
    }
}
