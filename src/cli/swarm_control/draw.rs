use super::{Mode, Tone, View};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use std::time::Instant;

fn sweep(text: &str, now_ms: u64) -> Vec<Span<'static>> {
    let count = text.chars().count().max(1) as f64;
    let phase = (now_ms % 2000) as f64 / 2000.0;
    let centre = phase * (count + 12.0) - 6.0;
    text.chars()
        .enumerate()
        .map(|(i, c)| {
            let distance = (i as f64 - centre).abs();
            let glow = (1.0 - distance / 6.0).clamp(0.0, 1.0);
            let shade = (130.0 + 90.0 * glow).round() as u8;
            let colour = Color::Rgb(shade, shade, shade);
            Span::styled(c.to_string(), Style::new().fg(colour))
        })
        .collect()
}

impl View {
    pub(super) fn draw(&mut self, frame: &mut Frame<'_>) {
        self.hits.clear();
        let t = self.tones.clone();
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        self.page = usize::from(body.height.saturating_sub(2).max(1));
        let status = self.status(Instant::now()).to_lowercase();
        let mut heading = if self.animate && t.blend && status == "up to date" {
            Line::from(sweep("Swarm control", crate::store::wall_now_ms()))
        } else {
            Line::styled("Swarm control", t.accent)
        };
        if let Some(data) = &self.data {
            heading.push_span(format!(" · {} working", data.working()));
        }
        frame.render_widget(heading, header);
        frame.render_widget(Line::styled(status, t.muted).right_aligned(), header);
        let help = "↑↓ select · Enter focus · w go to who's waiting · M message · E end · X stop · n Start a swarm · ? help · q quit";
        match &self.mode {
            Mode::Details(text, _) => frame.render_widget(
                Paragraph::new(text.as_str())
                    .wrap(Wrap { trim: false })
                    .scroll((self.scroll, 0)),
                body,
            ),
            Mode::Help => frame.render_widget(
                Paragraph::new(format!("Swarm keys\n{help}\np pause updates · y copy session · Y copy details · m toggle mouse")).wrap(Wrap { trim: false }).scroll((self.scroll, 0)),
                body,
            ),
            Mode::Start(choice, selected) => self.draw_start(frame, body, choice, *selected),
            _ => self.draw_swarm(frame, body, &t),
        }
        if let Mode::Start(_, selected) = &self.mode {
            let cursor = if *selected == 0 { "›" } else { " " };
            let mut line = Line::from(format!("{cursor} Goal: {}", self.start_goal));
            if *selected == 0 && self.start_goal.is_empty() {
                line.push_span(Span::styled("type a goal · ↓ members · Esc back", t.muted));
            }
            frame.render_widget(line, footer);
        } else if let Some(n) = self.notices.last() {
            let style = match n.tone {
                Tone::Good => t.good,
                Tone::Bad => t.bad,
                Tone::Warn => t.warn,
                Tone::Info => t.accent,
            };
            frame.render_widget(Line::styled(&*n.text, style), footer);
        } else {
            frame.render_widget(help, footer);
        }
        self.draw_swarm_prompt(frame, footer, &t);
    }
}
