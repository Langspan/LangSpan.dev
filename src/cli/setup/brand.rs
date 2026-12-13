//! Terminal treatment for the interactive setup guide.
use std::env;
use std::io::{self, IsTerminal};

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

/// The coral foreground escape sequence, at the colour depth the terminal
/// says it has.
fn coral() -> &'static str {
    match depth() {
        Depth::True => "\x1b[38;2;216;120;89m",
        Depth::Indexed => "\x1b[38;5;173m",
        Depth::Sixteen => "\x1b[33m",
    }
}

enum Depth {
    True,
    Indexed,
    Sixteen,
}

fn depth() -> Depth {
    match env::var("COLORTERM").as_deref() {
        Ok("truecolor" | "24bit") => Depth::True,
        _ if env::var("TERM").is_ok_and(|term| term.contains("256color")) => Depth::Indexed,
        _ => Depth::Sixteen,
    }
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

/// Whether the terminal is tall enough to show the mark and still keep the
/// guide's first step on screen.
pub(super) fn room_for_mark() -> bool {
    crossterm::terminal::size().is_ok_and(|(_, rows)| rows >= 30)
}

pub(super) fn primary(label: &str) -> String {
    if colors() {
        format!("{}{label}\x1b[0m", coral())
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
