//! Short, inline terminal menus. The plan and result stay in shell scrollback.
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, terminal,
};
use ratatui::{
    Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::io;

use super::brand;

struct RawMode;

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), cursor::Show);
    }
}

pub(super) fn choice(title: &str, labels: &[&str]) -> io::Result<Option<usize>> {
    #[cfg(unix)]
    let signals = crate::cli::exit_signals::ExitSignals::install()?;
    terminal::enable_raw_mode()?;
    let _raw = RawMode;
    #[cfg(unix)]
    crate::cli::allow_partial_terminal_input()?;
    let height = labels.len() as u16 + 4;
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Inline(height),
        },
    )?;
    let mut selected = 0;
    'draw: loop {
        let mut origin = 0;
        terminal.draw(|frame| {
            origin = frame.area().y;
            let color = brand::colors();
            let accent = if color {
                Style::new().fg(Color::Cyan)
            } else {
                Style::new()
            };
            let muted = if color {
                Style::new().add_modifier(Modifier::DIM)
            } else {
                Style::new()
            };
            let header = vec![Span::styled(
                title,
                Style::new().add_modifier(Modifier::BOLD),
            )];
            let mut lines = vec![Line::raw(""), Line::from(header)];
            for (i, label) in labels.iter().enumerate() {
                let current = i == selected;
                let pointer = if current {
                    brand::glyph("›", ">")
                } else {
                    " "
                };
                let style = if current {
                    accent.add_modifier(Modifier::BOLD)
                } else {
                    Style::new()
                };
                let (name, state) = label.split_once("  ").unwrap_or((label, ""));
                let tone = match state.trim() {
                    "Detected" | "Configured" => Style::new().fg(Color::Green),
                    "Needs setup" | "Needs update" => Style::new().fg(Color::Yellow),
                    _ => muted,
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("{pointer} "), accent),
                    Span::styled(name, style),
                    Span::styled(
                        format!("  {state}"),
                        if color { tone } else { Style::new() },
                    ),
                ]));
            }
            lines.push(Line::raw(""));
            let arrows = brand::glyph("↑↓", "up/down");
            let dot = brand::glyph("·", "-");
            let keys = format!("{arrows} choose {dot} enter continue {dot} esc exit");
            lines.push(Line::styled(keys, muted));
            frame.render_widget(Paragraph::new(lines), frame.area());
        })?;
        let result = loop {
            #[cfg(unix)]
            if signals.requested() {
                break None;
            }
            if !event::poll(std::time::Duration::from_millis(250))? {
                continue;
            }
            let Event::Key(key) = event::read()? else {
                continue 'draw;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match key.code {
                KeyCode::Esc => break None,
                KeyCode::Char('q') => break None,
                KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    break None;
                }

                KeyCode::Up | KeyCode::Char('k') => {
                    selected = selected.checked_sub(1).unwrap_or(labels.len() - 1);
                    continue 'draw;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    selected = (selected + 1) % labels.len();
                    continue 'draw;
                }
                KeyCode::Enter => break Some(selected),
                _ => continue,
            }
        };
        execute!(
            io::stdout(),
            cursor::MoveTo(0, origin),
            terminal::Clear(terminal::ClearType::FromCursorDown)
        )?;
        return Ok(result);
    }
}
