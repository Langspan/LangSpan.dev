//! The files a few literal shell forms will write, and the paths a command
//! reads. Pure and conservative: anything outside the grammar is unknown.

use std::collections::{BTreeMap, BTreeSet};
use std::iter::Peekable;
use std::str::Chars;

/// A longer command is not parsed.
pub const MAX_COMMAND_BYTES: usize = 8 * 1024;
/// At most this many write targets, the core's limit for one admission.
pub const MAX_TARGETS: usize = 64;

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    /// A word whose unquoted start is `NAME=`, which the shell takes as an
    /// assignment when it comes before a command's name.
    Assign(String),
    /// A whole word that is only `$NAME`, `${NAME}` or `"$NAME"`.
    Var(String),
    /// `;`, `&&` or `|`: the parts all run, so their writes are a union.
    Separator(Join),
    /// `>` or `>>`, with the file descriptor written before it, if any.
    Redirect(Option<u32>),
    /// `N>&M`: a descriptor copied, no file named.
    Duplicate,
}

/// How a part of a command is joined to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    /// `;`: the next part runs whatever this one did.
    Then,
    /// `&&`: the next part runs only if this one succeeded.
    And,
    /// `|`: both run, each in a subshell of its own.
    Pipe,
}

fn is_separator(token: &Token) -> bool {
    matches!(token, Token::Separator(_))
}

/// A shell variable name the shell gives no meaning of its own: in Bash or
/// zsh these are read-only, change as they are read, or change how a later
/// word is split.
fn plain_name(name: &str) -> bool {
    const SPECIAL: &str = "IFS RANDOM SRANDOM SECONDS LINENO HISTCMD OPTIND OPTARG GROUPS \
        FUNCNAME UID EUID GID EGID PPID SHELLOPTS EPOCHSECONDS EPOCHREALTIME status pipestatus";
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !SPECIAL.split(' ').any(|special| special == name)
        && !name.starts_with("BASH")
        && !name.starts_with("ZSH")
}

/// After a `$`: a variable `NAME` or `{NAME}`, then `close` if given, and
/// then the end of the word. `chars` moves past it only if it is one.
fn variable(chars: &mut Peekable<Chars<'_>>, close: Option<char>) -> Option<String> {
    let mut probe = chars.clone();
    let braced = probe.next_if_eq(&'{').is_some();
    let mut name = String::new();
    while let Some(c) = probe.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
        name.push(c);
    }
    let closed = (!braced || probe.next() == Some('}'))
        && close.is_none_or(|close| probe.next() == Some(close))
        && probe
            .peek()
            .is_none_or(|c| matches!(c, ' ' | '\t' | ';' | '&' | '|' | '>'));
    if !closed || !plain_name(&name) {
        return None;
    }
    *chars = probe;
    Some(name)
}

