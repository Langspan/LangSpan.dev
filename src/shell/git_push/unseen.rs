//! Whether a line holds something LangSpan cannot read that may push. Only a
//! woken session asks, since nobody watches it: for the rest such a line runs
//! (ADR 0007). Words in data are still no push: a note, a heredoc written to
//! a file, a message, a pattern, a file name.
//!
//! Nothing else uses this file. If wake goes, it goes with
//! `push_route::woken` and `Command::input_expands`.

use super::*;

/// Programs that never run their arguments or their input.
const DATA: &str = "echo printf grep egrep fgrep rg codex ls cat wc diff cmp touch mkdir rmdir rm cp mv ln head tail less more file stat du tree chmod sort uniq cut tee readlink realpath basename dirname cd pushd popd which";
/// Programs that run text among their arguments, some of it from elsewhere.
const TEXT: &str = "ssh su trap watch parallel xargs script";
/// Languages whose code comes as an argument or on standard input.
const CODE: &str =
    "python perl ruby node php lua awk gawk sed osascript pwsh powershell deno bun csh tcsh";
/// Options whose value a program runs.
const EXECUTES: &str = "-c -e -x -exec -execdir -ok --exec --eval --extcmd --pre";

pub(crate) fn may_hide_a_push(command: &str) -> bool {
    text_hides(command, false, 0)
}

fn names(text: &str) -> bool {
    let named = |text: &str| {
        has_word(text, "git") && (has_word(text, "push") || text.contains("send-pack"))
    };
    named(text) || named(&unquoted(text))
}

/// Whether `text`, run by a shell, may push unseen. `named`: the words are in
/// the line it is part of.
fn text_hides(text: &str, named: bool, nesting: usize) -> bool {
    let joined = text.replace("\\\n", "");
    let plain = unquoted(&joined);
    let named = named || names(&joined);
    let hints = ["push", "send-pack", "alias", "$", "`"];
    if !named
        && !(plain.contains("git")
            && hints
                .iter()
                .any(|hint| plain.contains(hint) || joined.contains(hint)))
    {
        return false;
    }
    if nesting > MAX_NESTING || text.len() > MAX_GIT_COMMAND_BYTES {
        return true;
    }
    let Ok(commands) = Lexer::new(text).commands() else {
        return true;
    };
    commands.iter().any(|command| {
        let mut inside = command.substituted.iter();
        inside.any(|text| text_hides(text, named, nesting + 1))
            || command_hides(command, named, nesting)
    })
}

/// Text given to something that runs it: a push, a program named for one, or
/// text that may push unseen.
fn run_text_hides(text: &str, named: bool, nesting: usize) -> bool {
    runs_a_push(text, nesting)
        || text.split_whitespace().next().is_some_and(names)
        || named && text.contains("{}")
        || text_hides(text, named, nesting + 1)
}

fn run_word_hides(word: &Word, named: bool, nesting: usize) -> bool {
    match word.literal() {
        Some(text) => run_text_hides(text, named, nesting),
        None => named,
    }
}

fn command_hides(command: &Command, named: bool, nesting: usize) -> bool {
    let words = own_words(&command.words);
    let before = command.words.len() - words.len();
    let settings = command.words.get(..before).unwrap_or_default();
    if settings
        .iter()
        .any(|word| word.expanded && word.text.starts_with("GIT_CONFIG"))
    {
        return true;
    }
    let [program, args @ ..] = words else {
        return false;
    };
    if program.expanded {
        return named;
    }
    let called = name(program);
    if is_git(program) {
        return git_hides(args, named, nesting);
    }
    let data = listed(DATA, called);
    let executed = args.iter().enumerate().any(|(at, word)| {
        let (option, value) = match word.text.split_once('=') {
            Some((option, value)) => (option, Some(value)),
            None => (word.text.as_str(), None),
        };
        let runs = if data {
            option == "--pre"
        } else {
            listed(EXECUTES, option) && !listed(CODE, family(program))
        };
        runs && match value {
            Some(value) => run_text_hides(value, named, nesting),
            None => args
                .get(at + 1)
                .is_some_and(|next| run_word_hides(next, named, nesting)),
        }
    });
    if data || executed {
        return executed;
    }
    match called {
        "alias" => args
            .iter()
            .any(|word| word.expanded || shell_alias(word).is_some()),
        "source" | "." => args
            .first()
            .is_some_and(|file| named && (file.expanded || file.text.starts_with("/dev/"))),
        _ => {
            listed(TEXT, called) && text_program_hides(called, args, command, named, nesting)
                || called.starts_with("-S")
                    && args.iter().any(|w| run_word_hides(w, named, nesting))
                || (0..words.len()).any(|at| {
                    let rest = words.get(at..).unwrap_or_default();
                    program_hides(rest, command, named, nesting)
                })
        }
    }
}

