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

/// A glyph and its ASCII stand-in, chosen once by locale. The word next to a
/// glyph always carries the meaning; the glyph only helps the eye.
pub(super) fn glyph(unicode_form: &'static str, ascii_form: &'static str) -> &'static str {
    if unicode() { unicode_form } else { ascii_form }
}

pub(super) fn heading(text: &str) {
    if colors() {
        println!("\n\x1b[1m{text}\x1b[0m");
    } else {
        println!("\n{text}");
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