/// The files a command will write, when the whole command is a sequence of
/// supported forms whose targets are literal paths. `Ok(empty)` means it
/// writes no file (`echo`, `cat a`); `Err` means the write set is unknown.
/// Paths are as written (`./` segments removed), not yet resolved.
pub fn write_targets(command: &str) -> Result<Vec<String>, &'static str> {
    // `cat > PATH` with one heredoc writes PATH alone; its body is skipped,
    // never read as shell (issue #24).
    if let Some((target, body, quoted, after)) = cat_heredoc(command)
        && (quoted || !body.contains(['$', '`', '\\']))
    {
        // A line after the closing one runs next, as after `;`, so it is
        // read by the same rules: `EOF` then `cat notes.md`, say.
        let mut targets = if after.trim().is_empty() {
            Vec::new()
        } else {
            write_targets(after)?
        };
        targets.push(target);
        targets.sort();
        targets.dedup();
        if targets.len() > MAX_TARGETS {
            return Err("command names more than 64 write targets");
        }
        return Ok(targets);
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err("command longer than the parsed limit");
    }
    if let Some(unrolled) = unroll_for(command)? {
        return write_targets(&unrolled);
    }
    let tokens = tokenize(command)?;
    let joins: Vec<Join> = tokens
        .iter()
        .filter_map(|token| match token {
            Token::Separator(join) => Some(*join),
            _ => None,
        })
        .collect();
    let mut targets = BTreeSet::new();
    let mut values = BTreeMap::new();
    for (at, part) in tokens.split(is_separator).enumerate() {
        if part.iter().all(|token| matches!(token, Token::Assign(_))) && !part.is_empty() {
            // An assignment alone sets the shell's variable for what comes
            // later, but only if it always runs, in this shell.
            let before = at.checked_sub(1).and_then(|at| joins.get(at));
            if !matches!(before, None | Some(Join::Then)) || joins.get(at) == Some(&Join::Pipe) {
                return Err("a variable assigned only on some paths or in a pipeline");
            }
            assign(part, &mut values)?;
            continue;
        }
        let part = part
            .iter()
            .map(|token| match token {
                Token::Var(name) => values
                    .get(name)
                    .map(|value: &String| Token::Word(value.clone()))
                    .ok_or("a variable not given a literal value earlier in the command"),
                token => Ok(token.clone()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        simple_command(&part, &mut targets)?;
        if targets.len() > MAX_TARGETS {
            return Err("command names more than 64 write targets");
        }
    }
    Ok(targets.into_iter().collect())
}

/// `for NAME in W1 W2; do BODY; done` as the whole command, written out as
/// `NAME=W1; BODY; NAME=W2; BODY`, so each pass is admitted as its literal
/// form (issue #24). `Ok(None)` when the command is not such a loop. Each
/// word must be a plain literal word (the rule of an assigned value, so a
/// glob, a quote or an expansion is refused); the body runs in this shell
/// like any other part, and anything in it the parser does not know is
/// unknown, as `done` or a nested `for` would be.
fn unroll_for(command: &str) -> Result<Option<String>, &'static str> {
    let Some(rest) = command.trim().strip_prefix("for ") else {
        return Ok(None);
    };
    let Some(inner) = rest.strip_suffix("; done") else {
        return Err("a loop that is not for NAME in WORDS; do COMMANDS; done");
    };
    let Some((head, body)) = inner.split_once("; do ") else {
        return Err("a loop that is not for NAME in WORDS; do COMMANDS; done");
    };
    let Some((name, words)) = head.split_once(" in ") else {
        return Err("a loop that is not for NAME in WORDS; do COMMANDS; done");
    };
    let words: Vec<&str> = words.split(' ').filter(|word| !word.is_empty()).collect();
    if !plain_name(name) || words.is_empty() || body.trim().is_empty() {
        return Err("a loop whose variable or words are not plain");
    }
    if words.len() > MAX_TARGETS {
        return Err("a loop over more than 64 words");
    }
    let mut unrolled = String::new();
    for word in words {
        let mut values = BTreeMap::new();
        assign(&[Token::Assign(format!("{name}={word}"))], &mut values)?;
        unrolled.push_str(&format!("{name}={word}; {}; ", body.trim()));
    }
    unrolled.truncate(unrolled.len() - 2);
    Ok(Some(unrolled))
}

/// Keeps each `NAME=value` of an assignment-only part. A value is kept only
/// when the shell would neither split nor expand it where it is used, so
/// `$NAME` there is exactly the value.
fn assign(part: &[Token], values: &mut BTreeMap<String, String>) -> Result<(), &'static str> {
    for token in part {
        let Token::Assign(word) = token else {
            return Err("a variable assignment");
        };
        let Some((name, value)) = word.split_once('=') else {
            return Err("a variable assignment");
        };
        if value.is_empty()
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/+,:@%".contains(&b))
        {
            return Err("a variable whose value is empty or not a plain word");
        }
        values.insert(name.to_owned(), value.to_owned());
    }
    Ok(())
}

/// At most this many words of one command are taken as paths it looked at.
pub const MAX_LOOKED_WORDS: usize = 16;

