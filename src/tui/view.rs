use ratatui::Frame;

use super::{model::App, shell};

/// The screen `langspan` draws. Callers and the shell share one render.
pub fn render(frame: &mut Frame, app: &App) {
    shell::render(frame, app);
}
