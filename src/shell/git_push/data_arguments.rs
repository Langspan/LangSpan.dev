use super::Word;

pub(super) fn python_stdin(words: &[Word]) -> bool {
    let [program, stdin] = words else {
        return false;
    };
    stdin.literal() == Some("-")
        && program.literal().is_some_and(|path| {
            let name = path.rsplit('/').next().unwrap_or_default();
            name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') == "python"
        })
}

pub(super) fn only_prints(words: &[Word]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    let Some(name) = program.literal().and_then(|path| path.rsplit('/').next()) else {
        return false;
    };
    let family = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    match (family, args) {
        ("python", [flag, code]) if flag.literal() == Some("-c") => {
            code.literal().is_some_and(print_literal)
        }
        ("awk" | "gawk", [script, files @ ..]) => {
            script.literal().is_some_and(print_field)
                && files.iter().all(|file| {
                    file.literal()
                        .is_some_and(|path| !path.starts_with('-') && !path.contains('='))
                })
        }
        _ => false,
    }
}

fn print_literal(code: &str) -> bool {
    let Some(argument) = code
        .trim()
        .strip_prefix("print(")
        .and_then(|s| s.strip_suffix(')'))
    else {
        return false;
    };
    let literal = argument.trim();
    let Some(quote @ ('\'' | '"')) = literal.chars().next() else {
        return false;
    };
    literal
        .strip_prefix(quote)
        .and_then(|s| s.strip_suffix(quote))
        .is_some_and(|text| !text.contains([quote, '\\', '\n', '\r']))
}

fn print_field(code: &str) -> bool {
    let Some(body) = code
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
    else {
        return false;
    };
    let mut words = body.split_ascii_whitespace();
    words.next() == Some("print")
        && words.next().is_none_or(|field| {
            field
                .strip_prefix('$')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        && words.next().is_none()
}