/// The words of a command that name what it reads, for presence (roadmap
/// A13): every operand of a program that only reads or lists the files it
/// is given (`cat`, `head`, `ls`, ...), and the operands after the pattern
/// of a search (`grep`, `rg`) whose options are all flags that program is
/// known to take without a value, so the pattern is never among them. A
/// search with any other option gives nothing. Options are not operands.
/// After a command that can change the shell's directory (`cd`, `pushd`,
/// `popd`, `source`, `.`, `eval`), only absolute operands are taken, since
/// a relative one would be resolved against the wrong directory. Anything
/// the parser does not take, or any other program, gives nothing. The
/// words are as written; the caller keeps only those that name an existing
/// path in the checkout.
pub fn looked_at(command: &str) -> Vec<String> {
    const READERS: [&str; 13] = [
        "cat", "head", "tail", "less", "more", "wc", "nl", "ls", "stat", "file", "diff", "tree",
        "du",
    ];
    // Each search program's flags that take no value. A flag of one may
    // take a value in another (`rg -E ENCODING`, `rg -r REPLACEMENT`).
    const GREP: (&str, &[&str]) = (
        "nrRilLcHhsFEwvoxqI",
        &[
            "--line-number",
            "--ignore-case",
            "--recursive",
            "--files-with-matches",
            "--count",
            "--fixed-strings",
            "--word-regexp",
            "--invert-match",
        ],
    );
    const RG: (&str, &[&str]) = (
        "nilcHIFwvoxqusSLN",
        &[
            "--line-number",
            "--ignore-case",
            "--files-with-matches",
            "--count",
            "--fixed-strings",
            "--word-regexp",
            "--invert-match",
            "--hidden",
            "--no-heading",
        ],
    );
    const DIRECTORY: [&str; 5] = ["cd", "pushd", "popd", "source", "eval"];
    if command.len() > MAX_COMMAND_BYTES {
        return Vec::new();
    }
    let Ok(tokens) = tokenize(command) else {
        return Vec::new();
    };
    // A variable could name a program that moves the shell.
    if tokens.iter().any(|token| matches!(token, Token::Var(_))) {
        return Vec::new();
    }
    let mut looked = Vec::new();
    // Set once a command may have changed the shell's directory.
    let mut moved = false;
    for part in tokens.split(is_separator) {
        let mut words = Vec::new();
        let mut tokens = part.iter();
        while let Some(token) = tokens.next() {
            match token {
                Token::Word(word) | Token::Assign(word) => words.push(word.as_str()),
                // A redirection's file is written, not read.
                Token::Redirect(_) => {
                    tokens.next();
                }
                Token::Duplicate | Token::Separator(_) | Token::Var(_) => {}
            }
        }
        let Some((&program, args)) = words.split_first() else {
            continue;
        };
        let name = program.rsplit('/').next().unwrap_or(program);
        let search = match name {
            "grep" | "egrep" | "fgrep" => Some(GREP),
            "rg" => Some(RG),
            _ => None,
        };
        let operands: Vec<&str> = if READERS.contains(&name) {
            args.iter()
                .copied()
                .filter(|arg| !arg.starts_with('-'))
                .collect()
        } else if let Some((flags, long)) = search {
            match operands(args, flags, long) {
                // The first operand is the pattern.
                Ok(operands) => operands.into_iter().skip(1).collect(),
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let relative_ok = !moved;
        // `command cd`, `builtin cd` or `X=1 cd` move the shell as well.
        moved |= program == "." || words.iter().any(|word| DIRECTORY.contains(word));
        for operand in operands
            .into_iter()
            .filter(|operand| relative_ok || operand.starts_with('/'))
        {
            let operand = operand.trim_start_matches("./");
            if !operand.is_empty() && !looked.iter().any(|seen| seen == operand) {
                looked.push(operand.to_owned());
            }
        }
    }
    looked.truncate(MAX_LOOKED_WORDS);
    looked
}

/// The word being read.
#[derive(Default)]
struct Partial {
    text: String,
    /// A word exists once any of its characters or quotes has been read,
    /// so `''` is an empty word rather than nothing.
    started: bool,
    quoted: bool,
    /// The word began `NAME=` with no quote before the `=`.
    assign: bool,
}

impl Partial {
    fn end(&mut self, tokens: &mut Vec<Token>) {
        let word = std::mem::take(self);
        if word.started {
            tokens.push(if word.assign {
                Token::Assign(word.text)
            } else {
                Token::Word(word.text)
            });
        }
    }
}

fn tokenize(command: &str) -> Result<Vec<Token>, &'static str> {
    let mut tokens = Vec::new();
    let mut word = Partial::default();
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => word.end(&mut tokens),
            '\n' | '\r' => return Err("a command of more than one line"),
            ';' => {
                word.end(&mut tokens);
                tokens.push(Token::Separator(Join::Then));
            }
            '&' => {
                word.end(&mut tokens);
                if chars.next_if_eq(&'&').is_none() {
                    return Err("a background command or `&>`");
                }
                tokens.push(Token::Separator(Join::And));
            }
            '|' => {
                word.end(&mut tokens);
                if chars.peek().is_some_and(|next| matches!(next, '|' | '&')) {
                    return Err("`||` or `|&`");
                }
                tokens.push(Token::Separator(Join::Pipe));
            }
            '>' => {
                // `2>` names a descriptor only when the digits stand alone.
                let fd = if word.started
                    && !word.quoted
                    && word.text.bytes().all(|b| b.is_ascii_digit())
                {
                    let fd = word
                        .text
                        .parse::<u32>()
                        .map_err(|_| "a malformed redirection")?;
                    word = Partial::default();
                    Some(fd)
                } else {
                    word.end(&mut tokens);
                    None
                };
                chars.next_if_eq(&'>');
                if chars.next_if_eq(&'&').is_some() {
                    let mut digits = 0;
                    while chars.next_if(char::is_ascii_digit).is_some() {
                        digits += 1;
                    }
                    if digits == 0 {
                        return Err("a malformed descriptor copy");
                    }
                    tokens.push(Token::Duplicate);
                } else if chars.peek() == Some(&'|') {
                    return Err("`>|`");
                } else {
                    tokens.push(Token::Redirect(fd));
                }
            }
            '\'' => {
                word.started = true;
                word.quoted = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.text.push(c),
                        None => return Err("an unterminated quote"),
                    }
                }
            }
            '"' if !word.started && chars.peek() == Some(&'$') => {
                chars.next();
                let name = variable(&mut chars, Some('"'))
                    .ok_or("an expansion or escape inside double quotes")?;
                tokens.push(Token::Var(name));
            }
            '"' => {
                word.started = true;
                word.quoted = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('$' | '`' | '\\') => {
                            return Err("an expansion or escape inside double quotes");
                        }
                        Some(c) => word.text.push(c),
                        None => return Err("an unterminated quote"),
                    }
                }
            }
            // A heredoc, input redirection or process substitution stops the
            // parse here, before any body that follows is read as shell.
            '<' => return Err("input redirection, a heredoc or process substitution"),
            '$' if !word.started => {
                let name =
                    variable(&mut chars, None).ok_or("a variable or command substitution")?;
                tokens.push(Token::Var(name));
            }
            '$' | '`' => return Err("a variable or command substitution"),
            '\\' => return Err("a backslash escape"),
            '*' | '?' | '[' | ']' | '{' | '}' | '~' => return Err("a glob or expansion"),
            '(' | ')' => return Err("a subshell or function"),
            '!' | '#' => return Err("history expansion or a comment"),
            c if c.is_control() => return Err("a control character"),
            c => {
                if c == '=' && !word.quoted && !word.assign && plain_name(&word.text) {
                    word.assign = true;
                }
                word.started = true;
                word.text.push(c);
            }
        }
    }
    word.end(&mut tokens);
    Ok(tokens)
}

