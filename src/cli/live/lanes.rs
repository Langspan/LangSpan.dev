//! The Lanes section: each session's recent work on one row of time, with a
//! line from a held write to the lane that held the file, and the selected
//! lane's steps in words beneath. The terminal form of the web Live view.

use super::theme::{Tones, focused};
use crate::dashboard::steps::{Card, Lane, Step};
use crate::dashboard::terminal::ago;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

fn sweep(text: &str, from: [u8; 3], to: [u8; 3], now_ms: u64) -> Vec<Span<'static>> {
    let count = text.chars().count().max(1) as f64;
    let phase = (now_ms % 2000) as f64 / 2000.0;
    let centre = phase * (count + 12.0) - 6.0;
    text.chars()
        .enumerate()
        .map(|(i, c)| {
            let distance = (i as f64 - centre).abs();
            let glow = (1.0 - distance / 6.0).clamp(0.0, 1.0);
            let mix =
                |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * glow).round() as u8;
            let colour = Color::Rgb(
                mix(from[0], to[0]),
                mix(from[1], to[1]),
                mix(from[2], to[2]),
            );
            Span::styled(c.to_string(), Style::new().fg(colour))
        })
        .collect()
}

/// The spans of time the section can show, narrowest first.
pub(super) const WINDOWS: [u64; 6] = [
    30_000,
    60_000,
    2 * 60_000,
    5 * 60_000,
    15 * 60_000,
    60 * 60_000,
];
/// A lane whose last step is this recent counts as working now.
const WORKING_MS: u64 = 15_000;
/// Steps closer than this are joined by a solid line; a longer pause is dotted.
const IDLE_MS: u64 = 30_000;

fn mark(card: &Card, t: &Tones) -> (char, Style, u8) {
    match card.step {
        Step::Held => ('▲', t.bad.bold(), 6),
        Step::Saved { .. } => ('✓', t.good.bold(), 5),
        Step::Edit => ('●', t.good, 4),
        Step::Sent => ('↗', t.accent, 3),
        Step::Got => ('↘', t.accent, 3),
        Step::Command => ('▪', Style::new(), 2),
        Step::Read => ('○', t.muted, 1),
    }
}

/// The legend, as marks and words, shortened to fit.
fn legend(width: u16, t: &Tones) -> Line<'static> {
    let items: [(&str, Style, &str); 8] = [
        ("●", t.good, "edited"),
        ("○", t.muted, "read"),
        ("▪", Style::new(), "command"),
        ("▲", t.bad, "held"),
        ("✓", t.good, "saved"),
        ("↗", t.accent, "sent"),
        ("↘", t.accent, "got"),
        ("┆", t.accent, "held by"),
    ];
    let mut spans = Vec::new();
    let mut used = 0;
    for (glyph, style, word) in items {
        let size = word.chars().count() + 4;
        if used + size > usize::from(width) {
            break;
        }
        used += size;
        spans.push(Span::styled(glyph, style));
        spans.push(Span::styled(format!(" {word}  "), t.muted));
    }
    Line::from(spans)
}

/// A name cut to `width` columns, with an ellipsis when cut.
fn fit(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return format!("{text:<width$}");
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// One card in words: its age, mark, what happened, the file and why.
pub(super) fn words(card: &Card, lanes: &[Lane], now_ms: u64, t: &Tones) -> Line<'static> {
    let (glyph, style, _) = mark(card, t);
    let mut spans = vec![
        Span::styled(
            format!("{:>4} ", ago(now_ms.saturating_sub(card.last_ms))),
            t.muted,
        ),
        Span::styled(format!("{glyph} "), style),
        Span::styled(card.title(), Style::new().bold()),
    ];
    if let Some(path) = card.paths.first() {
        spans.push(Span::raw(format!("  {path}")));
        if card.paths.len() > 1 {
            spans.push(Span::styled(
                format!(" +{} files", card.paths.len() - 1),
                t.muted,
            ));
        }
    }
    if card.count > 1 {
        let noun = if card.step == Step::Read {
            "reads"
        } else {
            "steps"
        };
        spans.push(Span::styled(format!(" · {} {noun}", card.count), t.muted));
    }
    if let Some(why) = card.why() {
        spans.push(Span::styled(format!(" · {why}"), t.muted));
    }
    if let Some(peer) = card.peer.and_then(|p| lanes.get(p)) {
        spans.push(Span::styled(format!(" · held by {}", peer.name), t.accent));
    }
    Line::from(spans)
}

