//! Configure gated landings only when the owner supplies a repository and a gate.
#[path = "repo_create.rs"]
mod create;
#[path = "repo_inspect.rs"]
mod inspect;

use super::brand::{heading, literal};
use crate::{Error, checks::landing::gate};
use std::io::{BufRead, Read, Write};
use std::path::Path;

const POLICY: &str = ".langspan/land.json";
const SCRIPT: &str = "scripts/land-gate.sh";
const QUARANTINE: &str = ".langspan/quarantine.json";

fn policy_bytes(
    onto: &str,
    remote: &str,
    gate: &[String],
    quarantine: bool,
) -> Result<Vec<u8>, Error> {
    let mut policy = serde_json::json!({"version":1,"onto":onto,"remote":remote,"gate":gate});
    if quarantine {
        policy["quarantine"] = QUARANTINE.into();
    }
    crate::install::json_bytes(&policy)
}

fn choose_quarantine() -> Result<bool, Error> {
    println!("A quarantine lets landings continue while a listed flaky test fails.");
    println!(
        "Each entry names the test, an open issue for its fix and a last day at most 14 days ahead."
    );
    yes(&format!("Add an empty quarantine at {QUARANTINE}? [y/N] "))
}

fn input(prompt: &str, limit: usize) -> Result<String, Error> {
    print!("{}", literal(prompt));
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .take(limit as u64)
        .read_line(&mut line)?;
    if line.len() == limit || !line.ends_with('\n') {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(line.trim().to_owned())
}

fn yes(prompt: &str) -> Result<bool, Error> {
    let answer = input(prompt, 32)?;
    Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

fn release(root: &Path, remote: &str) -> Result<(), Error> {
    let head = inspect::remote_head(root, remote)?;
    let remote = literal(remote);
    match head {
        Some(name) => {
            let name = literal(name);
            println!("  Release        {name} (Git host default cached at {remote}/HEAD)")
        }
        None => println!("  Release        Git host default unknown ({remote}/HEAD is unset)"),
    }
    println!("To change the release branch, set the default branch on your Git host.");
    Ok(())
}

fn existing(root: &Path, config: &gate::Config, source: &str) -> Result<(), Error> {
    println!("  Remote         {}", literal(&config.remote));
    println!(
        "  Integration    {} ({})",
        literal(&config.onto),
        literal(source)
    );
    release(root, &config.remote)?;
    println!("  Landing check  {}", literal(check_text(&config.gate)?));
    quarantine_line(config);
    println!("This repository already has a landing policy.");
    if config.quarantine.is_none() {
        println!(
            r#"To let landings continue while a listed flaky test fails, add "quarantine": "{QUARANTINE}" to {POLICY} and commit {QUARANTINE} containing:"#
        );
        println!(r#"  {{"version": 1, "tests": []}}"#);
    }
    Ok(())
}

fn quarantine_line(config: &gate::Config) {
    match &config.quarantine {
        Some(path) => println!("  Quarantine     {}", literal(path)),
        None => println!("  Quarantine     Off"),
    }
}

fn plain_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-./:@=+,%".contains(&c))
}

fn command(line: &str) -> Option<Vec<String>> {
    let words: Vec<String> = if line.starts_with('[') {
        serde_json::from_str(line).ok()?
    } else {
        let words: Vec<_> = line.split_ascii_whitespace().collect();
        if !words.iter().all(|word| plain_word(word)) {
            return None;
        }
        words.into_iter().map(str::to_owned).collect()
    };
    words
        .first()
        .is_some_and(|word| !word.is_empty())
        .then_some(words)
}

fn check_text(words: &[String]) -> Result<String, Error> {
    if words.iter().all(|word| plain_word(word)) {
        Ok(words.join(" "))
    } else {
        Ok(serde_json::to_string(words)?)
    }
}

fn choose_gate(root: &Path, revision: &str) -> Result<Option<Vec<String>>, Error> {
    let tracked = inspect::regular_blob(root, revision, SCRIPT)?;
    let prompt = if tracked {
        println!("  Suggested check   sh {SCRIPT} (tracked on the selected branch)");
        "Landing check [use suggested] or q to skip > "
    } else {
        println!("Enter the command your project uses to check a change, such as make check.");
        "Check command (Enter to skip) > "
    };
    loop {
        let line = input(prompt, 4096)?;
        if line == "q" || (line.is_empty() && !tracked) {
            return Ok(None);
        }
        if line.is_empty() {
            return Ok(Some(vec!["sh".into(), SCRIPT.into()]));
        }
        if let Some(words) = command(&line) {
            return Ok(Some(words));
        }
        println!(
            r#"For spaces or special characters, use a JSON list such as ["make","check all"]."#
        );
    }
}

fn choose_branch(
    root: &Path,
    remote: &str,
    suggested: Option<&str>,
) -> Result<Option<(String, String)>, Error> {
    let prompt = match suggested {
        Some(branch) => format!("Integration branch [{branch}] or q to skip > "),
        None => "Integration branch (name an existing branch or q to skip) > ".to_owned(),
    };
    loop {
        let line = input(&prompt, 256)?;
        if line == "q" {
            return Ok(None);
        }
        let name = if line.is_empty() {
            suggested.unwrap_or("")
        } else {
            &line
        };
        if name.is_empty() {
            return Ok(None);
        }
        if let Some(revision) = inspect::branch(root, remote, name)? {
            return Ok(Some((name.to_owned(), revision)));
        }
        println!(
            "Choose a branch that exists locally or under {}.",
            literal(remote)
        );
    }
}

pub(super) fn offer(root: &Path) -> Result<(), Error> {
    if !crate::git::identity(root, inspect::deadline()).is_ok_and(|id| id.root == root) {
        return Ok(());
    }
    heading("Repository setup");
    println!(
        "Use one shared checkout to coordinate edits, or one worktree per agent to isolate files."
    );
    let dir = root.join(".langspan");
    if let Some(meta) = inspect::metadata(&dir)?
        && !meta.is_dir()
    {
        return Err(".langspan must be a directory in this checkout.".into());
    }
    if let Some(policy) = inspect::policy_at(root, "HEAD")? {
        return existing(root, &policy, "committed .langspan/land.json");
    }
    if let Some(bytes) = crate::fs::settings_file::read_bytes(&root.join(POLICY))? {
        existing(
            root,
            &gate::parse(&bytes)?,
            "working copy of .langspan/land.json",
        )?;
        println!("Landings use the committed policy on the integration branch.");
        return Ok(());
    }
    if inspect::in_index(root)? {
        println!("Git already tracks {POLICY}. Review the working copy with git status.");
        return Ok(());
    }
    let remotes = inspect::remotes(root)?;
    let default_remote = remotes
        .iter()
        .find(|name| *name == "origin")
        .or_else(|| remotes.first());
    let Some(mut remote) = default_remote.cloned() else {
        println!(
            "To configure gated landings, add a Git remote and run setup in this checkout again."
        );
        return Ok(());
    };
    if let Some(default) = inspect::remote_head(root, &remote)? {
        let revision = format!("refs/remotes/{remote}/{default}");
        if let Some(policy) = inspect::policy_at(root, &revision)? {
            return existing(root, &policy, &format!("{revision}:{POLICY}"));
        }
    }
    let mut candidate = inspect::suggestion(root, &remote)?;
    if let Some((_, revision)) = &candidate
        && let Some(policy) = inspect::policy_at(root, revision)?
    {
        return existing(root, &policy, &format!("{revision}:{POLICY}"));
    }
    println!("  Remote         {} (Git remote)", literal(&remote));
    release(root, &remote)?;
    if let Some((branch, revision)) = &candidate {
        println!(
            "  Integration    {} ({})",
            literal(branch),
            literal(revision)
        );
    } else {
        println!("  Integration    Choose an existing branch");
    }
    if !yes("Configure gated landings for this repository? [y/N] ")? {
        return Ok(());
    }
    if remotes.len() > 1 {
        println!("Available Git remotes: {}", literal(remotes.join(", ")));
        let choice = input(&format!("Remote [{remote}] or q to skip > "), 256)?;
        if choice == "q" {
            return Ok(());
        }
        if !choice.is_empty() && choice != remote {
            if !remotes.contains(&choice) {
                return Err("Choose a listed Git remote and run setup again.".into());
            }
            remote = choice;
            release(root, &remote)?;
            candidate = inspect::suggestion(root, &remote)?;
        }
    }
    let Some((onto, revision)) =
        choose_branch(root, &remote, candidate.as_ref().map(|c| c.0.as_str()))?
    else {
        return Ok(());
    };
    if let Some(policy) = inspect::policy_at(root, &revision)? {
        return existing(root, &policy, &format!("{revision}:{POLICY}"));
    }
    if inspect::remote_head(root, &remote)?.as_deref() == Some(onto.as_str()) {
        println!(
            "Landing on {} sends checked changes directly to the release branch.",
            literal(&onto)
        );
        if !yes("Use the release branch for landings? [y/N] ")? {
            return Ok(());
        }
    }
    let Some(argv) = choose_gate(root, &revision)? else {
        return Ok(());
    };
    let quarantine = choose_quarantine()?;
    let bytes = policy_bytes(&onto, &remote, &argv, quarantine)?;
    let config = gate::parse(&bytes)?;
    println!("  Create         {POLICY}");
    println!(
        "  Integration    {}/{}",
        literal(&config.remote),
        literal(&config.onto)
    );
    println!("  Landing check  {}", literal(check_text(&config.gate)?));
    quarantine_line(&config);
    println!("  Auto-promote   Off");
    if yes("Create this landing policy? [y/N] ")? {
        create::policy(root, &bytes)
            .map_err(|error| format!("Could not create {POLICY}. {error}"))?;
        let onto = literal(&config.onto);
        if !quarantine {
            println!("Created {POLICY}. Review and commit it on {onto} to use it.");
        } else if create::quarantine(root)
            .map_err(|error| format!("Created {POLICY}, but not {QUARANTINE}. {error}"))?
        {
            println!("Created {POLICY} and {QUARANTINE}. Review and commit both on {onto}.");
        } else {
            println!(
                "Created {POLICY} and kept the existing {QUARANTINE}; check that it lists version 1 entries before you commit both on {onto}."
            );
        }
    }
    Ok(())
}

/// Review or configure this repository without repeating host setup.
pub fn setup_repository() -> Result<u8, crate::Error> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("Run langspan setup repository in an interactive terminal.".into());
    }
    let cwd = std::env::current_dir()?;
    let root = crate::git::identity(
        &cwd,
        std::time::Instant::now() + std::time::Duration::from_secs(2),
    )
    .map_err(|error| format!("Run langspan setup repository in a Git checkout. {error}"))?
    .root;
    match offer(&root) {
        Err(e) if end_of_input(&e) => Ok(0),
        result => result.map(|()| 0),
    }
}

fn end_of_input(error: &crate::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)
}

#[cfg(test)]
#[path = "repo_tests.rs"]
mod tests;
