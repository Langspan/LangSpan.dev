use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;

use super::model::App;
use super::onboarding::{Onboarding, Outcome, Phase};

pub(crate) struct Session {
    pub(crate) app: App,
    card: Option<Onboarding>,
}

pub(crate) enum Effect {
    Quit,
    Stay,
    Install,
}

impl Session {
    pub(crate) fn open(
        live: Option<(langspan_core::StateSummary, Vec<super::model::Worker>)>,
        detected: [bool; 5],
        ready: bool,
    ) -> Self {
        Self {
            app: App::workspace_live(live),
            card: (!ready).then(|| Onboarding::new(detected)),
        }
    }

    pub(crate) fn tick(&mut self) {
        self.app.on_tick();
        if self.app.motion.animate
            && let Some(setup) = self.card.as_mut()
        {
            setup.on_tick();
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame) {
        let palette = self.app.palette;
        let area = frame.area();
        let (width, height) = super::shell::MIN_SIZE;
        match self.card.as_ref() {
            Some(card) if area.width >= width && area.height >= height => {
                super::onboarding::render(frame, card, palette)
            }
            _ => super::shell::render(frame, &self.app),
        }
    }

    pub(crate) fn chosen_tools(&self) -> Vec<usize> {
        self.card
            .as_ref()
            .map(|card| {
                card.tools
                    .iter()
                    .filter(|(_, on)| *on)
                    .map(|(tool, _)| *tool)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> Effect {
        if key.code == KeyCode::Char('q')
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return Effect::Quit;
        }
        let Some(card) = self.card.as_mut() else {
            return if self.app.handle_key(key.code) {
                Effect::Quit
            } else {
                Effect::Stay
            };
        };
        let was_approve = card.phase == Phase::Approve;
        let outcome = card.key(key.code);
        let connecting = card.phase == Phase::Connecting;
        if matches!(outcome, Outcome::Skip | Outcome::Open) {
            self.card = None;
            return Effect::Stay;
        }
        if matches!(outcome, Outcome::Retry)
            || (was_approve && connecting && key.code == KeyCode::Enter)
        {
            return Effect::Install;
        }
        Effect::Stay
    }

    pub(crate) fn installed(&mut self, steps: &[(usize, u8)], note: Option<String>) {
        if let Some(card) = self.card.as_mut() {
            card.finish(steps, note);
        }
    }

    pub(crate) fn install_failed(&mut self, message: String) {
        if let Some(card) = self.card.as_mut() {
            card.fail(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::empty())
    }

    #[test]
    fn navigation_does_not_advance_the_tick() {
        let mut session = super::Session::open(None, [false; 5], true);
        session.app.motion = crate::tui::Motion::live();
        let before = session.app.motion.tick;
        assert!(matches!(
            session.key(press(KeyCode::Down)),
            super::Effect::Stay
        ));
        assert!(matches!(
            session.key(press(KeyCode::Char('2'))),
            super::Effect::Stay
        ));
        assert_eq!(session.app.motion.tick, before);
        session.tick();
        assert_eq!(session.app.motion.tick, before.saturating_add(1));
    }

    #[test]
    fn r_retries_when_a_tool_still_needs_a_step() {
        let mut session = super::Session::open(None, [true, true, false, false, false], false);
        assert!(matches!(
            session.key(press(KeyCode::Enter)),
            super::Effect::Install
        ));
        session.installed(
            &[(0, 2), (1, 1)],
            Some(
                "codex: hook trust in config.toml: PreToolUse (pre_tool_use:0:0) not recorded."
                    .into(),
            ),
        );
        assert!(session.card.is_some());
        assert!(matches!(
            session.key(press(KeyCode::Char('r'))),
            super::Effect::Install
        ));
        assert!(session.card.is_some());
    }
}
