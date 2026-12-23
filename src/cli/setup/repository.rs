//! Configure gated landings only when the owner supplies a repository and a gate.
#[path = "repo_create.rs"]
mod create;
#[path = "repo_inspect.rs"]
mod inspect;

use super::brand::{heading, literal};
use crate::{Error, checks::landing::gate};
use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::Path;
use std::time::{Duration, Instant};

const POLICY: &str = ".langspan/land.json";
const SCRIPT: &str = "scripts/land-gate.sh";
const NO_REMOTE: &str = "Landing needs a Git remote and at least one commit. Everything else works without them. Add them, then run this again.";
const JSON_HINT: &str =
    r#"For spaces or special characters, use a JSON list such as ["make","check all"]."#;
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

/// A checkout without a landing policy: its remotes, the one to use and the
/// integration branch it suggests.
struct Choice {
    remotes: Vec<String>,
    remote: String,
    candidate: Option<(String, String)>,
}

/// Shows what the checkout has; `None` once it says why there is nothing to
/// choose.
fn survey(root: &Path) -> Result<Option<Choice>, Error> {
    if !crate::git::identity(root, inspect::deadline()).is_ok_and(|id| id.root == root) {
        return Ok(None);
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
        existing(root, &policy, "committed .langspan/land.json")?;
        return Ok(None);
    }
    if let Some(bytes) = crate::fs::settings_file::read_bytes(&root.join(POLICY))? {
        existing(
            root,
            &gate::parse(&bytes)?,
            "working copy of .langspan/land.json",
        )?;
        println!("Landings use the committed policy on the integration branch.");
        return Ok(None);
    }
    if inspect::in_index(root)? {
        println!("Git already tracks {POLICY}. Review the working copy with git status.");
        return Ok(None);
    }
    let remotes = if inspect::has_commits(root)? {
        inspect::remotes(root)?
    } else {
        Vec::new()
    };
    let default_remote = remotes
        .iter()
        .find(|name| *name == "origin")
        .or_else(|| remotes.first());
    let Some(remote) = default_remote.cloned() else {
        println!("{NO_REMOTE}");
        return Ok(None);
    };
    if let Some(default) = inspect::remote_head(root, &remote)?
        && has_policy(root, &format!("refs/remotes/{remote}/{default}"))?
    {
        return Ok(None);
    }
    let candidate = inspect::suggestion(root, &remote)?;
    if let Some((_, revision)) = &candidate
        && has_policy(root, revision)?
    {
        return Ok(None);
    }
    println!("  Remote         {} (Git remote)", literal(&remote));
    release(root, &remote)?;
    Ok(Some(Choice {
        remotes,
        remote,
        candidate,
    }))
}

/// Shows the policy `revision` holds, if any.
fn has_policy(root: &Path, revision: &str) -> Result<bool, Error> {
    let Some(policy) = inspect::policy_at(root, revision)? else {
        return Ok(false);
    };
    existing(root, &policy, &format!("{revision}:{POLICY}"))?;
    Ok(true)
}

fn show_policy(config: &gate::Config) -> Result<(), Error> {
    println!("  Create         {POLICY}");
    println!(
        "  Integration    {}/{}",
        literal(&config.remote),
        literal(&config.onto)
    );
    println!("  Landing check  {}", literal(check_text(&config.gate)?));
    quarantine_line(config);
    println!("  Auto-promote   Off");
    Ok(())
}

