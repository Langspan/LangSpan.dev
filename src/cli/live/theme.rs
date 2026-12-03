//! Live's colours, named by purpose and chosen for what the terminal can show.

use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
    widgets::{Block, BorderType, Padding},
};

/// The styles Live draws with. Every one is paired with a mark or a word
/// where it carries meaning, so nothing depends on colour alone.
#[derive(Clone)]
pub(super) struct Tones {
    pub(super) accent: Style,
    pub(super) muted: Style,
    pub(super) good: Style,
    pub(super) warn: Style,
    pub(super) bad: Style,
    /// Whether any colour is drawn; without it, selection is reversed.
    pub(super) colors: bool,
    /// The selected row's background, where the terminal can show one
    /// that stays quiet on its theme.
    pub(super) select: Option<Color>,
    /// Whether colours can be blended, for the waiting line's shimmer.
    pub(super) blend: bool,
}

/// How many colours the terminal says it can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Depth {
    None,
    Sixteen,
    Indexed,
    True,
}

/// The colour depth and whether the background is light, from `NO_COLOR`,
/// `TERM`, `COLORTERM` and `COLORFGBG`, the variables terminals set.
pub(super) fn detect(var: impl Fn(&str) -> Option<String>) -> (Depth, bool) {
    let term = var("TERM").unwrap_or_default();
    if var("NO_COLOR").is_some_and(|v| !v.is_empty()) || term.is_empty() || term == "dumb" {
        return (Depth::None, false);
    }
    let depth = match var("COLORTERM").as_deref() {
        Some("truecolor" | "24bit") => Depth::True,
        _ if term.contains("256color") => Depth::Indexed,
        _ => Depth::Sixteen,
    };
    // `COLORFGBG` is "fg;bg"; a background of 7 or 15 is a light theme.
    let light = var("COLORFGBG")
        .and_then(|v| v.rsplit(';').next().map(str::to_owned))
        .is_some_and(|bg| bg == "7" || bg == "15");
    (depth, light)
}

impl Tones {
    pub(super) fn new(depth: Depth, light: bool) -> Self {
        let fg = |color: Color| Style::new().fg(color);
        let (accent, muted) = match (depth, light) {
            (Depth::None, _) => (Style::new(), Style::new()),
            (Depth::True, false) => (fg(Color::Rgb(216, 120, 89)), fg(Color::Rgb(161, 161, 170))),
            (Depth::True, true) => (fg(Color::Rgb(184, 84, 52)), fg(Color::Rgb(100, 100, 110))),
            (Depth::Indexed, false) => (fg(Color::Indexed(173)), fg(Color::Indexed(247))),
            (Depth::Indexed, true) => (fg(Color::Indexed(130)), fg(Color::Indexed(242))),
            // Sixteen colours follow the terminal's own theme, light or dark.
            (Depth::Sixteen, _) => (fg(Color::Magenta), Style::new().add_modifier(Modifier::DIM)),
        };
        let paint = |color| {
            if depth == Depth::None {
                Style::new()
            } else {
                fg(color)
            }
        };
        let select = match (depth, light) {
            (Depth::True, false) => Some(Color::Rgb(42, 41, 38)),
            (Depth::True, true) => Some(Color::Rgb(228, 226, 219)),
            (Depth::Indexed, false) => Some(Color::Indexed(236)),
            (Depth::Indexed, true) => Some(Color::Indexed(254)),
            _ => None,
        };
        Self {
            select,
            blend: depth == Depth::True,
            accent,
            muted,
            good: paint(Color::Green),
            warn: paint(Color::Yellow),
            bad: paint(Color::Red),
            colors: depth != Depth::None,
        }
    }

    /// The selected row: bold in colour, reversed without it.
    pub(super) fn selected(&self) -> Style {
        if let Some(select) = self.select {
            Style::new().bg(select).bold()
        } else if self.colors {
            Style::new().bold()
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }
}

impl Default for Tones {
    fn default() -> Self {
        Self::new(Depth::None, false)
    }
}

/// A rounded panel with a quiet border, so content carries the weight.
pub(super) fn panel<'a>(title: &str, t: &Tones) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.muted)
        .padding(Padding::horizontal(1))
        .title(Span::styled(title.to_owned(), Style::new().bold()))
}

/// A panel drawn over the screen: its border in the accent, so it reads as on top.
pub(super) fn overlay<'a>(title: &str, t: &Tones) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.accent)
        .padding(Padding::horizontal(1))
        .title(Span::styled(title.to_owned(), t.accent.bold()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_follows_what_the_terminal_says() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert_eq!(detect(env(&[])), (Depth::None, false));
        assert_eq!(detect(env(&[("TERM", "dumb")])), (Depth::None, false));
        assert_eq!(
            detect(env(&[("TERM", "xterm-256color"), ("NO_COLOR", "1")])),
            (Depth::None, false)
        );
        assert_eq!(
            detect(env(&[("TERM", "xterm-256color"), ("NO_COLOR", "")])),
            (Depth::Indexed, false)
        );
        assert_eq!(
            detect(env(&[
                ("TERM", "xterm"),
                ("COLORTERM", "truecolor"),
                ("COLORFGBG", "0;15")
            ])),
            (Depth::True, true)
        );
        assert_eq!(detect(env(&[("TERM", "xterm")])), (Depth::Sixteen, false));
        assert!(!Tones::default().colors);
        assert!(Tones::new(Depth::Sixteen, false).colors);
    }
}
