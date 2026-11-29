//! `langspan land COMMIT...` (issue #725, ADR 0054): put a session's own
//! commits on the repository's integration branch, gated by the check the
//! repository declares once in `.langspan/land.json`.
//!
//! The commits are cherry-picked in the object database onto the newest
//! integration branch (`integrate::pick`), and that chain goes through the
//! same landing as `land --rebase --check-again`: the coordinator's push
//! turn, a fetch once the turn is held, the gate run on exactly the result
//! in a checkout of its own, a fast-forward push that is never forced, and
//! another round when the branch moved. The shared checkout is not touched.
//!
//! The gate is read from the integration branch as fetched, never from the
//! commits being landed, so a commit cannot change the gate it lands under.
//! Its output goes to a log in the state directory, not to the caller.

use super::{Check, Landed, MAX_CHECK_TIMEOUT_S, Target, land};
use crate::integrate::{
    self, Shape,
    pick::{self, Picked},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Where the repository declares its landing gate.
const CONFIG_PATH: &str = ".langspan/land.json";
/// The largest configuration file read.
const CONFIG_LIMIT: usize = 64 * 1024;
const DEFAULT_TIMEOUT_S: u64 = 1800;
/// Bounds on the gate command: words, and bytes in each.
const MAX_WORDS: usize = 64;
const MAX_WORD_BYTES: usize = 4096;
/// Reading the configuration, fetching and replaying, before the turn.
const BUDGET: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    onto: String,
    remote: Option<String>,
    gate: Vec<String>,
    timeout_s: Option<u64>,
}

/// A repository's landing gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Config {
    /// The integration branch commits land on.
    pub onto: String,
    pub remote: String,
    /// The command run on the result, without a shell.
    pub gate: Vec<String>,
    pub timeout_s: u64,
}

/// Parse and bound `.langspan/land.json`. Anything unknown is refused, so a
/// misspelt key cannot leave a gate out unnoticed.
pub(crate) fn parse(bytes: &[u8]) -> Result<Config, crate::Error> {
    let bad = |why: String| format!("{CONFIG_PATH} {why}");
    let file: File =
        serde_json::from_slice(bytes).map_err(|e| bad(format!("is not valid: {e}")))?;
    if file.version != 1 {
        return Err(bad(format!(
            "has version {}; this LangSpan reads version 1",
            file.version
        ))
        .into());
    }
    let remote = file.remote.unwrap_or_else(|| "origin".into());
    integrate::revision(&file.onto).map_err(|e| bad(format!("names onto {e}")))?;
    integrate::revision(&remote).map_err(|e| bad(format!("names remote {e}")))?;
    if file.gate.first().is_none_or(String::is_empty) {
        return Err(bad("has no gate: give the command to run, as a list of words".into()).into());
    }
    if file.gate.len() > MAX_WORDS
        || file
            .gate
            .iter()
            .any(|word| word.len() > MAX_WORD_BYTES || word.contains('\0'))
    {
        return Err(bad(format!(
            "has a gate of more than {MAX_WORDS} words, a word over {MAX_WORD_BYTES} bytes or a NUL byte"
        ))
        .into());
    }
    let timeout_s = file.timeout_s.unwrap_or(DEFAULT_TIMEOUT_S);
    if !(1..=MAX_CHECK_TIMEOUT_S).contains(&timeout_s) {
        return Err(bad(format!(
            "has timeout_s {timeout_s}; give 1 to {MAX_CHECK_TIMEOUT_S}"
        ))
        .into());
    }
    Ok(Config {
        onto: file.onto,
        remote,
        gate: file.gate,
        timeout_s,
    })
}

/// The configuration as committed at `revision`.
fn read(root: &Path, revision: &str, deadline: Instant) -> Result<Config, crate::Error> {
    let spec = format!("{revision}:{CONFIG_PATH}");
    let (status, bytes) = crate::git::run_with_env(
        root,
        &["cat-file", "blob", &spec],
        &[],
        deadline,
        CONFIG_LIMIT,
    )?;
    if !status.success() {
        return Err(format!(
            "{revision} has no {CONFIG_PATH}, which names the integration branch and its gate (ADR 0054); nothing was landed"
        )
        .into());
    }
    parse(&bytes)
}

/// A gated landing's result, with what it ran.
#[derive(Debug, Clone, Serialize)]
pub struct GatedLanding {
    pub config: Config,
    /// How many of the named commits have a change the branch lacks.
    pub commits: usize,
    /// The gate's output from its last run.
    pub log: PathBuf,
    pub landing: Landed,
}

