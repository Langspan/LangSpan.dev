use ratatui::style::{Color, Style};

fn env_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    pub color: bool,
}

impl Palette {
    pub fn color() -> Self {
        Self { color: true }
    }

    pub fn no_color() -> Self {
        Self { color: false }
    }

    pub fn from_env_value(no_color: Option<&str>) -> Self {
        Self {
            color: !env_enabled(no_color),
        }
    }

    pub fn from_env() -> Self {
        let no_color = std::env::var("NO_COLOR").ok();
        Self::from_env_value(no_color.as_deref())
    }

    pub fn ink(self, color: Option<Color>) -> Style {
        if color.is_some() {
            self.accent()
        } else {
            Style::default()
        }
    }

    pub fn accent(self) -> Style {
        if self.color {
            Style::default().fg(Color::Rgb(216, 120, 89))
        } else {
            Style::default()
        }
    }

    pub fn ok(self) -> Style {
        self.ink(Some(Color::Green)).bold()
    }

    pub fn attention(self) -> Style {
        self.ink(Some(Color::Magenta)).bold()
    }
}
