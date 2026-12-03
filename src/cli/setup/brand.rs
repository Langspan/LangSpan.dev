//! Terminal treatment for the interactive setup guide.
use std::env;
use std::io::{self, IsTerminal, Write};

pub(super) fn colors() -> bool {
    io::stdout().is_terminal()
        && env::var_os("NO_COLOR").is_none()
        && env::var_os("TERM").is_some_and(|term| !term.is_empty() && term != "dumb")
}

pub(super) fn unicode() -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()))
        .is_some_and(|locale| {
            let locale = locale.to_ascii_lowercase();
            locale.contains("utf-8") || locale.contains("utf8")
        })
}

/// The coral and slate escape sequences for a foreground and a background,
/// at the colour depth the terminal says it has.
fn ribbons() -> [(&'static str, &'static str); 2] {
    match env::var("COLORTERM").as_deref() {
        Ok("truecolor" | "24bit") => [
            ("\x1b[38;2;216;120;89m", "\x1b[48;2;216;120;89m"),
            ("\x1b[38;2;161;161;170m", "\x1b[48;2;161;161;170m"),
        ],
        _ if env::var("TERM").is_ok_and(|term| term.contains("256color")) => [
            ("\x1b[38;5;173m", "\x1b[48;5;173m"),
            ("\x1b[38;5;248m", "\x1b[48;5;248m"),
        ],
        _ => [("\x1b[33m", "\x1b[43m"), ("\x1b[37m", "\x1b[47m")],
    }
}

/// The pixel mark's rows as terminal text, coloured when `color` is set.
fn mark_rows(color: bool) -> Vec<String> {
    use crate::cli::mark::{self, Ink};
    let [coral, slate] = ribbons();
    let code = |ink: Option<Ink>, background: bool| match ink {
        Some(Ink::Coral) if background => coral.1,
        Some(Ink::Coral) => coral.0,
        Some(Ink::Slate) if background => slate.1,
        Some(Ink::Slate) => slate.0,
        _ => "",
    };
    mark::cells(color)
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(glyph, fg, bg)| match (code(fg, false), code(bg, true)) {
                    ("", "") => glyph.to_string(),
                    (fg, bg) => format!("{fg}{bg}{glyph}\x1b[39;49m"),
                })
                .collect()
        })
        .collect()
}

/// A glyph and its ASCII stand-in, chosen once by locale. The word next to a
/// glyph always carries the meaning; the glyph only helps the eye.
pub(super) fn glyph(unicode_form: &'static str, ascii_form: &'static str) -> &'static str {
    if unicode() { unicode_form } else { ascii_form }
}

/// Secondary text: hints, paths and counts. Plain on a monochrome terminal.
pub(super) fn dim(text: &str) -> String {
    painted(text, "2")
}

/// The one-line mark for a returning run or a short terminal.
pub(super) fn mark_line(subtitle: &str) {
    let mark = glyph("◆", "*");
    if colors() {
        println!(
            "\n{}\x1b[1mLangSpan\x1b[0m  {}",
            primary(&format!("{mark} ")),
            dim(subtitle)
        );
    } else {
        println!("\n{mark} LangSpan  {subtitle}");
    }
}

pub(super) fn heading(text: &str) {
    if colors() {
        println!("\n\x1b[1m{text}\x1b[0m");
    } else {
        println!("\n{text}");
    }
}

/// The pixel mark with the name and tagline beside it. `animate` draws it
/// a row at a time, for the first run on this computer.
pub(super) fn intro(animate: bool) -> io::Result<()> {
    if !unicode() || env::var("TERM").map_or(true, |term| term.is_empty() || term == "dumb") {
        heading("LangSpan setup");
        return Ok(());
    }
    let color = colors();
    let title = if color {
        "\x1b[1mLangSpan\x1b[0m"
    } else {
        "LangSpan"
    };
    let tagline = dim("The shipping layer for AI coding agents");
    let rows = mark_rows(color);
    let middle = rows.len() / 2 - 1;
    let animate = animate
        && color
        && env::var_os("CI").is_none()
        && env::var_os("LANGSPAN_NO_ANIMATION").is_none();
    let mut out = io::stdout().lock();
    writeln!(out)?;
    for (index, row) in rows.iter().enumerate() {
        if index == middle {
            writeln!(out, "  {row}   {title}")?;
        } else if index == middle + 1 {
            writeln!(out, "  {row}   {tagline}")?;
        } else {
            writeln!(out, "  {row}")?;
        }
        if animate && index + 1 < rows.len() {
            out.flush()?;
            std::thread::sleep(std::time::Duration::from_millis(45));
        }
    }
    writeln!(out)?;
    Ok(())
}

/// Whether the terminal is tall enough to show the mark and still keep the
/// guide's first step on screen.
pub(super) fn room_for_mark() -> bool {
    crossterm::terminal::size().is_ok_and(|(_, rows)| rows >= 30)
}

// Text labels carry the same information on a monochrome terminal.
pub(super) fn primary(label: &str) -> String {
    if colors() {
        format!("{}{label}\x1b[0m", ribbons()[0].0)
    } else {
        label.to_owned()
    }
}

pub(super) fn status(label: &str) -> String {
    let code = match label {
        "Configured" | "Detected" | "Saved" | "Observed" | "Verified" => "32",
        "Needs setup" | "Needs update" | "Waiting" | "Could not read settings" => "33",
        _ => return label.to_owned(),
    };
    painted(label, code)
}

pub(super) fn action(label: &str) -> String {
    let code = match label {
        "Create" => "32",
        "Update" => "33",
        "Remove" => "31",
        _ => return label.to_owned(),
    };
    painted(label, code)
}

fn painted(text: &str, code: &str) -> String {
    if colors() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

/// Show paths and other external text on one terminal line. Escape control and
/// invisible formatting characters, preserving ordinary punctuation and spaces.
pub(super) fn literal(value: impl std::fmt::Display) -> String {
    let mut shown = String::new();
    for ch in value.to_string().chars() {
        match ch {
            '\\' | '\'' | '"' => shown.push(ch),
            _ => shown.extend(ch.escape_debug()),
        }
    }
    shown
}
