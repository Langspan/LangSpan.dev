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
use std::{
    cell::Cell,
    collections::BTreeMap,
    io::{self, IsTerminal, Write},
};

use super::brand;

thread_local! {
    static STEP: Cell<Option<(u8, u8)>> = const { Cell::new(None) };
}

/// Label the menus that follow as step `n` of `total`, until the next call.
pub(super) fn step(n: u8, total: u8) {
    STEP.with(|step| step.set(Some((n, total))));
}

/// Menus that follow are not part of the numbered steps.
pub(super) fn no_step() {
    STEP.with(|step| step.set(None));
}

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
                Style::new().fg(Color::Rgb(216, 120, 89))
            } else {
                Style::new()
            };
            let muted = if color {
                Style::new().add_modifier(Modifier::DIM)
            } else {
                Style::new()
            };
            let mut header = vec![Span::styled(
                title,
                Style::new().add_modifier(Modifier::BOLD),
            )];
            if let Some((n, total)) = STEP.with(Cell::get) {
                let dot = brand::glyph("·", "-");
                header.push(Span::styled(format!("  {dot}  {n} of {total}"), muted));
            }
            let mut lines = vec![Line::raw(""), Line::from(header)];
            for (i, label) in labels.iter().enumerate() {
                let current = i == selected;
                let pointer = if current { brand::glyph("›", ">") } else { " " };
                let mark = match checked.as_ref() {
                    Some(flags) if flags[i] => format!("{} ", brand::glyph("◉", "[x]")),
                    Some(_) => format!("{} ", brand::glyph("○", "[ ]")),
                    None => String::new(),
                };
                let style = if current {
                    accent.add_modifier(Modifier::BOLD)
                } else {
                    Style::new()
                };
                // A name, then its state: the state in its color, or dimmed.
                let (name, state) = label.split_once("  ").unwrap_or((label, ""));
                let tone = match state.trim() {
                    "Detected" | "Configured" => Style::new().fg(Color::Green),
                    "Needs setup" | "Needs update" => Style::new().fg(Color::Yellow),
                    _ => muted,
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("{pointer} "), accent),
                    Span::styled(format!("{mark}{name}"), style),
                    Span::styled(
                        format!("  {state}"),
                        if color { tone } else { Style::new() },
                    ),
                ]));
            }
            lines.push(Line::raw(""));
            let arrows = brand::glyph("↑↓", "up/down");
            let dot = brand::glyph("·", "-");
            let keys = if checked.is_some() {
                format!(
                    "{arrows} move {dot} space select {dot} enter review {dot} esc exit {dot} q quit"
                )
            } else if review {
                format!("enter continue {dot} f list files {dot} esc back {dot} q quit")
            } else {
                format!("{arrows} choose {dot} enter continue {dot} esc exit")
            };
            lines.push(Line::styled(keys, muted));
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
        if let (Answer::Selected(_), Some(flags)) = (&result, checked.as_ref()) {
            receipt(title, labels, flags)?;
        }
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

/// A finished choice of agents stays in scrollback as one receipt line.
fn receipt(title: &str, labels: &[&str], flags: &[bool]) -> io::Result<()> {
    let chosen = labels
        .iter()
        .zip(flags.iter())
        .filter(|(_, on)| **on)
        .map(|(label, _)| label.split("  ").next().unwrap_or(label).trim())
        .collect::<Vec<_>>()
        .join(", ");
    let tick = brand::primary(brand::glyph("✓", "[ok]"));
    let mut out = io::stdout();
    write!(out, "{tick} {title}  {chosen}\r\n")?;
    out.flush()
}
