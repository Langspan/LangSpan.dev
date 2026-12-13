use ratatui::{
    style::{Color, Style},
    text::Span,
};

use super::model::State;

fn env_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

fn animation_disabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Motion {
    pub tick: u64,
    pub animate: bool,
    pub recent_change: Option<(usize, u64)>,
}

impl Motion {
    pub fn frozen() -> Self {
        Self {
            tick: 0,
            animate: false,
            recent_change: None,
        }
    }

    pub fn live() -> Self {
        Self {
            tick: 0,
            animate: true,
            recent_change: None,
        }
    }

    pub fn from_env_values(no_animation: Option<&str>, no_color: Option<&str>) -> Self {
        Self {
            tick: 0,
            animate: !env_enabled(no_color) && !animation_disabled(no_animation),
            recent_change: None,
        }
    }

    pub fn from_env() -> Self {
        let no_animation = std::env::var("LANGSPAN_NO_ANIMATION").ok();
        let no_color = std::env::var("NO_COLOR").ok();
        Self::from_env_values(no_animation.as_deref(), no_color.as_deref())
    }

    pub fn on_tick(&mut self) {
        if self.animate {
            self.tick = self.tick.saturating_add(1);
        }
    }

    pub fn pulse_active(&self) -> bool {
        self.animate && self.tick % 10 < 5 && self.tick.is_multiple_of(2)
    }

    pub fn mark_changed(&mut self, worker_id: usize) {
        self.recent_change = Some((worker_id, self.tick));
    }

    pub fn is_recent(&self, worker_id: usize) -> bool {
        self.animate
            && self
                .recent_change
                .is_some_and(|(id, since)| id == worker_id && self.tick.saturating_sub(since) < 6)
    }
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
        color
            .filter(|_| self.color)
            .map_or_else(Style::default, |c| Style::default().fg(c))
    }

    pub fn accent(self) -> Style {
        self.ink(Some(Color::Cyan))
    }

    pub fn focus(self, active: bool) -> Style {
        if active {
            self.accent()
        } else {
            Style::default().dim()
        }
    }

    pub fn ok(self) -> Style {
        self.ink(Some(Color::Green)).bold()
    }

    pub fn attention(self) -> Style {
        self.ink(Some(Color::Magenta)).bold()
    }

    pub fn state_glyph(self, motion: &Motion, worker_id: usize, state: State) -> Span<'static> {
        let (glyph, _, color) = state.mark();
        let style = if motion.is_recent(worker_id) && self.color {
            self.accent().bold()
        } else if state == State::Moving && motion.pulse_active() && self.color {
            self.ink(color).bold()
        } else {
            self.ink(color)
        };
        Span::styled(glyph.to_string(), style)
    }
}
