//! Which commands only read ([ADR 0011](../../docs/adr/0011-shell-writes.md)).
//! Never a guess: one word outside the list below, and the command may write.

use super::parse::{Join, Token, sed_targets, tokenize_reading};

/// Every option a listed program is known not to write by. In `short`, a
/// letter before `:` takes a value, in the same word or the next.
struct Reader {
    name: &'static str,
    short: &'static str,
    long: &'static [&'static str],
    operands: std::ops::RangeInclusive<usize>,
}

const ANY: std::ops::RangeInclusive<usize> = 0..=usize::MAX;

const fn reader(
    name: &'static str,
    short: &'static str,
    long: &'static [&'static str],
    operands: std::ops::RangeInclusive<usize>,
) -> Reader {
    Reader {
        name,
        short,
        long,
        operands,
    }
}

const READERS: [Reader; 17] = [
    reader("cd", "", &[], 1..=1),
    reader("cat", "benstuv", &[], ANY),
    reader("true", "", &[], 0..=0),
    reader("pwd", "LP", &[], 0..=0),
    reader("sleep", "", &[], 1..=1),
    reader("uptime", "", &[], 0..=0),
    reader("basename", "", &[], 1..=2),
    reader("dirname", "", &[], 1..=1),
    reader("ls", "1ACFGHLRSTacdfghiklmnopqrstux", &[], ANY),
    reader("wc", "Lclmw", &[], ANY),
    reader("head", "c:n:qv", &["--lines", "--bytes"], ANY),
    reader("tail", "Fc:fn:qrv", &["--lines", "--bytes"], ANY),
    reader("cut", "b:c:d:f:ns", &[], ANY),
    reader("tr", "Ccdsu", &[], 1..=2),
    reader("uniq", "cdiu", &[], 0..=1),
    reader("diff", "BNU:abiqruw", &["--brief", "--unified"], 2..=2),
    reader(
        "sort",
        "Vbcdfghik:nrst:u",
        &[
            "--key",
            "--numeric-sort",
            "--reverse",
            "--unique",
            "--version-sort",
        ],
        ANY,
    ),
];

const GREP: Reader = reader(
    "grep",
    "A:B:C:EFGHILRTabce:f:hilm:noqrsvwx",
    &[
        "--color",
        "--count",
        "--exclude",
        "--exclude-dir",
        "--extended-regexp",
        "--files-with-matches",
        "--fixed-strings",
        "--ignore-case",
        "--include",
        "--invert-match",
        "--line-number",
        "--max-count",
        "--only-matching",
        "--quiet",
        "--recursive",
        "--word-regexp",
    ],
    ANY,
);

impl Reader {
    /// GNU programs take an option anywhere, BSD ones only before the first
    /// operand: `uniq a -u` writes a file named `-u`. A word after an operand
    /// has to be harmless as either.
    fn reads(&self, args: &[&str]) -> bool {
        let mut operands = 0;
        let mut options = true;
        let mut args = args.iter();
        while let Some(&arg) = args.next() {
            operands += usize::from(operands > 0);
            if !options || arg == "-" || !arg.starts_with('-') {
                operands = operands.max(1);
            } else if arg == "--" {
                options = false;
            } else if arg.starts_with("--") {
                let name = arg.split_once('=').map_or(arg, |(name, _)| name);
                if !self.long.contains(&name) {
                    return false;
                }
            } else {
                match self.takes_value(arg.trim_start_matches('-')) {
                    None => return false,
                    Some(true) if args.next().is_none() => return false,
                    Some(_) => {}
                }
            }
        }
        self.operands.contains(&operands)
    }

    /// Whether these letters need the next word for a value; `None` when one
    /// is not listed.
    fn takes_value(&self, letters: &str) -> Option<bool> {
        if self.count_alone() && letters.bytes().all(|b| b.is_ascii_digit()) {
            return Some(false);
        }
        for (at, letter) in letters.char_indices() {
            let mut listed = self.short.chars().skip_while(|known| *known != letter);
            listed.next().filter(|_| letter != ':')?;
            if listed.next() == Some(':') {
                return Some(at + letter.len_utf8() == letters.len());
            }
        }
        Some(false)
    }

    /// `head -5`, `tail -5`.
    fn count_alone(&self) -> bool {
        matches!(self.name, "head" | "tail")
    }
}

/// Whether the whole command only reads: parts joined by `;`, `&&` or `|`,
/// each a listed program with listed options, all literal text. Output goes
/// nowhere but the call's own, `/dev/null` or the next part.
pub(crate) fn only_reads(command: &str) -> bool {
    tokenize_reading(command).is_ok_and(|tokens| {
        tokens
            .split(|token| matches!(token, Token::Separator(Join::Then | Join::And | Join::Pipe)))
            .all(part_reads)
    })
}

fn part_reads(tokens: &[Token]) -> bool {
    let mut words = Vec::new();
    let mut tokens = tokens.iter();
    while let Some(token) = tokens.next() {
        match token {
            Token::Word(word) => words.push(word.as_str()),
            Token::Assign(word) if !words.is_empty() => words.push(word.as_str()),
            Token::Duplicate => {}
            Token::Redirect(None | Some(1 | 2)) if matches!(tokens.next(), Some(Token::Word(to)) if to == "/dev/null") =>
                {}
            _ => return false,
        }
    }
    let Some((&name, args)) = words.split_first() else {
        return false;
    };
    match name {
        "echo" => true,
        "printf" => args.first().is_some_and(|format| !format.starts_with('-')),
        "sed" => sed_targets(args).is_ok_and(|files| files.is_empty()),
        "grep" => GREP.reads(args),
        _ => READERS
            .iter()
            .any(|reader| reader.name == name && reader.reads(args)),
    }
}

#[cfg(test)]
#[path = "../../tests/properties/shell_reads.rs"]
mod properties;