fn simple_command(tokens: &[Token], targets: &mut BTreeSet<String>) -> Result<(), &'static str> {
    let mut words = Vec::new();
    let mut tokens = tokens.iter();
    while let Some(token) = tokens.next() {
        match token {
            Token::Word(word) | Token::Assign(word) => words.push(word.as_str()),
            Token::Duplicate => {}
            Token::Var(_) => return Err("a variable or command substitution"),
            Token::Redirect(fd) => {
                let Some(Token::Word(target) | Token::Assign(target)) = tokens.next() else {
                    return Err("a redirection without a file");
                };
                if !matches!(fd, None | Some(1) | Some(2)) {
                    return Err("a redirection of an unusual descriptor");
                }
                if target != "/dev/null" {
                    targets.insert(literal_path(target)?);
                }
            }
            Token::Separator(_) => return Err("a separator inside one command"),
        }
    }
    let Some((&name, args)) = words.split_first() else {
        // `> file` alone truncates it; an empty part is a syntax error.
        return if targets.is_empty() {
            Err("an empty command")
        } else {
            Ok(())
        };
    };
    if name.contains('=') {
        return Err("a variable assignment");
    }
    let mut add = |paths: &[&str]| -> Result<(), &'static str> {
        for path in paths {
            targets.insert(literal_path(path)?);
        }
        Ok(())
    };
    match name {
        "echo" | "printf" | "cat" | "true" => Ok(()),
        "tee" => add(&operands(
            args,
            "aip",
            &["--append", "--ignore-interrupts"],
        )?),
        "rm" => add(&nonempty(operands(
            args,
            "fiv",
            &["--force", "--verbose"],
        )?)?),
        "touch" => add(&nonempty(operands(args, "acm", &["--no-create"])?)?),
        "mv" | "cp" => {
            let flags = if name == "mv" { "fniv" } else { "fnipv" };
            let files = operands(args, flags, &["--force", "--verbose"])?;
            let [source, destination] = files.as_slice() else {
                return Err("mv or cp with other than one source and one destination");
            };
            if name == "mv" {
                add(&[source, destination])
            } else {
                add(&[destination])
            }
        }
        "truncate" => add(&truncate_operands(args)?),
        "sed" => {
            let files = sed_targets(args)?;
            add(&files.iter().map(String::as_str).collect::<Vec<_>>())
        }
        _ => Err("a command outside the supported set"),
    }
}

