//! The LangSpan mark in Live, drawn from the shared pixel mark.

use super::theme::Tones;
use crate::cli::mark::{self, Ink};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

use mark::WIDTH;

/// The mark's lines, with coral and slate in Live's tones.
pub(super) fn lines(t: &Tones) -> Vec<Line<'static>> {
    let colour = |ink: Option<Ink>| -> Option<Color> {
        match ink? {
            Ink::Text => None,
            Ink::Coral => t.accent.fg,
            Ink::Slate => t.muted.fg,
        }
    };
    mark::cells(t.colors)
        .into_iter()
        .map(|row| {
            let spans: Vec<Span> = row
                .into_iter()
                .map(|(glyph, fg, bg)| {
                    let mut style = Style::new();
                    if let Some(fg) = colour(fg) {
                        style = style.fg(fg);
                    }
                    if let Some(bg) = colour(bg) {
                        style = style.bg(bg);
                    }
                    Span::styled(glyph.to_string(), style)
                })
                .collect();
            Line::from(spans)
        })
        .collect()
}

/// The lockup: the mark with the wordmark, version and tagline beside it,
/// then `below` under the text, all centred in `width`. Too narrow for the
/// mark and words side by side, it stacks them; under 24 columns it is the
/// words alone.
pub(super) fn lockup(t: &Tones, width: u16, below: Vec<Line<'static>>) -> Vec<Line<'static>> {
    let mut words = vec![
        Line::from(vec![
            Span::styled("LangSpan", Style::new().bold()),
            Span::styled(" Live", t.accent.bold()),
            Span::styled(format!("  {}", env!("CARGO_PKG_VERSION")), t.muted),
        ]),
        Line::styled("The shipping layer for AI coding agents", t.muted),
        Line::raw(""),
    ];
    // The mark sits beside the wordmark and tagline; longer lines below may
    // run on past them.
    let text = words.iter().map(Line::width).max().unwrap_or(0);
    words.extend(below);
    let block = words.iter().map(Line::width).max().unwrap_or(0);
    let pad = |line: Line<'static>, left: usize| {
        let mut spans = vec![Span::raw(" ".repeat(left))];
        spans.extend(line.spans);
        Line::from(spans)
    };
    let width = usize::from(width);
    let mark = usize::from(WIDTH);
    if width >= mark + 3 + text {
        let left = width.saturating_sub(mark + 3 + block) / 2;
        let rows = lines(t);
        // The words start level with the mark's third row.
        let top = 3;
        let height = rows.len().max(top + words.len());
        (0..height)
            .map(|i| {
                let mut spans = vec![Span::raw(" ".repeat(left))];
                match rows.get(i) {
                    Some(row) => spans.extend(row.spans.clone()),
                    None => spans.push(Span::raw(" ".repeat(mark))),
                }
                if let Some(word) = i.checked_sub(top).and_then(|w| words.get(w)) {
                    spans.push(Span::raw("   "));
                    spans.extend(word.spans.clone());
                }
                Line::from(spans)
            })
            .collect()
    } else if width >= 24 {
        let mut out: Vec<Line<'static>> = lines(t)
            .into_iter()
            .map(|row| pad(row, width.saturating_sub(mark) / 2))
            .collect();
        out.push(Line::raw(""));
        out.extend(words.into_iter().map(|w| pad(w, 1)));
        out
    } else {
        words
    }
}

/// `text` with a soft band of light sweeping across it every two seconds,
/// where colours blend and motion is on; plain muted text otherwise.
pub(super) fn shimmer(text: &str, t: &Tones, animate: bool, now_ms: u64) -> Line<'static> {
    if !(animate && t.blend) {
        return Line::styled(text.to_owned(), t.muted);
    }
    Line::from(sweep(text, [161, 161, 170], [244, 243, 239], now_ms))
}

/// `text` coloured `from`, with a band of `to` crossing it every two seconds.
pub(super) fn sweep(text: &str, from: [u8; 3], to: [u8; 3], now_ms: u64) -> Vec<Span<'static>> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::live::theme::Depth;
    use crate::cli::mark::HEIGHT;

    #[test]
    fn live_paints_the_mark_in_its_tones() {
        let plain = lines(&Tones::default());
        assert_eq!(plain.len(), usize::from(HEIGHT));
        assert!(plain.iter().all(|l| l.width() == usize::from(WIDTH)));
        assert!(
            plain
                .iter()
                .flat_map(|l| &l.spans)
                .all(|s| s.style == Style::new())
        );
        let coloured = lines(&Tones::new(Depth::True, false));
        let coral = Some(Color::Rgb(216, 120, 89));
        assert!(
            coloured
                .iter()
                .flat_map(|l| &l.spans)
                .any(|s| s.style.fg == coral)
        );
    }

    #[test]
    fn the_lockup_sets_the_words_beside_the_mark_and_stacks_when_narrow() {
        let t = Tones::default();
        let text = |lines: Vec<Line>| lines.iter().map(Line::to_string).collect::<Vec<_>>();
        let wide = text(lockup(&t, 100, vec![Line::raw("Waiting")]));
        assert_eq!(wide.len(), usize::from(HEIGHT));
        assert!(wide[3].contains("LangSpan Live"));
        assert!(wide[6].trim_end().ends_with("Waiting"));
        let narrow = text(lockup(&t, 40, vec![]));
        assert!(narrow.len() > usize::from(HEIGHT));
        assert_eq!(text(lockup(&t, 20, vec![])).len(), 3);
        let still = shimmer("Waiting", &t, true, 500);
        assert_eq!(still.spans.len(), 1);
        let moving = shimmer(
            "Waiting",
            &Tones::new(crate::cli::live::theme::Depth::True, false),
            true,
            500,
        );
        assert_eq!(moving.spans.len(), 7);
    }
}
