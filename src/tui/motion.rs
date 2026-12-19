use ratatui::style::{Color, Style};

const CORAL: Color = Color::Rgb(216, 120, 89);

fn env_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    pub color: bool,
    pub(super) light_background: bool,
    accent: Color,
}

impl Palette {
    pub fn color() -> Self {
        Self {
            color: true,
            light_background: false,
            accent: CORAL,
        }
    }

    pub fn no_color() -> Self {
        Self {
            color: false,
            light_background: false,
            accent: Color::Reset,
        }
    }

    pub fn from_env_value(no_color: Option<&str>) -> Self {
        let term = std::env::var("TERM").ok();
        let colorterm = std::env::var("COLORTERM").ok();
        Self::from_terminal(no_color, term.as_deref(), colorterm.as_deref())
    }

    fn from_terminal(no_color: Option<&str>, term: Option<&str>, colorterm: Option<&str>) -> Self {
        let term = term.unwrap_or("");
        if env_enabled(no_color) || term == "dumb" {
            return Self::no_color();
        }
        let accent = match colorterm {
            Some("truecolor" | "24bit") => CORAL,
            _ if term.contains("256color") => Color::Indexed(173),
            _ => Color::Yellow,
        };
        Self {
            color: true,
            light_background: std::env::var("COLORFGBG")
                .is_ok_and(|value| matches!(value.rsplit(';').next(), Some("7" | "15"))),
            accent,
        }
    }

    pub fn from_env() -> Self {
        let no_color = std::env::var("NO_COLOR").ok();
        Self::from_env_value(no_color.as_deref())
    }

    pub fn accent(self) -> Style {
        if self.color {
            Style::default().fg(self.accent)
        } else {
            Style::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_follows_the_terminal_color_depth() {
        let indexed = Palette::from_terminal(None, Some("xterm-256color"), None);
        assert_eq!(indexed.accent().fg, Some(Color::Indexed(173)));
        let truecolor = Palette::from_terminal(None, Some("xterm-256color"), Some("truecolor"));
        assert_eq!(truecolor.accent().fg, Some(Color::Rgb(216, 120, 89)));
        let bit = Palette::from_terminal(None, Some("xterm"), Some("24bit"));
        assert_eq!(bit.accent().fg, Some(Color::Rgb(216, 120, 89)));
        let ansi = Palette::from_terminal(None, Some("xterm"), None);
        assert_eq!(ansi.accent().fg, Some(Color::Yellow));
        let quiet = Palette::from_terminal(Some("1"), Some("xterm-256color"), Some("truecolor"));
        assert_eq!(quiet.accent().fg, None);
        let dumb = Palette::from_terminal(None, Some("dumb"), Some("truecolor"));
        assert_eq!(dumb.accent().fg, None);
        let missing = Palette::from_terminal(None, None, Some("truecolor"));
        assert_eq!(missing.accent().fg, Some(Color::Rgb(216, 120, 89)));
        let missing_plain = Palette::from_terminal(None, None, None);
        assert_eq!(missing_plain.accent().fg, Some(Color::Yellow));
        let empty_term = Palette::from_terminal(None, Some(""), Some("24bit"));
        assert_eq!(empty_term.accent().fg, Some(Color::Rgb(216, 120, 89)));
        let empty_term_plain = Palette::from_terminal(None, Some(""), None);
        assert_eq!(empty_term_plain.accent().fg, Some(Color::Yellow));
        let empty_no_color = Palette::from_terminal(Some(""), Some("xterm-256color"), None);
        assert_eq!(empty_no_color.accent().fg, Some(Color::Indexed(173)));
        let term = std::env::var("TERM").ok();
        let colorterm = std::env::var("COLORTERM").ok();
        assert_eq!(
            Palette::from_env_value(None),
            Palette::from_terminal(None, term.as_deref(), colorterm.as_deref())
        );
    }

    #[test]
    fn palette_ink_does_not_take_a_dropped_color() {
        let source = include_str!("motion.rs");
        let dropped = ["_color", ": Option<Color>"].concat();
        assert!(
            !source.contains(&dropped),
            "Palette::ink still takes a color and drops it"
        );
    }
}
