//! The `langspan` command's option parsing. The help is its table: see
//! [`crate::help::entries`].

use crate::help::{Entry, entries};
use std::{collections::BTreeMap, path::PathBuf};

const EVERY_COMMAND: [&str; 1] = ["--state-dir"];
pub(crate) const UNKNOWN_COMMAND: &str = "unknown or incomplete command; run `langspan --help`";

pub(crate) struct ParsedOptions {
    pub(crate) args: Vec<String>,
    /// Everything after a literal `--`: a check's command line.
    pub(crate) command: Vec<String>,
    pub(crate) options: BTreeMap<String, String>,
    pub(crate) json: bool,
    pub(crate) apply: bool,
}

/// A hook's words without each option `hook` does not take and the word
/// after it: a setup of another version may have written it, and an error
/// here would end every event unprotected. `doctor` names it.
pub(crate) fn without_unknown(mut input: Vec<String>) -> Vec<String> {
    let entries = entries();
    let hook = entries
        .iter()
        .find(|entry| entry.words.first() == Some(&"hook"));
    let takes =
        |name: &str| EVERY_COMMAND.contains(&name) || hook.is_some_and(|entry| entry.takes(name));
    let mut keep = true;
    input.retain(|word| {
        keep = takes(word) || keep && !word.starts_with("--");
        keep
    });
    input
}

/// Refuses an option that no form of the command `words` name takes together
/// with the others given.
fn refuse(
    entries: &[Entry],
    words: &[&str],
    options: &BTreeMap<String, String>,
) -> Result<(), langspan::Error> {
    let given =
        || (options.keys().map(String::as_str)).filter(|name| !EVERY_COMMAND.contains(name));
    let refused_by = |form: &Entry| given().filter(|name| !form.takes(name)).collect::<Vec<_>>();
    let is_other_form = |form: &Entry| {
        let mut needed = form
            .options
            .iter()
            .filter(|option| option.required && !option.value);
        needed.any(|option| !options.contains_key(option.name))
    };
    let named = || entries.iter().filter(|entry| entry.names(words));
    let longest = named().map(|entry| entry.words.len()).max();
    let refused = named()
        .filter(|entry| Some(entry.words.len()) == longest)
        .map(|form| (is_other_form(form), refused_by(form)))
        .min_by_key(|(other, refused)| (*other, refused.len()));
    match &refused {
        None if given().next().is_some() => Err(UNKNOWN_COMMAND.into()),
        Some((_, refused)) if let Some(name) = refused.first() => {
            Err(format!("option {name} is not valid for this command").into())
        }
        _ => Ok(()),
    }
}