/// The full record of one lane, for the inspector.
pub(super) fn record(lane: &Lane, lanes: &[Lane], now_ms: u64) -> String {
    let t = Tones::default();
    let mut text = format!(
        "{}\n{} · {}\n",
        lane.name,
        lane.agent,
        lane.session
            .split('.')
            .nth(1)
            .map_or(&*lane.session, |id| id)
    );
    for card in lane.cards.iter().rev() {
        text.push('\n');
        text.push_str(&words(card, lanes, now_ms, &t).to_string());
    }
    text
}

fn draw_empty(frame: &mut Frame<'_>, inside: Rect, t: &Tones) {
    let lines = vec![
        Line::raw(""),
        Line::raw("No timed work yet"),
        Line::styled(
            "Each agent's reads, edits, held writes and messages draw here as they happen.",
            t.muted,
        ),
    ];
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }),
        inside,
    );
}

/// Draw the lanes in `area`; return the screen row of each lane drawn, for clicks.
pub(super) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    lanes: &[Lane],
    now_ms: u64,
    window: u64,
    selected: usize,
    t: &Tones,
) -> Vec<(u16, usize)> {
    let title = format!(" Lanes · last {} · {} sessions ", ago(window), lanes.len());
    let block = focused(&title, t);
    let inside = block.inner(area);
    frame.render_widget(block, area);
    if lanes.is_empty() {
        draw_empty(frame, inside, t);
        return Vec::new();
    }
    let name = (inside.width / 4).clamp(8, 24);
    let strip = inside.width.saturating_sub(name + 2).max(1);
    let start = now_ms.saturating_sub(window);
    let column = |ms: u64| -> Option<usize> {
        if ms < start || ms > now_ms {
            return None;
        }
        let at = u128::from(ms - start) * u128::from(strip.saturating_sub(1))
            / u128::from(window.max(1));
        usize::try_from(at).ok()
    };
    let listed = usize::from(inside.height.saturating_sub(4)) * 2 / 3;
    let rows = lanes.len().min(listed.max(1));
    let offset = selected.saturating_sub(rows.saturating_sub(1));
    let mut grid: Vec<Vec<(char, Style, u8)>> = Vec::new();
    for lane in lanes {
        let mut row = vec![(' ', t.muted, 0u8); usize::from(strip)];
        let mut previous: Option<(&Card, usize)> = None;
        for card in &lane.cards {
            let Some(at) = column(card.first_ms) else {
                continue;
            };
            if let Some((before, from)) = previous {
                let joint = if card.first_ms.saturating_sub(before.last_ms) > IDLE_MS {
                    '┄'
                } else {
                    '─'
                };
                for cell in row.iter_mut().take(at).skip(from + 1) {
                    *cell = (joint, t.muted, 0);
                }
            }
            let end = column(card.last_ms).unwrap_or(at);
            let (glyph, style, rank) = mark(card, t);
            for cell in row.iter_mut().take(end + 1).skip(at) {
                if cell.2 < rank {
                    *cell = (glyph, style, rank);
                }
            }
            previous = Some((card, end));
        }
        grid.push(row);
    }
    for (l, lane) in lanes.iter().enumerate() {
        for card in lane.cards.iter().filter(|c| c.step == Step::Held) {
            let (Some(peer), Some(at)) = (card.peer, column(card.first_ms)) else {
                continue;
            };
            for between in l.min(peer) + 1..l.max(peer) {
                if let Some(cell) = grid.get_mut(between).and_then(|r| r.get_mut(at))
                    && cell.2 == 0
                {
                    *cell = ('┆', t.accent, 0);
                }
            }
            if let Some(cell) = grid.get_mut(peer).and_then(|r| r.get_mut(at))
                && cell.2 < 6
            {
                *cell = ('◆', t.accent.bold(), 6);
            }
        }
    }
    let mut lines = vec![legend(inside.width, t)];
    let mut hits = Vec::new();
    for (i, (lane, row)) in lanes.iter().zip(&grid).enumerate().skip(offset).take(rows) {
        let current = i == selected;
        let pointer = if current { "›" } else { " " };
        let style = if current {
            t.accent.bold()
        } else {
            Style::new()
        };
        let mut spans = vec![Span::styled(pointer, t.accent)];
        let label = fit(&lane.name, usize::from(name));
        let working = lane
            .cards
            .last()
            .is_some_and(|c| now_ms.saturating_sub(c.last_ms) <= WORKING_MS);
        if working && !current && t.blend {
            spans.extend(sweep(
                &label,
                [232, 230, 224],
                [216, 120, 89],
                crate::store::wall_now_ms(),
            ));
        } else {
            spans.push(Span::styled(label, style));
        }
        spans.push(Span::raw(" "));
        spans.extend(row.iter().map(|(c, s, _)| Span::styled(c.to_string(), *s)));
        hits.push((inside.y + u16::try_from(lines.len()).unwrap_or(0), i));
        lines.push(Line::from(spans));
    }
    let pad = " ".repeat(usize::from(name) + 2);
    let middle = format!("{} ago", ago(window / 2));
    let left = format!("{} ago", ago(window));
    let gap = usize::from(strip).saturating_sub(left.len() + middle.len() + 3) / 2;
    lines.push(Line::styled(
        format!("{pad}{left}{:gap$}{middle}{:gap$}now", "", ""),
        t.muted,
    ));
    if let Some(lane) = lanes.get(selected) {
        lines.push(Line::raw(""));
        lines.push(Line::from(vec![
            Span::styled(lane.name.clone(), Style::new().bold()),
            Span::styled(format!("  {}", lane.agent), t.muted),
        ]));
        let room = usize::from(inside.height).saturating_sub(lines.len());
        lines.extend(
            lane.cards
                .iter()
                .rev()
                .take(room)
                .map(|card| words(card, lanes, now_ms, t)),
        );
    }
    frame.render_widget(Paragraph::new(lines), inside);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    fn card(step: Step, at: u64, path: &str) -> Card {
        Card {
            step,
            first_ms: at,
            last_ms: at,
            count: 1,
            paths: vec![path.into()],
            again: false,
            refusal: Some(langspan_core::RefusalKind::Conflict),
            peer: None,
            seq: at,
        }
    }

    #[test]
    fn lanes_draw_marks_a_held_line_and_the_selected_lanes_words() {
        let mut held = card(Step::Held, 590_000, "a.rs");
        held.peer = Some(0);
        let lanes = vec![
            Lane {
                session: "claude-code.a".into(),
                name: "feat/x".into(),
                agent: "Claude Code".into(),
                cards: vec![card(Step::Edit, 580_000, "a.rs")],
            },
            Lane {
                session: "codex.m".into(),
                name: "main".into(),
                agent: "Codex".into(),
                cards: vec![card(Step::Read, 500_000, "b.rs")],
            },
            Lane {
                session: "codex.b".into(),
                name: "fix/y".into(),
                agent: "Codex".into(),
                cards: vec![held],
            },
        ];
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        let mut hits = Vec::new();
        terminal
            .draw(|f| {
                hits = draw(
                    f,
                    f.area(),
                    &lanes,
                    600_000,
                    WINDOWS[3],
                    2,
                    &Tones::default(),
                )
            })
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        for text in [
            "Lanes · last 5m · 3 sessions",
            "feat/x",
            "●",
            "○",
            "▲",
            "┆",
            "◆",
            "5m ago",
            "now",
            "Write held  a.rs · another agent is editing it · held by feat/x",
        ] {
            assert!(screen.contains(text), "missing {text:?}");
        }
        assert_eq!(hits.iter().map(|(_, l)| *l).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(record(&lanes[2], &lanes, 600_000).contains("Write held"));
    }
}