/// Non-option arguments, after checking every option is one of `flags`
/// (single letters, combinable) or `long`. `--` ends the options.
fn operands<'a>(
    args: &[&'a str],
    flags: &str,
    long: &[&str],
) -> Result<Vec<&'a str>, &'static str> {
    let mut files = Vec::new();
    let mut options = true;
    for &arg in args {
        if options && arg == "--" {
            options = false;
        } else if options && arg.starts_with("--") {
            if !long.contains(&arg) {
                return Err("an unsupported option");
            }
        } else if options && arg.starts_with('-') && arg.len() > 1 {
            if !arg[1..].chars().all(|c| flags.contains(c)) {
                return Err("an unsupported option");
            }
        } else {
            files.push(arg);
        }
    }
    Ok(files)
}

fn nonempty(files: Vec<&str>) -> Result<Vec<&str>, &'static str> {
    if files.is_empty() {
        return Err("a command with no file operand");
    }
    Ok(files)
}

fn truncate_operands<'a>(args: &[&'a str]) -> Result<Vec<&'a str>, &'static str> {
    let mut files = Vec::new();
    let mut sized = false;
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        if arg == "-s" {
            args.next().ok_or("truncate -s without a size")?;
            sized = true;
        } else if arg.starts_with("--size=") || (arg.starts_with("-s") && arg.len() > 2) {
            sized = true;
        } else if arg == "-c" || arg == "--no-create" {
        } else if arg.starts_with('-') {
            return Err("an unsupported option");
        } else {
            files.push(arg);
        }
    }
    if !sized {
        return Err("truncate without a size");
    }
    nonempty(files)
}

