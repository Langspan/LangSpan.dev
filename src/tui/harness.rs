use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, widgets::Paragraph};

use super::{
    model::App,
    shell::{View, live_lines},
};

pub(crate) const TEST_SIZES: [(u16, u16); 3] = [(80, 24), (120, 36), (160, 48)];

pub(crate) fn render_buffer(app: &App, width: u16, height: u16) -> Buffer {
    let view = View {
        app,
        input: "",
        activity: None,
        help: false,
        armed: false,
        setup: None,
        menu: None,
        agent: None,
    };
    let mut terminal =
        Terminal::new(TestBackend::new(width, height)).expect("create TestBackend terminal");
    terminal
        .draw(|frame| frame.render_widget(Paragraph::new(live_lines(&view, width)), frame.area()))
        .expect("draw the live area");
    terminal.backend().buffer().clone()
}

pub(crate) fn render_text(app: &App, width: u16, height: u16) -> String {
    let buffer = render_buffer(app, width, height);
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
