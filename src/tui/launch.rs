use std::sync::mpsc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;

pub(crate) use super::model::SetupUpdate as Progress;
use super::model::{App, SetupRunner};
use super::onboarding::{Onboarding, Outcome, Phase};

pub(crate) struct Session {
    pub(crate) app: App,
    card: Option<Onboarding>,
    install: Option<SetupRunner>,
    quitting: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(runner) = self.install.take() {
            runner.join();
        }
    }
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
            install: None,
            quitting: false,
        }
    }

    pub(crate) fn begin_install(
        &mut self,
        work: impl FnOnce(mpsc::Sender<Progress>) + Send + 'static,
    ) {
        match SetupRunner::run(move |tx, _| work(tx)) {
            Ok(runner) => self.install = Some(runner),
            Err(error) => self.install_failed(error.to_string()),
        }
    }

    fn poll_install(&mut self) {
        let Some(runner) = self.install.clone() else {
            return;
        };
        let (updates, disconnected) = runner.drain();
        let mut ended = false;
        for update in updates {
            ended = matches!(update, Progress::Finished(..) | Progress::Failed(_));
            if matches!(update, Progress::Finished(..)) {
                self.app.refresh_hosts();
            }
            if let Some(card) = self.card.as_mut() {
                card.apply(update);
            }
            if ended {
                break;
            }
        }
        if ended || disconnected {
            self.install = None;
            runner.join();
            if !ended {
                self.install_failed("Setup stopped before it finished.".to_owned());
            }
        }
    }

    pub(crate) fn with_home(
        mut self,
        home: &crate::install::user_install::detect::UserHome,
        state_dir: &std::path::Path,
    ) -> Self {
        self.app.connected = super::model::detect_hosts(home, state_dir).connected;
        self.app.wiring.setup_target = Some(super::model::SetupTarget::for_home(home, state_dir));
        self
    }

    pub(crate) fn tick(&mut self) {
        self.poll_install();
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
        if (key.code == KeyCode::Char('q') && self.app.new_swarm.is_none())
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return if self.quit() {
                Effect::Quit
            } else {
                Effect::Stay
            };
        }
        if self.install.is_some() && key.code == KeyCode::Esc {
            return Effect::Stay;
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
        if was_approve && connecting && key.code == KeyCode::Enter {
            return Effect::Install;
        }
        Effect::Stay
    }

    pub(crate) fn quit(&mut self) -> bool {
        self.quitting = true;
        self.install.is_none()
    }

    pub(crate) fn quit_ready(&self) -> bool {
        self.quitting && self.install.is_none()
    }

    #[cfg(test)]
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
}
