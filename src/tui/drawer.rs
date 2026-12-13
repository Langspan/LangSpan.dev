use ratatui::{Frame, layout::Rect};

use super::model::App;

pub fn content(body: Rect, _app: &App, _wide: bool) -> Rect {
    body
}

pub fn render(_frame: &mut Frame, _body: Rect, _app: &App, _wide: bool) {}

#[cfg(test)]
mod tests;
