//! The LangSpan mark in Live, drawn from the shared pixel mark.

use super::theme::Tones;
use crate::cli::mark::{self, Ink};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

pub(super) use mark::{HEIGHT, WIDTH};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::live::theme::Depth;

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
}