/// `sed` writes files only with `-i`, and then only those it is given, when
/// its script is made of commands that write nowhere else.
fn sed_targets(args: &[&str]) -> Result<Vec<String>, &'static str> {
    let mut in_place = false;
    let mut suffix = String::new();
    let mut script = false;
    let mut files = Vec::new();
    let mut args = args.iter().peekable();
    let mut options = true;
    while let Some(&arg) = args.next() {
        match arg {
            "--" if options => options = false,
            "-i" | "--in-place" if options => {
                in_place = true;
                // BSD sed takes the backup suffix as the next argument; an
                // empty one is the usual `sed -i '' …`.
                args.next_if(|next| next.is_empty());
            }
            "-e" if options => {
                sed_script(args.next().ok_or("sed -e without a script")?)?;
                script = true;
            }
            _ if options && arg.starts_with("--in-place=") => {
                in_place = true;
                suffix = arg["--in-place=".len()..].into();
            }
            _ if options && arg.starts_with("--expression=") => {
                sed_script(&arg["--expression=".len()..])?;
                script = true;
            }
            _ if options && arg.starts_with("-i") => {
                in_place = true;
                suffix = arg[2..].into();
            }
            "--quiet" | "--silent" | "--regexp-extended" | "--posix" | "--separate"
            | "--null-data"
                if options => {}
            _ if options && arg.starts_with('-') && arg.len() > 1 => {
                if !arg[1..].chars().all(|c| "nErsuz".contains(c)) {
                    return Err("an unsupported sed option");
                }
            }
            _ if !script => {
                sed_script(arg)?;
                script = true;
            }
            _ => files.push(arg),
        }
    }
    if !script {
        return Err("sed without a script");
    }
    if !in_place {
        return Ok(Vec::new());
    }
    if files.is_empty() {
        return Err("sed -i without a file");
    }
    if suffix.contains(['/', '*']) {
        return Err("a sed backup suffix naming another place");
    }
    let mut targets: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
    if !suffix.is_empty() {
        targets.extend(files.iter().map(|file| format!("{file}{suffix}")));
    }
    Ok(targets)
}

/// Accept a script of `s`, `y`, `d` and `p` commands with simple addresses.
/// Anything that could write or run elsewhere (`w`, `W`, `r`, `e`, an `s`
/// flag of `w` or `e`, a script file) is refused.
fn sed_script(script: &str) -> Result<(), &'static str> {
    const UNSUPPORTED: &str = "a sed script with commands outside s, y, d and p";
    let mut chars = script.chars().peekable();
    let skip_blank = |chars: &mut std::iter::Peekable<std::str::Chars>| {
        while chars
            .next_if(|c| matches!(c, ' ' | '\t' | '\n' | ';'))
            .is_some()
        {}
    };
    // Read up to an unescaped `delimiter`, returning false if it never comes.
    let delimited = |chars: &mut std::iter::Peekable<std::str::Chars>, delimiter: char| loop {
        match chars.next() {
            Some('\\') => {
                if chars.next().is_none() {
                    return false;
                }
            }
            Some('\n') | None => return false,
            Some(c) if c == delimiter => return true,
            Some(_) => {}
        }
    };
    let address = |chars: &mut std::iter::Peekable<std::str::Chars>| -> Result<(), &'static str> {
        if chars.next_if(char::is_ascii_digit).is_some() {
            while chars.next_if(char::is_ascii_digit).is_some() {}
        } else if chars.next_if_eq(&'$').is_some() {
        } else if chars.next_if_eq(&'/').is_some() && !delimited(chars, '/') {
            return Err(UNSUPPORTED);
        }
        Ok(())
    };
    skip_blank(&mut chars);
    while chars.peek().is_some() {
        address(&mut chars)?;
        if chars.next_if_eq(&',').is_some() {
            address(&mut chars)?;
        }
        chars.next_if_eq(&'!');
        match chars.next() {
            Some(command @ ('s' | 'y')) => {
                let delimiter = chars.next().ok_or(UNSUPPORTED)?;
                if matches!(delimiter, '\\' | '\n' | ' ') {
                    return Err(UNSUPPORTED);
                }
                if !delimited(&mut chars, delimiter) || !delimited(&mut chars, delimiter) {
                    return Err(UNSUPPORTED);
                }
                if command == 's' {
                    while chars
                        .next_if(|c| c.is_ascii_digit() || matches!(c, 'g' | 'i' | 'I' | 'p'))
                        .is_some()
                    {}
                }
            }
            Some('d' | 'p') => {}
            _ => return Err(UNSUPPORTED),
        }
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        match chars.peek() {
            None | Some(';' | '\n') => skip_blank(&mut chars),
            Some(_) => return Err(UNSUPPORTED),
        }
    }
    Ok(())
}

