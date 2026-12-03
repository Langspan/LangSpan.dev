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

/// The mark's rows in true colour, its coral and slate ribbons lit by
/// `light(column, row)`, from 0 (as drawn) to 1 (brightest). Text ink keeps
/// the terminal's own colour.
fn lit_rows(light: impl Fn(usize, usize) -> f64) -> Vec<String> {
    use crate::cli::mark::{self, Ink};
    let rgb = |ink: Option<Ink>, glow: f64| -> Option<[u8; 3]> {
        let (base, peak): ([u8; 3], [u8; 3]) = match ink? {
            Ink::Coral => ([216, 120, 89], [255, 214, 194]),
            Ink::Slate => ([161, 161, 170], [240, 240, 245]),
            Ink::Text => return None,
        };
        let mix =
            |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * glow).round() as u8;
        let [r, g, b] = base;
        let [lit_r, lit_g, lit_b] = peak;
        Some([mix(r, lit_r), mix(g, lit_g), mix(b, lit_b)])
    };
    mark::cells(true)
        .into_iter()
        .enumerate()
        .map(|(y, row)| {
            row.into_iter()
                .enumerate()
                .map(|(x, (glyph, fg, bg))| {
                    let glow = light(x, y).clamp(0.0, 1.0);
                    let fg = rgb(fg, glow)
                        .map(|[r, g, b]| format!("\x1b[38;2;{r};{g};{b}m"))
                        .unwrap_or_default();
                    let bg = rgb(bg, glow)
                        .map(|[r, g, b]| format!("\x1b[48;2;{r};{g};{b}m"))
                        .unwrap_or_default();
                    if fg.is_empty() && bg.is_empty() {
                        glyph.to_string()
                    } else {
                        format!("{fg}{bg}{glyph}\x1b[39;49m")
                    }
                })
                .collect()
        })
        .collect()
}

/// One glint travelling along the mark's ribbons, drawn over the rows just
/// printed: `below` lines under the mark separate it from the cursor.
fn shimmer(out: &mut impl Write, rows: usize, below: usize) -> io::Result<()> {
    let frames = 26;
    for frame in 0..=frames {
        // A band across the ribbons, from the top left to the bottom right;
        // the last frame is the mark as drawn.
        let at = -6.0 + f64::from(frame) * 2.0;
        let light = |x: usize, y: usize| {
            if frame == frames {
                return 0.0;
            }
            let along = x as f64 + 2.0 * y as f64;
            1.0 - (along - at).abs() / 4.0
        };
        write!(out, "\x1b[{}A", rows + below)?;
        for row in lit_rows(light) {
            write!(out, "\r  {row}\x1b[1B")?;
        }
        write!(out, "\x1b[{below}B\r")?;
        out.flush()?;
        std::thread::sleep(std::time::Duration::from_millis(34));
    }
    Ok(())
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
    let tagline = dim(TAGLINE);
    let rows = mark_rows(color);
    let middle = rows.len() / 2 - 1;
    let animate = animate && color && motion();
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
    // A glint along the ribbons on every run, where colours blend and
    // motion is on; under a second, then the guide goes on.
    let truecolor = matches!(env::var("COLORTERM").as_deref(), Ok("truecolor" | "24bit"));
    if color && truecolor && motion() && crossterm::terminal::size().is_ok_and(glint_fits) {
        shimmer(&mut out, rows.len(), 1)?;
    }
    Ok(())
}

const TAGLINE: &str = "The shipping layer for AI coding agents";

fn glint_fits((columns, rows): (u16, u16)) -> bool {
    // Cursor movement counts physical rows. A wrapped tagline shifts the redraw.
    let longest_line = 2 + usize::from(crate::cli::mark::WIDTH) + 3 + TAGLINE.len();
    usize::from(columns) >= longest_line && rows >= 30
}

/// Whether motion is on: off in CI and with `LANGSPAN_NO_ANIMATION`.
fn motion() -> bool {
    env::var_os("CI").is_none() && env::var_os("LANGSPAN_NO_ANIMATION").is_none()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraw_requires_room_for_the_tagline() {
        assert!(!glint_fits((40, 30)));
        assert!(glint_fits((80, 30)));
    }

    #[test]
    fn the_glint_brightens_the_ribbons_and_leaves_text_ink_alone() {
        let still = lit_rows(|_, _| 0.0).concat();
        let lit = lit_rows(|_, _| 1.0).concat();
        assert!(still.contains("38;2;216;120;89") && !still.contains("255;214;194"));
        assert!(lit.contains("255;214;194") && !lit.contains("216;120;89"));
        // Text ink draws as plain blocks, so the same count either way.
        let plain = |s: &str| s.matches('█').count();
        assert_eq!(plain(&still), plain(&lit));
        let mut out = Vec::new();
        shimmer(&mut out, 10, 1).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.matches("\x1b[11A").count(), 27);
        assert!(out.ends_with("\x1b[1B\r"));
    }
}
