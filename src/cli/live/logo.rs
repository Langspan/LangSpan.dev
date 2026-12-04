//! Ember, LangSpan's mark, in the terminal interface's tones.

use super::theme::{Depth, Tones};
use crate::cli::ember::{self, Ink, Light, Pose};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use ember::WIDTH;

/// Ember's deep red at the terminal's depth; none without colour.
fn body(t: &Tones) -> Option<Color> {
    let [r, g, b] = ember::BODY_RGB;
    match t.depth {
        Depth::None => None,
        Depth::Sixteen => Some(Color::Red),
        Depth::Indexed => Some(Color::Indexed(ember::BODY_INDEXED)),
        Depth::True => Some(Color::Rgb(r, g, b)),
    }
}

/// The style of a light: the antenna tips, the sign and the state word.
pub(super) fn light(t: &Tones, light: Light) -> Style {
    let [r, g, b] = ember::light_rgb(light, t.on_light);
    let colour = match (t.depth, light) {
        (Depth::None, _) => return Style::new(),
        (Depth::Sixteen, Light::Dim) => return Style::new().add_modifier(Modifier::DIM),
        (Depth::Sixteen, Light::Amber) => Color::Yellow,
        (Depth::Sixteen, Light::Teal) => Color::Cyan,
        (Depth::Indexed, light) => Color::Indexed(ember::light_indexed(light)),
        (Depth::True, _) => Color::Rgb(r, g, b),
    };
    Style::new().fg(colour)
}

/// Ember's lines in `pose`.
pub(super) fn lines(t: &Tones, pose: Pose) -> Vec<Line<'static>> {
    let tip = light(t, pose.mood.light());
    let colour = |ink: Option<Ink>| -> Option<Color> {
        match ink? {
            Ink::Text => None,
            Ink::Body => body(t),
            // Sixteen colours dim the tips with a modifier, which a
            // background can't take: dark grey stands in.
            Ink::Tip => tip.fg.or(Some(Color::DarkGray)),
        }
    };
    ember::cells(pose, t.colors)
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

/// Applies `line.style` onto each span so combining lines keeps the style of
/// `Line::styled` inputs (the state word, tagline and error lines).
fn styled_spans(line: &Line<'static>) -> Vec<Span<'static>> {
    line.spans
        .iter()
        .map(|s| Span::styled(s.content.clone(), line.style.patch(s.style)))
        .collect()
}

/// Wraps `line` on space boundaries to fit `width` with `left` leading spaces,
/// keeping each span's style intact.
fn wrap_line(line: Line<'static>, width: usize, left: usize) -> Vec<Line<'static>> {
    let spans = styled_spans(&line);
    if spans.is_empty() || left + line.width() <= width {
        let mut padded = Vec::with_capacity(spans.len() + usize::from(left > 0));
        if left > 0 {
            padded.push(Span::raw(" ".repeat(left)));
        }
        padded.extend(spans);
        return vec![Line::from(padded)];
    }
    let avail = width.saturating_sub(left).max(1);
    let mut out = Vec::new();
    let mut row: Vec<Span<'static>> = if left > 0 {
        vec![Span::raw(" ".repeat(left))]
    } else {
        Vec::new()
    };
    let mut used = 0usize;
    for span in spans {
        let style = span.style;
        for word in span.content.split_whitespace() {
            let w = Span::raw(word).width();
            let gap = usize::from(used > 0);
            if used > 0 && used + gap + w > avail {
                out.push(Line::from(std::mem::take(&mut row)));
                if left > 0 {
                    row.push(Span::raw(" ".repeat(left)));
                }
                used = 0;
            }
            if used > 0 {
                row.push(Span::styled(" ", style));
                used += 1;
            }
            row.push(Span::styled(word.to_owned(), style));
            used += w;
        }
    }
    if used > 0 || out.is_empty() {
        out.push(Line::from(row));
    }
    out
}

/// The lockup: Ember with the wordmark, version, tagline and the state in
/// a word beside it, then `below` under the text, all centred in `width`.
/// Too narrow for Ember and words side by side, it stacks them; under 24
/// columns it is the words alone.
pub(super) fn lockup(
    t: &Tones,
    width: u16,
    pose: Pose,
    below: Vec<Line<'static>>,
) -> Vec<Line<'static>> {
    let mut words = vec![
        Line::from(vec![
            Span::styled("LangSpan", Style::new().bold()),
            Span::styled(format!("  {}", env!("CARGO_PKG_VERSION")), t.muted),
        ]),
        Line::styled("The shipping layer for AI coding agents", t.muted),
        Line::styled(pose.mood.word(), light(t, pose.mood.light())),
        Line::raw(""),
    ];
    // Ember sits beside the wordmark, tagline and state; longer lines below
    // may run on past them.
    let text = words.iter().map(Line::width).max().unwrap_or(0);
    words.extend(below);
    let block = words.iter().map(Line::width).max().unwrap_or(0);
    let pad = |line: Line<'static>, left: usize| {
        let mut spans = vec![Span::raw(" ".repeat(left))];
        spans.extend(styled_spans(&line));
        Line::from(spans)
    };
    let width = usize::from(width);
    let mark = usize::from(WIDTH);
    if width >= mark + 3 + text {
        let left = width.saturating_sub(mark + 3 + block) / 2;
        let rows = lines(t, pose);
        // The words start level with Ember's antennae.
        let top = 1;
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
                    spans.extend(styled_spans(word));
                }
                Line::from(spans)
            })
            .collect()
    } else if width >= 24 {
        let mut out: Vec<Line<'static>> = lines(t, pose)
            .into_iter()
            .map(|row| pad(row, width.saturating_sub(mark) / 2))
            .collect();
        out.push(Line::raw(""));
        out.extend(words.into_iter().flat_map(|w| wrap_line(w, width, 1)));
        out
    } else {
        words
            .into_iter()
            .map(|w| Line::from(styled_spans(&w)))
            .collect()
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
    use crate::cli::ember::{HEIGHT, Mood};

    const RESTING: Pose = Pose {
        mood: Mood::Resting,
        blink: false,
        hop: false,
    };

    #[test]
    fn the_lockup_sets_the_words_beside_ember_and_stacks_when_narrow() {
        let t = Tones::default();
        let text = |lines: Vec<Line>| lines.iter().map(Line::to_string).collect::<Vec<_>>();
        let wide = text(lockup(&t, 100, RESTING, vec![Line::raw("Waiting")]));
        assert_eq!(wide.len(), 6);
        assert!(wide[1].contains("LangSpan  "), "{}", wide[1]);
        assert!(wide[3].trim_end().ends_with("Resting"), "{}", wide[3]);
        assert!(wide[5].trim_end().ends_with("Waiting"));
        let narrow = text(lockup(&t, 40, RESTING, vec![]));
        assert!(narrow.len() > usize::from(HEIGHT));
        assert_eq!(text(lockup(&t, 20, RESTING, vec![])).len(), 4);
        let still = shimmer("Waiting", &t, true, 500);
        assert_eq!(still.spans.len(), 1);
        let moving = shimmer("Waiting", &Tones::new(Depth::True, false), true, 500);
        assert_eq!(moving.spans.len(), 7);
    }
}