/// A literal path with `.` segments removed. `..`, an empty path and one
/// that names only `.` are refused.
fn literal_path(path: &str) -> Result<String, &'static str> {
    if path.is_empty() || path.len() > 4096 {
        return Err("an empty or overlong path");
    }
    let absolute = path.starts_with('/');
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err("a path with `..`"),
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err("a path naming a directory");
    }
    let joined = parts.join("/");
    Ok(if absolute {
        format!("/{joined}")
    } else {
        joined
    })
}

/// The file a quoted heredoc writes whole, and what it writes: `cat > PATH
/// <<'EOF'` or `cat <<'EOF' > PATH` (the delimiter in single or double
/// quotes), the body, then a line that is exactly the delimiter, with
/// nothing after it. A quoted delimiter means the shell expands nothing in
/// the body, so the body is the file's new content. Used for the write-time
/// break check ([ADR 0029](../docs/adr/0029-break-alerts-at-write-time.md));
/// it admits nothing. Any other shape is `None`: `>>`, `<<-`, an unquoted
/// delimiter, a second heredoc or command, or text after the closing line.
/// The path is as written, not yet resolved.
pub fn heredoc_write(command: &str) -> Option<(String, String)> {
    let (target, body, quoted, after) = cat_heredoc(command)?;
    (quoted && after.is_empty()).then_some((target, body))
}

/// `heredoc_write`'s form with the delimiter quoted or not, and with any text
/// after the closing line: the target, the body as written, whether the
/// delimiter was quoted, and that text. An unquoted delimiter is a bare word
/// of letters, digits and `_`.
fn cat_heredoc(command: &str) -> Option<(String, String, bool, &str)> {
    if command.len() > langspan_graph::MAX_SOURCE_BYTES + MAX_COMMAND_BYTES {
        return None;
    }
    let (head, rest) = command.split_once('\n')?;
    if head.len() > MAX_COMMAND_BYTES || head.contains(">>") {
        return None;
    }
    let at = head.find("<<")?;
    let word = head[at + 2..].trim_start_matches([' ', '\t']);
    let (delimiter, tail, quoted) = match word.strip_prefix(['\'', '"']) {
        Some(quoted) => {
            let quote = word.chars().next()?;
            let (delimiter, tail) = quoted.split_once(quote)?;
            (delimiter, tail, true)
        }
        None => {
            let end = word
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(word.len());
            let (delimiter, tail) = word.split_at(end);
            (delimiter, tail, false)
        }
    };
    if delimiter.is_empty()
        || !delimiter
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || tail.starts_with(|c: char| !matches!(c, ' ' | '\t'))
    {
        return None;
    }
    // What is left of the first line: `cat` and one `>` redirection. A
    // second `<` stops the tokenizer.
    let tokens = tokenize(&format!("{} {tail}", &head[..at])).ok()?;
    let [
        Token::Word(name),
        Token::Redirect(None | Some(1)),
        Token::Word(target),
    ] = tokens.as_slice()
    else {
        return None;
    };
    if name != "cat" || target == "/dev/null" {
        return None;
    }
    let target = literal_path(target).ok()?;
    let mut remaining = Some(rest);
    let mut body = String::new();
    loop {
        let text = remaining?;
        let (line, after) = match text.split_once('\n') {
            Some((line, after)) => (line, Some(after)),
            None => (text, None),
        };
        remaining = after;
        if line == delimiter {
            break;
        }
        body.push_str(line);
        body.push('\n');
    }
    Some((target, body, quoted, remaining.unwrap_or_default()))
}
