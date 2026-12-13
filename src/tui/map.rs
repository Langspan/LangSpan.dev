use ratatui::{Frame, layout::Rect};

use super::model::App;

pub fn height(_app: &App) -> u16 {
    0
}

pub fn render(_frame: &mut Frame, _area: Rect, _app: &App) {}

#[cfg(test)]
mod tests;