/// `ssh`, `xargs` and the like: their text, and the input they run.
fn text_program_hides(
    called: &str,
    args: &[Word],
    command: &Command,
    named: bool,
    nesting: usize,
) -> bool {
    let adds_words = matches!(called, "xargs" | "parallel");
    let first = args.iter().find(|word| {
        let number = word.text.bytes().all(|b| b.is_ascii_digit());
        !word.text.starts_with('-') && !number
    });
    let runs_input = match first {
        None => true,
        Some(word) => adds_words && word.text == "{}",
    } || adds_words && args.last().is_some_and(is_git)
        || called == "ssh" && args.len() == 1;
    let input = command.input.as_deref();
    first.is_some_and(|word| names(&word.text) && !word.text.contains(' '))
        || args.iter().any(|word| {
            word.expanded && named
                || word
                    .literal()
                    .is_some_and(|text| runs_a_push(text, nesting))
        })
        || runs_input && input.map_or(named, |text| run_text_hides(text, named, nesting))
}

fn family(program: &Word) -> &str {
    name(program).trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
}

/// The program `words` start with, at the start of a command or after a
/// program that may run its arguments.
fn program_hides(words: &[Word], command: &Command, named: bool, nesting: usize) -> bool {
    let [program, args @ ..] = words else {
        return false;
    };
    if program.expanded {
        return false;
    }
    let input = command.input.as_deref();
    match name(program) {
        "git" | "git.exe" => {
            let mut reader = Reader::default();
            reader.command(words, None, &mut Place::default(), nesting);
            !reader.found.is_empty() || git_hides(args, named, nesting)
        }
        "eval" => run_word_hides(&joined(args), named, nesting),
        shell if listed(SHELLS, shell) => match shell_runs(args) {
            Runs::Text(text) => run_word_hides(&text, named, nesting),
            Runs::Input => input.map_or(named, |text| run_text_hides(text, named, nesting)),
            Runs::File(file) => named && (file.expanded || file.text.starts_with("/dev/")),
        },
        _ if listed(CODE, family(program)) => match family(program) {
            "sed" | "awk" | "gawk" => named && script_hides(family(program), args),
            language => code_hides(language, args, command, named),
        },
        _ => false,
    }
}

/// `git ARGS`, other than a push the reader sees.
fn git_hides(args: &[Word], named: bool, nesting: usize) -> bool {
    let mut words = args.iter();
    let subcommand = loop {
        let Some(word) = words.next() else {
            return false;
        };
        let text = word.text.as_str();
        let setting = match text {
            "-c" | "--config-env" => words.next(),
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" => {
                words.next();
                None
            }
            _ if text.starts_with("--config-env=") => Some(word),
            _ if text.starts_with('-') => None,
            _ => break word,
        };
        if let Some(setting) = setting {
            let text = setting.text.trim_start_matches("--config-env=");
            let (key, value) = text.split_once('=').unwrap_or((text, ""));
            let key = key.to_ascii_lowercase();
            let unknown = setting.expanded || word.text.starts_with("--config-env");
            if key.starts_with("alias.")
                || has_word(value, "push")
                || unknown && !key.starts_with("user.") && (named || !key.contains('.'))
            {
                return true;
            }
        }
    };
    let args = words.as_slice();
    let given = |step: &Word| step.expanded || run_text_hides(&step.text, named, nesting);
    match subcommand.text.as_str() {
        _ if subcommand.expanded => true,
        "config" => {
            let is_alias = |word: &Word| word.text.to_ascii_lowercase().starts_with("alias.");
            let values = args.iter().skip_while(|word| !is_alias(word)).skip(1);
            values.into_iter().any(|word| {
                let value = unquoted(&word.text);
                word.expanded || value.starts_with('!') || has_word(&value, "push")
            })
        }
        "submodule" | "bisect" => args
            .iter()
            .position(|word| matches!(word.text.as_str(), "foreach" | "run"))
            .and_then(|at| args.get(at + 1..))
            .is_some_and(|step| !step.is_empty() && given(&joined(step))),
        called if listed(RUNNERS, called) => args.iter().enumerate().any(|(at, word)| {
            let runs = |option: &str| listed(EXECUTES, option) || option.ends_with("-filter");
            match word.text.split_once('=') {
                Some((option, value)) if runs(option) => {
                    word.expanded || run_text_hides(value, named, nesting)
                }
                _ if runs(&word.text) => args.get(at + 1).is_some_and(given),
                _ => word.expanded && word.text.starts_with("-x"),
            }
        }),
        _ => false,
    }
}

