//! What Live writes to the terminal besides the screen: a copy to the
//! clipboard and the window title.

/// The OSC 52 sequence that puts `text` on the system clipboard. Terminals
/// that support it (and tmux with `set-clipboard on`) copy it, also over
/// SSH; others ignore it.
pub(super) fn copy(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

/// Save the terminal's title, to put it back with `RESTORE_TITLE`.
pub(super) const SAVE_TITLE: &str = "\x1b[22;0t";
pub(super) const RESTORE_TITLE: &str = "\x1b[23;0t";

/// The window title: the product and what needs attention, so it shows in a
/// tab or task switcher while the window is behind others. A swarm member
/// waiting on the owner comes first, named, with why.
pub(super) fn title(
    working: usize,
    held: usize,
    problems: usize,
    waiting: Option<(&str, &str)>,
) -> String {
    let mut title = String::from("LangSpan");
    if let Some((member, why)) = waiting {
        title.push_str(&format!(" · ⚑ {member} waiting: {why}"));
    }
    if problems > 0 {
        title.push_str(&format!(" · ⚠ {problems}"));
    }
    if held > 0 {
        title.push_str(&format!(" · ▲ {held} held"));
    }
    title.push_str(&format!(" · {working} working"));
    // A title is one line, without control characters.
    title.chars().filter(|c| !c.is_control()).collect()
}

/// The swarm window's name in a tmux window list: short, with the member
/// waiting on the owner.
pub(super) fn window_name(waiting: Option<&str>) -> String {
    let name = waiting.map_or_else(
        || "LangSpan".into(),
        |member| format!("LangSpan ⚑ {member}"),
    );
    name.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// Standard base64 with padding, for the clipboard sequence.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let symbol = |n: u32| {
        ALPHABET
            .get((n & 63) as usize)
            .map_or('=', |b| char::from(*b))
    };
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        out.push(symbol(n >> 18));
        out.push(symbol(n >> 12));
        out.push(if chunk.len() > 1 { symbol(n >> 6) } else { '=' });
        out.push(if chunk.len() > 2 { symbol(n) } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_vectors() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
        assert_eq!(copy("hi"), "\x1b]52;c;aGk=\x07");
        assert_eq!(title(2, 1, 0, None), "LangSpan · ▲ 1 held · 2 working");
        assert_eq!(
            title(1, 0, 0, Some(("claude-2", "permission prompt"))),
            "LangSpan · ⚑ claude-2 waiting: permission prompt · 1 working"
        );
        assert_eq!(window_name(Some("claude-2")), "LangSpan ⚑ claude-2");
        assert_eq!(window_name(None), "LangSpan");
    }
}
