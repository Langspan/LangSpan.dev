//! The LangSpan mark as pixel art: `docs/assets/brand/langspan-icon-light.svg`
//! sampled to 16 × 16 and drawn with half blocks, two pixels to a cell.

use super::theme::Tones;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

/// `k` ink, `c` coral, `s` slate, `.` empty: the icon's three colours.
const PIXELS: [&str; 16] = [
    ".......kkk......",
    ".....kkkkccccs..",
    "...kkkkccccsss..",
    ".kkkkccccssss...",
    "kkkccccssss.....",
    "kkcccssss.kkk...",
    "kkccsss.ccc.kkk.",
    "kkccc....cccckkk",
    "kkkcccc....ccckk",
    ".kkk.ccc.ssscckk",
    "...kkk.ssssccckk",
    ".....sssscccckkk",
    "...sssscccckkkk.",
    "..ssscccckkkk...",
    "..scccc.kkk.....",
    "......kkk.......",
];

/// Columns and rows the mark takes.
pub(super) const WIDTH: u16 = 16;
pub(super) const HEIGHT: u16 = 8;

/// The mark's lines. Ink is the terminal's own text colour, so the mark
/// suits a light or dark theme; without colour it is one silhouette.
pub(super) fn lines(t: &Tones) -> Vec<Line<'static>> {
    let colour = |pixel: u8| -> Option<Option<Color>> {
        match pixel {
            b'.' => None,
            b'c' if t.colors => Some(t.accent.fg),
            b's' if t.colors => Some(t.muted.fg),
            // Ink: no colour of its own, so the terminal's foreground.
            _ => Some(None),
        }
    };
    let empty: &[u8] = &[];
    PIXELS
        .chunks(2)
        .map(|pair| {
            let top = pair.first().map_or(empty, |row| row.as_bytes());
            let bottom = pair.get(1).map_or(empty, |row| row.as_bytes());
            let spans = top
                .iter()
                .zip(bottom)
                .map(|(a, b)| match (colour(*a), colour(*b)) {
                    (None, None) => Span::raw(" "),
                    (Some(a), None) => Span::styled("▀", paint(a, None)),
                    (None, Some(b)) => Span::styled("▄", paint(b, None)),
                    (Some(a), Some(b)) if a == b => Span::styled("█", paint(a, None)),
                    // Ink can only be a foreground, so it takes the half it is in.
                    (Some(None), Some(b)) => Span::styled("▀", paint(None, b)),
                    (Some(a), Some(b)) => Span::styled("▄", paint(b, a)),
                });
            Line::from(spans.collect::<Vec<_>>())
        })
        .collect()
}

fn paint(fg: Option<Color>, bg: Option<Color>) -> Style {
    let mut style = Style::new();
    if let Some(fg) = fg {
        style = style.fg(fg);
    }
    if let Some(bg) = bg {
        style = style.bg(bg);
    }
    style
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::live::theme::Depth;

    #[test]
    fn the_mark_is_sixteen_pixels_square_in_eight_rows_of_half_blocks() {
        assert!(PIXELS.iter().all(|row| row.len() == usize::from(WIDTH)));
        let plain = lines(&Tones::default());
        assert_eq!(plain.len(), usize::from(HEIGHT));
        assert!(plain.iter().all(|l| l.width() == usize::from(WIDTH)));
        // Without colour every pixel is ink: only blocks, never a background.
        assert!(
            plain
                .iter()
                .flat_map(|l| &l.spans)
                .all(|s| s.style.bg.is_none())
        );
        let coloured = lines(&Tones::new(Depth::True, false));
        let coral = Some(Color::Rgb(216, 120, 89));
        assert!(
            coloured
                .iter()
                .flat_map(|l| &l.spans)
                .any(|s| s.style.fg == coral)
        );
        // Ink is never a background, so the mark follows the terminal's theme.
        assert!(
            coloured
                .iter()
                .flat_map(|l| &l.spans)
                .all(|s| s.style.bg.is_none()
                    || s.style.bg == coral
                    || s.style.bg == Some(Color::Rgb(161, 161, 170)))
        );
    }
}
