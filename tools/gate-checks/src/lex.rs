use crate::{re, re_at};

pub const GIT_MARK: u8 = 0x02;
pub const HOST_MARK: u8 = 0x03;
pub const PATCH_MARK: u8 = 0x04;
pub const COMMENT_MARK: u8 = 0x01;

#[derive(Clone, Copy, Default)]
pub struct Keep {
    pub mark: bool,
    pub git: bool,
    pub hosts: bool,
    pub patch: bool,
}

pub const PLAIN: Keep = Keep {
    mark: false,
    git: false,
    hosts: false,
    patch: false,
};
pub const MARK: Keep = Keep {
    mark: true,
    git: false,
    hosts: false,
    patch: false,
};

pub fn block_comment_end(src: &[u8], i: usize) -> usize {
    let (mut depth, mut j, n) = (1, i + 2, src.len());
    while j < n && depth > 0 {
        if src[j..].starts_with(b"/*") {
            depth += 1;
            j += 2;
        } else if src[j..].starts_with(b"*/") {
            depth -= 1;
            j += 2;
        } else {
            j += 1;
        }
    }
    j
}

fn git_literal(tok: &str) -> bool {
    if tok == "\"git\"" {
        return true;
    }
    let Some(rest) = tok.strip_prefix('r') else {
        return false;
    };
    let hashes = rest.len() - rest.trim_start_matches('#').len();
    let body = &rest[hashes..];
    body.len() == 5 + hashes && body.starts_with("\"git\"") && body[5..].bytes().all(|b| b == b'#')
}

fn host_literal(tok: &str) -> bool {
    let rest = tok.strip_prefix('b').unwrap_or(tok);
    let (hashes, body) = match rest.strip_prefix('r') {
        Some(raw) => {
            let n = raw.len() - raw.trim_start_matches('#').len();
            (n, &raw[n..])
        }
        None => (0, rest),
    };
    let Some(body) = body.strip_suffix(&"#".repeat(hashes)) else {
        return false;
    };
    let Some(name) = body.strip_prefix('"').and_then(|b| b.strip_suffix('"')) else {
        return false;
    };
    let name = name.strip_suffix('.').unwrap_or(name);
    matches!(
        name,
        "claude-code" | "codex" | "cursor" | "gemini" | "gemini-cli" | "antigravity" | "hermes"
    )
}

pub fn strip(src: &str, keep: Keep) -> String {
    let token = re!(r#"//|/\*|b?r#*"|b?"|b?'"#);
    let char_lit = re_at!(r"b?'(?:\\.[^']*|[^\\'])'");
    let patch = re_at!(
        r#"b?(?:r#*)?"\*\*\* (?:Begin Patch|End Patch|End of File|(?:Add|Update|Delete) File:|Move to:)"#
    );
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let Some(m) = token.find_at(src, i) else {
            out.extend_from_slice(&b[i..]);
            break;
        };
        out.extend_from_slice(&b[i..m.start()]);
        i = m.start();
        let tok = m.as_str();
        let j = if tok == "//" {
            b[i..].iter().position(|&c| c == b'\n').map_or(n, |p| i + p)
        } else if tok == "/*" {
            block_comment_end(b, i)
        } else if tok.ends_with('\'') {
            match char_lit.find(&src[i..]) {
                Some(c) => i + c.end(),
                None => {
                    out.extend_from_slice(tok.as_bytes());
                    i = m.end();
                    continue;
                }
            }
        } else if tok.contains('r') {
            let hashes = tok
                .trim_start_matches('b')
                .trim_start_matches('r')
                .trim_end_matches('"');
            let close = format!("\"{hashes}");
            match src[m.end()..].find(&close) {
                Some(p) => m.end() + p + close.len(),
                None => n,
            }
        } else {
            let mut j = m.end();
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            (j + 1).min(n)
        };
        let lit = &src[i..j];
        let mut blank: Vec<u8> = lit
            .bytes()
            .map(|c| if c == b'\n' { c } else { b' ' })
            .collect();
        let string = tok.ends_with('"');
        if keep.git && string && git_literal(lit) {
            blank[0] = GIT_MARK;
        } else if keep.hosts && string && host_literal(lit) {
            blank[0] = HOST_MARK;
        } else if keep.patch && string && patch.is_match(lit) {
            blank[0] = PATCH_MARK;
        } else if keep.mark && string && blank.last() == Some(&b' ') {
            if let Some(last) = blank.last_mut() {
                *last = b'"';
            }
        } else if keep.mark && (tok == "//" || tok == "/*") {
            for c in &mut blank {
                if *c == b' ' {
                    *c = COMMENT_MARK;
                }
            }
        }
        out.extend_from_slice(&blank);
        i = j;
    }
    String::from_utf8(out).unwrap_or_default()
}

pub fn block_end(s: &[u8], i: usize) -> Option<usize> {
    let mut depth: i64 = 0;
    for (j, &c) in s.iter().enumerate().skip(i) {
        match c {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' | b';' if depth == 0 => return Some(j),
            _ => {}
        }
    }
    None
}

pub fn matching_brace(s: &[u8], i: usize) -> usize {
    let mut depth: i64 = 0;
    for (j, &c) in s.iter().enumerate().skip(i) {
        if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                return j;
            }
        }
    }
    s.len().saturating_sub(1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn stripping_does_not_rescan_the_source_per_token() {
        let (few, many) = crate::py::scans_grow(|n| {
            let src = "let s = \"e\u{301}\"; // c\u{b2}\nlet t = 'x';\n".repeat(n);
            super::strip(&src, super::PLAIN).matches("let").count()
        });
        assert_eq!(few, many);
    }
}