/// `sed` or `awk`: a script that can run a command, in a line that names a
/// push. Reading or changing a file named for one is not enough.
fn script_hides(language: &str, args: &[Word]) -> bool {
    let sed = language == "sed";
    let runs = |script: &Word| {
        let text = script.text.as_str();
        script.expanded
            || if sed {
                sed_runs(text)
            } else {
                let text = text.replace("||", "");
                text.contains(['|']) || text.contains("system") || text.contains("getline")
            }
    };
    let mut given = false;
    let mut words = args
        .iter()
        .filter(|word| word.expanded || !word.text.is_empty());
    while let Some(word) = words.next() {
        let text = word.text.as_str();
        let option = text.starts_with('-');
        if option && text.ends_with('f') {
            return words
                .next()
                .is_some_and(|file| file.expanded || names(&file.text));
        }
        if option && sed && text.ends_with('e') {
            given = true;
            if words.next().is_some_and(runs) {
                return true;
            }
        } else if option && !sed && matches!(text, "-v" | "-F") {
            words.next();
        } else if let Some((_, script)) = text.split_once("--expression=") {
            given = true;
            if script.contains('e') {
                return true;
            }
        } else if !option {
            return !given && runs(word);
        }
    }
    false
}

/// Whether a `sed` script has the `e` command or `s///e`.
fn sed_runs(script: &str) -> bool {
    script.split([';', '\n', '{', '}']).any(|part| {
        let address = |c: char| c.is_ascii_digit() || " ,$!~+".contains(c);
        let part = part.trim_start_matches(address);
        let substitutes = part.starts_with('s');
        let mark = part.chars().nth(1).filter(|_| substitutes).unwrap_or('/');
        let after = part.rsplit_once(mark).map(|(_, after)| after);
        let after = after.unwrap_or_default().trim_start_matches(address);
        part.starts_with('e') || after.starts_with('e') || substitutes && after.contains('e')
    })
}

/// Code of another language, given as an argument or as input, that names a
/// push. Python that can start no program is data.
fn code_hides(language: &str, args: &[Word], command: &Command, named: bool) -> bool {
    let python = language == "python";
    let gives_code = |word: &Word| {
        let text = word.text.as_str();
        let short = text.strip_prefix(['-', '+']);
        let short = short.filter(|text| !text.starts_with('-'));
        let letters = if python { "c" } else { "ceErRpB" };
        short.is_some_and(|text| text.contains(|c| letters.contains(c)))
            || !python && (text.starts_with("--eval") || text.starts_with("--print"))
    };
    let at = match language {
        "pwsh" | "powershell" => Some(0),
        "deno" | "bun" => args
            .iter()
            .position(|word| gives_code(word) || matches!(name(word), "eval" | "exec")),
        _ => args.iter().position(gives_code),
    };
    let harmless = |code: &str| {
        let words = "import exec eval compile breakpoint globals locals vars getattr";
        python && !code.contains("__") && !words.split(' ').any(|word| has_word(code, word))
    };
    if let Some(at) = at {
        let code = joined(args.get(at..).unwrap_or_default());
        return if code.expanded {
            named
        } else {
            names(&code.text) && !harmless(&code.text)
        };
    }
    let file = args.iter().find(|word| word.text != "-");
    match (file, command.input.as_deref()) {
        (Some(file), _) => named && file.expanded,
        (None, Some(code)) if !command.input_expands => names(code) && !harmless(code),
        (None, _) => named,
    }
}
