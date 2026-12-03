//! Short, inline terminal menus. The plan and result stay in shell scrollback.
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, terminal,
};
use ratatui::{
    Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    style::{Modifier, Style},
    text::Line,
    widgets::Paragraph,
};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
};

pub(super) fn supported() -> bool {
    io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && std::env::var("TERM").is_ok_and(|term| !term.is_empty() && term != "dumb")
        && terminal::size().is_ok_and(|(w, h)| w >= 58 && h >= 14)
}

struct RawMode;

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), cursor::Show);
    }
}

pub(super) fn choice(title: &str, labels: &[&str]) -> io::Result<Option<usize>> {
    Ok(menu(title, labels, None, false, None)?.selected())
}

pub(super) enum Answer {
    Selected(usize),
    Back,
    Exit,
    Files,
    Changed,
}

impl Answer {
    pub(super) fn selected(self) -> Option<usize> {
        if let Self::Selected(index) = self {
            Some(index)
        } else {
            None
        }
    }
}

pub(super) fn menu(
    title: &str,
    labels: &[&str],
    mut checked: Option<&mut [bool]>,
    review: bool,
    changed: Option<&dyn Fn() -> bool>,
) -> io::Result<Answer> {
    #[cfg(unix)]
    let signals = crate::cli::exit_signals::ExitSignals::install()?;
    terminal::enable_raw_mode()?;
    let _raw = RawMode;
    let height = labels.len() as u16 + 3;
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
            let mut lines = vec![Line::styled(
                title,
                Style::new().add_modifier(Modifier::BOLD),
            )];
            for (i, label) in labels.iter().enumerate() {
                let pointer = if i == selected { ">" } else { " " };
                let mark = match checked.as_ref() {
                    Some(flags) if flags[i] => "[x] ",
                    Some(_) => "[ ] ",
                    None => "",
                };
                lines.push(Line::raw(format!("{pointer} {mark}{label}")));
            }
            lines.push(Line::raw(""));
            let keys = if checked.is_some() {
                "Up/Down  Space to select  Enter to review  Esc to exit"
            } else if review {
                "Enter to continue  f files  Esc back  q quit"
            } else {
                "Up/Down to choose  Enter to continue  Esc to exit"
            };
            lines.push(Line::raw(keys));
            frame.render_widget(Paragraph::new(lines), frame.area());
        })?;
        let result = loop {
            #[cfg(unix)]
            if signals.requested() {
                break Answer::Exit;
            }
            if !event::poll(std::time::Duration::from_millis(250))? {
                if changed.is_some_and(|check| check()) {
                    break Answer::Changed;
                }
                continue;
            }
            let Event::Key(key) = event::read()? else {
                continue 'draw;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match key.code {
                KeyCode::Esc => break Answer::Back,
                KeyCode::Char('q') => break Answer::Exit,
                KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Answer::Exit;
                }
                KeyCode::Char('f') if review => break Answer::Files,

                KeyCode::Up | KeyCode::Char('k') => {
                    selected = selected.checked_sub(1).unwrap_or(labels.len() - 1);
                    continue 'draw;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    selected = (selected + 1) % labels.len();
                    continue 'draw;
                }
                KeyCode::Char(' ') if let Some(flags) = checked.as_deref_mut() => {
                    flags[selected] = !flags[selected];
                    continue 'draw;
                }
                KeyCode::Enter
                    if checked
                        .as_ref()
                        .is_none_or(|flags| flags.iter().any(|flag| *flag)) =>
                {
                    break Answer::Selected(selected);
                }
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

pub(super) fn approve(
    options: &BTreeMap<String, String>,
) -> Result<super::PlanResult, crate::Error> {
    loop {
        match menu(
            "Apply these changes?",
            &["Apply changes", "List every file", "Cancel"],
            None,
            true,
            None,
        )? {
            Answer::Selected(0) => return Ok(super::PlanResult::Applied),
            Answer::Files | Answer::Selected(1) => {
                super::user_install(true, &mut options.clone(), super::Mode::Brief)?;
            }
            Answer::Back => return Ok(super::PlanResult::Back),
            _ => return Ok(super::PlanResult::Cancelled),
        }
    }
}