fn write_policy(root: &Path, bytes: &[u8], config: &gate::Config) -> Result<(), Error> {
    create::policy(root, bytes).map_err(|error| format!("Could not create {POLICY}. {error}"))?;
    let onto = literal(&config.onto);
    if config.quarantine.is_none() {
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
    Ok(())
}

/// Shows the workspace and the policy it found or was given, and writes them
/// after `--yes` or one yes on a terminal.
fn propose(state: &Path, root: &Path, answers: &mut BTreeMap<String, String>) -> Result<(), Error> {
    let yes = answers.remove("--yes").is_some();
    let quarantine = answers.remove("--quarantine").is_some();
    let release_branch = answers.remove("--release-branch").is_some();
    let named = ["--remote", "--onto", "--check"].map(|name| answers.remove(name));
    crate::cli::options::no_unused_options(answers)?;
    workspace(state, root, yes)?;
    let Some(choice) = survey(root)? else {
        return Ok(());
    };
    let [remote, onto, check] = named;
    let remote = remote.unwrap_or_else(|| choice.remote.clone());
    if !choice.remotes.contains(&remote) {
        return Err(format!(
            "{} is not a Git remote here. Choose one of: {}.",
            literal(&remote),
            literal(choice.remotes.join(", "))
        )
        .into());
    }
    let mut missing = Vec::new();
    let branch = match onto {
        Some(name) => {
            let revision = inspect::branch(root, &remote, &name)?.ok_or_else(|| {
                format!(
                    "Branch {} exists neither locally nor under {}. Create it, then run this again.",
                    literal(&name),
                    literal(&remote)
                )
            })?;
            Some((name, revision))
        }
        None if remote == choice.remote => choice.candidate,
        None => inspect::suggestion(root, &remote)?,
    };
    if let Some((_, revision)) = &branch
        && has_policy(root, revision)?
    {
        return Ok(());
    }
    if branch.is_none() {
        missing.push("--onto BRANCH, the branch checked changes land on");
    }
    let gate = match (check, &branch) {
        (Some(line), _) => Some(command(&line).ok_or(JSON_HINT)?),
        (None, Some((_, revision))) if inspect::regular_blob(root, revision, SCRIPT)? => {
            Some(vec!["sh".into(), SCRIPT.into()])
        }
        _ => None,
    };
    if gate.is_none() {
        if let Some((branch, revision)) = &branch {
            println!(
                "  Integration    {} ({})",
                literal(branch),
                literal(revision)
            );
        }
        missing.push("--check COMMAND, the command that checks a change, such as \"make check\"");
    }
    let (Some((onto, _)), Some(gate)) = (branch, gate) else {
        let missing = missing.join("; ");
        if yes {
            return Err(format!("No landing policy was written. Add {missing}.").into());
        }
        println!("Nothing was changed. To set up landing, add {missing}.");
        return Ok(());
    };
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let releases = inspect::remote_head(root, &remote)?.as_deref() == Some(onto.as_str());
    if releases {
        println!(
            "Landing on {} sends checked changes directly to the release branch.",
            literal(&onto)
        );
        if yes && !release_branch {
            return Err("No landing policy was written. To land on the release branch, add --release-branch; otherwise name another branch with --onto.".into());
        }
        if !yes
            && terminal
            && !release_branch
            && !crate::cli::confirmed("Use the release branch for landings? [y/N] ", false)?
        {
            println!("Nothing was changed. Name another branch with --onto BRANCH.");
            return Ok(());
        }
    }
    let bytes = policy_bytes(&onto, &remote, &gate, quarantine)?;
    let config = gate::parse(&bytes)?;
    show_policy(&config)?;
    if yes || (terminal && crate::cli::confirmed("Create this landing policy? [y/N] ", false)?) {
        return write_policy(root, &bytes, &config);
    }
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    println!(
        "Nothing was changed. To write this, run: langspan setup repository --remote {} --onto {} --check {}{}{} --yes",
        quoted(&remote),
        quoted(&onto),
        quoted(&check_text(&gate)?),
        if quarantine { " --quarantine" } else { "" },
        if releases { " --release-branch" } else { "" }
    );
    Ok(())
}

/// Shows this checkout's workspace, and registers it when `register`.
fn workspace(state: &Path, root: &Path, register: bool) -> Result<(), Error> {
    let config = crate::hook_workspace::resolve_swarm_workspace_at(state, root)?;
    let id = literal(&config.workspace_id);
    if !register {
        println!("  Workspace      {id} (registered with --yes, or by the first agent session)");
        return Ok(());
    }
    super::start_for(None, state, Instant::now() + Duration::from_secs(5));
    let root = config.root.to_string_lossy().into_owned();
    let command = langspan_core::Command::WorkspaceRegister {
        workspace_id: config.workspace_id.clone(),
        root: root.clone(),
    };
    let request = crate::protocol::Request::new(
        crate::ids::workspace_request_id(&config.workspace_id, &root),
        command,
    );
    match crate::ipc::client::call(state, &request)?.outcome {
        langspan_core::Outcome::Error { code, message } => {
            Err(format!("Workspace {id} was not registered. {code}: {message}").into())
        }
        _ => {
            println!("  Workspace      {id} (registered)");
            Ok(())
        }
    }
}

/// Shows this checkout's landing policy or proposes one, without repeating
/// the tools' setup.
pub fn setup_repository(
    state: &Path,
    options: &mut BTreeMap<String, String>,
) -> Result<u8, crate::Error> {
    let cwd = std::env::current_dir()?;
    let root = crate::git::identity(&cwd, Instant::now() + Duration::from_secs(2))
        .map_err(|error| format!("Run langspan setup repository in a Git checkout. {error}"))?
        .root;
    propose(state, &root, options).map(|()| 0)
}

#[cfg(test)]
#[path = "repo_tests.rs"]
mod tests;
