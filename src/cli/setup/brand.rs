//! Terminal treatment for the interactive setup guide.
use crate::cli::ember::{self, Ink, Light, Mood, Pose};
use std::env;
use std::io::{self, IsTerminal, Write};
use std::time::Duration;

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

/// The escape sequence for one of Ember's inks, as a foreground or a
/// background; empty for text ink.
fn ember_code(ink: Option<Ink>, light: Light, background: bool) -> String {
    let (rgb, indexed, sixteen) = match ink {
        Some(Ink::Body) => (ember::BODY_RGB, ember::BODY_INDEXED, 1),
        Some(Ink::Tip) => (
            ember::light_rgb(light, false),
            ember::light_indexed(light),
            match light {
                Light::Dim => 8,
                Light::Amber => 3,
                Light::Teal => 6,
            },
        ),
        Some(Ink::Text) | None => return String::new(),
    };
    let layer = if background { 48 } else { 38 };
    match depth() {
        Depth::True => {
            let [r, g, b] = rgb;
            format!("\x1b[{layer};2;{r};{g};{b}m")
        }
        Depth::Indexed => format!("\x1b[{layer};5;{indexed}m"),
        // 30–37 and 40–47; bright black is 90 and 100.
        Depth::Sixteen if sixteen < 8 => format!("\x1b[{}m", layer - 8 + sixteen),
        Depth::Sixteen => format!("\x1b[{}m", layer + 52),
    }
}

/// Ember's rows as terminal text in `pose`, coloured when `color` is set.
fn ember_rows(pose: Pose, color: bool) -> Vec<String> {
    let light = pose.mood.light();
    ember::cells(pose, color)
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(glyph, fg, bg)| {
                    let (fg, bg) = (ember_code(fg, light, false), ember_code(bg, light, true));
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
    let subtitle = format!("{}  {subtitle}", Mood::Resting.word());
    if colors() {
        println!(
            "\n{}\x1b[1mLangSpan\x1b[0m  {}",
            primary(&format!("{mark} ")),
            dim(&subtitle)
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

/// Redraws Ember's rows just printed, in `pose`: `below` lines under them
/// separate them from the cursor. The words beside stay as printed.
fn redraw(out: &mut impl Write, rows: &[String], below: usize) -> io::Result<()> {
    write!(out, "\x1b[{}A", rows.len() + below)?;
    for row in rows {
        write!(out, "\r  {row}\x1b[1B")?;
    }
    write!(out, "\x1b[{below}B\r")?;
    out.flush()
}

/// Ember with the name, tagline and its state beside it. `blink` lets it
/// blink once, where colour and motion are on and there is room to redraw.
pub(super) fn intro(blink: bool) -> io::Result<()> {
    if !unicode() || env::var("TERM").map_or(true, |term| term.is_empty() || term == "dumb") {
        heading(&format!("LangSpan setup  {}", Mood::Resting.word()));
        return Ok(());
    }
    let color = colors();
    let title = if color {
        "\x1b[1mLangSpan\x1b[0m"
    } else {
        "LangSpan"
    };
    // Setup runs before any swarm, so Ember rests; the word says so
    // without colour.
    let still = ember::pose(Mood::Resting, 0, false);
    let beside = [title.to_owned(), dim(TAGLINE), dim(still.mood.word())];
    let rows = ember_rows(still, color);
    let mut out = io::stdout().lock();
    writeln!(out)?;
    // Too narrow for the tagline beside Ember, the words go under it.
    let size = crossterm::terminal::size().ok();
    if size.is_some_and(|(columns, _)| !beside_fits(columns)) {
        for row in &rows {
            writeln!(out, "  {row}")?;
        }
        // One column in, so the tagline fits 40 columns.
        for word in &beside {
            writeln!(out, " {word}")?;
        }
        writeln!(out)?;
        return Ok(());
    }
    for (index, row) in rows.iter().enumerate() {
        match index.checked_sub(1).and_then(|i| beside.get(i)) {
            Some(word) => writeln!(out, "  {row}   {word}")?,
            None => writeln!(out, "  {row}")?,
        }
    }
    writeln!(out)?;
    if blink && color && motion() && size.is_some_and(redraw_fits) {
        blink_once(&mut out, still, 1)?;
    }
    Ok(())
}

/// One blink: a beat open, the eyes closed for a moment, then open again.
fn blink_once(out: &mut impl Write, open: Pose, below: usize) -> io::Result<()> {
    let closed = Pose {
        blink: true,
        ..open
    };
    for (hold_ms, next_pose) in [(300, closed), (140, open)] {
        super::pace::hold_frame(Duration::from_millis(hold_ms));
        redraw(out, &ember_rows(next_pose, true), below)?;
    }
    Ok(())
}

const TAGLINE: &str = "The shipping layer for AI coding agents";

fn beside_fits(columns: u16) -> bool {
    usize::from(columns) >= 2 + usize::from(ember::WIDTH) + 3 + TAGLINE.len()
}

fn redraw_fits((columns, rows): (u16, u16)) -> bool {
    // Cursor movement counts physical rows. A wrapped tagline shifts the redraw.
    beside_fits(columns) && rows >= 30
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraw_requires_room_for_the_tagline() {
        assert!(!redraw_fits((40, 30)));
        assert!(redraw_fits((80, 30)));
    }

    #[test]
    fn a_blink_redraws_only_ember_and_ends_with_its_eyes_open() {
        let open = ember::pose(Mood::Resting, 0, false);
        let mut out = Vec::new();
        blink_once(&mut out, open, 1).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.matches("\x1b[7A").count(), 2);
        let last = out.rsplit("\x1b[7A").next().unwrap();
        assert_eq!(
            last,
            format!(
                "{}\x1b[1B\r",
                ember_rows(open, true)
                    .iter()
                    .map(|r| format!("\r  {r}\x1b[1B"))
                    .collect::<String>()
            )
        );
    }
}