/// Land `commits`, oldest first, from the checkout at `root`.
pub fn land_commits(
    state_dir: &Path,
    root: &Path,
    request_id: &str,
    commits: &[String],
    session_id: Option<&str>,
    wait_s: u64,
) -> Result<GatedLanding, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    if commits.is_empty() {
        return Err(
            "name the commits to land, oldest first: the ones `langspan commit --mine` printed"
                .into(),
        );
    }
    // Fail closed: without the coordinator there is no push turn.
    let (state, _) = crate::client::status_from(state_dir, &["workspaces"]).map_err(|e| {
        format!("no landing without the coordinator, which holds the push turn: {e}")
    })?;
    let top = crate::git::output(root, &["rev-parse", "--show-toplevel"], deadline, 4096)?;
    let root = std::fs::canonicalize(String::from_utf8_lossy(&top).trim())?;
    let workspace_id = state
        .workspaces
        .values()
        .find(|workspace| std::fs::canonicalize(&workspace.root).ok().as_ref() == Some(&root))
        .map(|workspace| workspace.workspace_id.clone())
        .ok_or_else(|| {
            format!(
                "{} is not a registered workspace; run from the checkout's top, or add it with `langspan workspace add`",
                root.display()
            )
        })?;
    let picks = pick::picks(&root, commits, deadline)?;
    let local = read(&root, "HEAD", deadline)?;
    let base = integrate::remote_tip(&root, &local.remote, &local.onto, deadline)?;
    let config = read(&root, &base, deadline)?;
    let log = state_dir.join(format!("land-gate-{workspace_id}.log"));
    let done = |commits, landing| GatedLanding {
        config: config.clone(),
        commits,
        log: log.clone(),
        landing,
    };
    let (chain, count) = match pick::pick_onto(&root, &base, &picks, deadline)? {
        Picked::Tip { tip, .. } if tip == base => {
            return Ok(done(
                0,
                Landed::NothingToLand {
                    target_oid: base,
                    attempts: Vec::new(),
                },
            ));
        }
        Picked::Tip { tip, count } => (tip, count),
        Picked::Conflict {
            commit,
            paths,
            files,
        } => {
            return Ok(done(
                0,
                Landed::NotCombinable {
                    target_oid: base,
                    branch: commit.clone(),
                    commit: Some(commit),
                    paths,
                    conflicts: files,
                    attempts: Vec::new(),
                },
            ));
        }
    };
    let target = Target {
        workspace_id,
        remote: local.remote.clone(),
        onto: local.onto.clone(),
        name: "land-gate".into(),
        branches: vec![chain],
        shape: Shape {
            rebase: true,
            adapt_renames: false,
        },
    };
    let check = Check {
        argv: config.gate.clone(),
        timeout_s: config.timeout_s,
        symbols: false,
        log: Some(log.clone()),
    };
    let landing = land(
        state_dir,
        request_id,
        &target,
        true,
        Some(&check),
        session_id,
        wait_s,
    )?;
    Ok(done(count, landing))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> String {
        parse(text.as_bytes()).unwrap_err().to_string()
    }

    #[test]
    fn a_full_configuration_is_read_with_its_defaults() {
        let config = parse(br#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"]}"#);
        assert_eq!(
            config.unwrap(),
            Config {
                onto: "trunk".into(),
                remote: "origin".into(),
                gate: vec!["sh".into(), "gate.sh".into()],
                timeout_s: DEFAULT_TIMEOUT_S,
            }
        );
        let config = parse(
            br#"{"version": 1, "onto": "main", "remote": "up", "gate": ["make"], "timeout_s": 60}"#,
        )
        .unwrap();
        assert_eq!((config.remote.as_str(), config.timeout_s), ("up", 60));
    }

    #[test]
    fn an_unknown_key_another_version_or_no_gate_is_refused() {
        // A misspelt "gate" must not land everything ungated.
        assert!(
            error(r#"{"version": 1, "onto": "trunk", "gates": ["make"]}"#)
                .contains("unknown field")
        );
        assert!(
            error(r#"{"version": 2, "onto": "trunk", "gate": ["make"]}"#).contains("version 2")
        );
        assert!(error(r#"{"version": 1, "onto": "trunk", "gate": []}"#).contains("has no gate"));
        assert!(error(r#"{"version": 1, "onto": "trunk", "gate": [""]}"#).contains("has no gate"));
        assert!(error(r#"{"version": 1, "onto": "trunk"}"#).contains("missing field"));
        assert!(error("not json").contains("is not valid"));
    }

    #[test]
    fn names_that_git_could_read_as_options_and_unbounded_gates_are_refused() {
        for (onto, remote) in [
            ("-x", "origin"),
            ("trunk", "--upload-pack=x"),
            ("a..b", "o"),
        ] {
            let text = format!(
                r#"{{"version": 1, "onto": "{onto}", "remote": "{remote}", "gate": ["make"]}}"#
            );
            assert!(
                error(&text).contains("not a plain branch"),
                "{onto} {remote}"
            );
        }
        let long = format!(r#"["{}"]"#, "x".repeat(MAX_WORD_BYTES + 1));
        let many = serde_json::to_string(&vec!["x"; MAX_WORDS + 1]).unwrap();
        for gate in [long, many, r#"["a\u0000b"]"#.into()] {
            let text = format!(r#"{{"version": 1, "onto": "trunk", "gate": {gate}}}"#);
            assert!(error(&text).contains("more than"), "{gate}");
        }
        for timeout in [0, MAX_CHECK_TIMEOUT_S + 1] {
            let text = format!(
                r#"{{"version": 1, "onto": "t", "gate": ["make"], "timeout_s": {timeout}}}"#
            );
            assert!(error(&text).contains("timeout_s"), "{timeout}");
        }
    }
}