pub(crate) fn parse_options(input: Vec<String>) -> Result<ParsedOptions, langspan::Error> {
    let entries = entries();
    let (mut args, mut command) = (Vec::new(), Vec::new());
    let mut options: BTreeMap<String, String> = BTreeMap::new();
    let mut json = false;
    let mut input = input.into_iter();
    while let Some(arg) = input.next() {
        if arg == "--" {
            command = input.by_ref().collect();
        } else if arg == "--json" {
            json = true;
        } else if !arg.starts_with('-') {
            args.push(arg);
        } else {
            let name = if arg == "-m" { "--message" } else { &arg };
            let known = entries.iter().flat_map(|entry| &entry.options);
            let known: Vec<_> = known.filter(|option| option.name == name).collect();
            let everywhere = EVERY_COMMAND.contains(&name);
            if known.is_empty() && !everywhere {
                return Err(format!(
                    "unknown option {arg}; use -- before a filename beginning with '-' "
                )
                .into());
            }
            let value = if everywhere || known.iter().any(|option| option.value) {
                input
                    .next()
                    .ok_or_else(|| format!("{name} needs a value"))?
            } else {
                String::new()
            };
            match options.get_mut(name) {
                None => {
                    options.insert(name.to_owned(), value);
                }
                Some(earlier) if known.iter().any(|option| option.repeats) => {
                    earlier.push_str(if name == "--message" { "\n\n" } else { "\n" });
                    earlier.push_str(&value);
                }
                Some(_) => return Err(format!("duplicate option {name}").into()),
            }
        }
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    refuse(&entries, &words, &options)?;
    args.extend(command.iter().cloned());
    let apply = options.remove("--apply").is_some();
    Ok(ParsedOptions {
        args,
        command,
        options,
        json,
        apply,
    })
}
pub(crate) fn number(
    options: &mut BTreeMap<String, String>,
    name: &str,
    default: u64,
) -> Result<u64, langspan::Error> {
    match options.remove(name) {
        None => Ok(default),
        Some(value) => value
            .parse()
            .map_err(|_| format!("{name} must be an integer").into()),
    }
}

pub(crate) fn state_dir(
    options: &mut BTreeMap<String, String>,
) -> Result<PathBuf, langspan::Error> {
    state_dir_from(options.remove("--state-dir"), |name| std::env::var_os(name))
}

fn state_dir_from(
    option: Option<String>,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<PathBuf, langspan::Error> {
    option
        .map(PathBuf::from)
        .or_else(|| {
            env("LANGSPAN_STATE_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| langspan::install::default_state_dir_from(&env))
        .ok_or_else(|| "choose --state-dir; no state directory environment is available".into())
}

#[cfg(test)]
mod option_tests {
    use std::{ffi::OsString, path::PathBuf};

    fn parsed(input: &[&str]) -> std::collections::BTreeMap<String, String> {
        super::parse_options(input.iter().map(|s| s.to_string()).collect())
            .unwrap()
            .options
    }

    #[test]
    fn every_option_the_help_shows_is_read_by_the_code() {
        fn product(folder: &std::path::Path, code: &mut String) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    product(&path, code);
                } else if !path.ends_with("cli/help.rs") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    code.push_str(text.split("#[cfg(test)]\nmod ").next().unwrap());
                }
            }
        }
        let mut code = String::new();
        product(
            concat!(env!("CARGO_MANIFEST_DIR"), "/src").as_ref(),
            &mut code,
        );
        for option in crate::help::entries()
            .iter()
            .flat_map(|entry| &entry.options)
        {
            let name = option.name;
            assert!(
                code.contains(&format!("\"{name}\"")),
                "nothing reads {name}"
            );
        }
    }

    #[test]
    fn a_commit_message_joins_its_paragraphs_in_order() {
        let options = parsed(&["commit", "--mine", "-m", "A", "--message", "B"]);
        assert_eq!(options["--message"], "A\n\nB");
    }

    #[test]
    fn duplicate_session_keeps_its_error() {
        let args = ["commit", "--mine", "--session", "one", "--session", "two"];
        let error = super::parse_options(args.into_iter().map(String::from).collect())
            .err()
            .expect("duplicate --session must fail");
        assert_eq!(error.to_string(), "duplicate option --session");
    }

    #[test]
    fn a_repeated_path_is_refused_as_a_duplicate() {
        let args = ["recall", "w", "x", "--path", "one", "--path", "two"];
        let error = super::parse_options(args.into_iter().map(String::from).collect())
            .err()
            .expect("duplicate --path must fail");
        assert_eq!(error.to_string(), "duplicate option --path");
    }

    #[test]
    fn state_dir_falls_back_through_options_and_environment() {
        fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            }
        }
        assert_eq!(
            super::state_dir_from(Some("/opt/s".into()), lookup(&[("HOME", "/h")])).unwrap(),
            PathBuf::from("/opt/s")
        );
        assert_eq!(
            super::state_dir_from(None, lookup(&[("HOME", "/h")])).unwrap(),
            PathBuf::from("/h").join(".local/state/langspan")
        );
        assert!(super::state_dir_from(None, lookup(&[])).is_err());
        let named_env = [
            ("HOME", "/h"),
            ("LANGSPAN_STATE_DIR", "/named"),
            ("XDG_STATE_HOME", "/x"),
        ];
        for named in ["/h/.local/state/langspan", "/x/langspan", "/opt/s"] {
            for env in [&named_env[..2], &named_env[..]] {
                assert_eq!(
                    super::state_dir_from(Some(named.into()), lookup(env)).unwrap(),
                    PathBuf::from(named)
                );
            }
        }
        assert_eq!(
            super::state_dir_from(None, lookup(&named_env)).unwrap(),
            PathBuf::from("/named")
        );
    }

    fn refusal(input: &[&str]) -> Option<String> {
        super::parse_options(input.iter().map(|s| s.to_string()).collect())
            .err()
            .map(|error| error.to_string())
    }

    /// The help is the table: each form it shows parses with each of its
    /// options, and with no option it does not show.
    #[test]
    fn each_command_takes_the_options_its_help_shows_and_no_other() {
        let entries = crate::help::entries();
        let mut kinds = std::collections::BTreeMap::new();
        for option in entries.iter().flat_map(|entry| &entry.options) {
            let first = *kinds.entry(option.name).or_insert(option.value);
            assert_eq!(
                first, option.value,
                "{} is both a switch and not",
                option.name
            );
        }
        assert!(
            entries.len() > 40 && kinds.len() > 40,
            "{} {}",
            entries.len(),
            kinds.len()
        );
        for entry in &entries {
            let form = |more: Option<&crate::help::Opt>| {
                let mut line: Vec<&str> = (entry.words.iter())
                    .filter_map(|word| word.split('|').next())
                    .collect();
                let needed = entry.options.iter().filter(|option| option.required);
                let more = more.filter(|more| needed.clone().all(|had| had.name != more.name));
                for option in needed.chain(more) {
                    line.push(option.name);
                    line.extend(option.value.then_some("1"));
                }
                line
            };
            for option in &entry.options {
                let line = form(Some(option));
                assert_eq!(refusal(&line), None, "{line:?}");
            }
            let words = form(None);
            let same = |other: &&crate::help::Entry| other.words == entry.words;
            for (name, value) in &kinds {
                if entries.iter().filter(same).any(|other| other.takes(name)) || *name == "--json" {
                    continue;
                }
                let mut line = words.clone();
                line.push(name);
                line.extend(value.then_some("1"));
                let expected = format!("option {name} is not valid for this command");
                assert_eq!(refusal(&line), Some(expected), "{line:?}");
            }
        }
    }

    #[test]
    fn an_option_of_another_form_of_the_command_is_refused() {
        for (line, name) in [
            (&["status", "--after", "x"][..], "--after"),
            (&["status", "--mine", "--after", "x"], "--after"),
            (
                &["commit", "--shared", "-m", "x", "--adopt", "s"],
                "--adopt",
            ),
            (&["check", "run", "w", "--name", "n", "--mine"], "--mine"),
            (&["setup", "repository", "--hosts", "codex"], "--hosts"),
            (&["line", "off", "--root", "/other"], "--root"),
            (
                &["check", "run", "w", "--name", "n", "--request-id", "r"],
                "--request-id",
            ),
            (&["land", "HEAD", "--request-id", "r"], "--request-id"),
            (
                &["commit", "--mine", "-m", "x", "--request-id", "r"],
                "--request-id",
            ),
        ] {
            let expected = format!("option {name} is not valid for this command");
            assert_eq!(refusal(line), Some(expected), "{line:?}");
        }
        let unknown = refusal(&["recal", "w", "--limit", "5"]);
        assert_eq!(unknown.as_deref(), Some(super::UNKNOWN_COMMAND));
        let unknown = refusal(&["status", "--bogus"]).unwrap();
        assert!(unknown.starts_with("unknown option --bogus"), "{unknown}");
        assert_eq!(refusal(&["status", "--", "--bogus"]), None);
        let twice = refusal(&["remember", "w", "x", "--symbol", "a", "--symbol", "b"]);
        assert_eq!(twice.as_deref(), Some("duplicate option --symbol"));
        let tags = parsed(&["remember", "w", "x", "--tag", "a", "--tag", "b"]);
        assert_eq!(tags["--tag"], "a\nb");
    }
}

#[cfg(test)]
#[path = "../../tests/properties/hosts_cli.rs"]
mod properties;
