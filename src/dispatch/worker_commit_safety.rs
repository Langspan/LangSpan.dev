//! Safe Git environment checks for the unattended Codex worker-commit
//! publisher (ADR 0062, issue #981).
//!
//! Repository-controlled hooks, clean/smudge/process filters, external diff
//! drivers, `core.fsmonitor`, and local signing programs must never execute
//! with the trusted writer's privileges.

use crate::{Error, fs::local, ownership::commit_mine::git_safe};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Instant,
};

const GIT_LIMIT: usize = 64 * 1024;
pub(super) const MANDATORY_HOOKS: [&str; 3] = ["pre-commit", "prepare-commit-msg", "commit-msg"];

#[cfg(unix)]
const NULL_HOOKS_PATH: &str = "/dev/null";
#[cfg(windows)]
const NULL_HOOKS_PATH: &str = "NUL";

/// Builds base safe `-c` Git flags that disable hooks, fsmonitor, external
/// diff drivers, and all configured filter drivers.
pub(super) fn build_safe_prefix(root: &Path, deadline: Instant) -> Result<Vec<String>, Error> {
    let mut prefix = vec![
        "-c".to_owned(),
        format!("core.hooksPath={NULL_HOOKS_PATH}"),
        "-c".to_owned(),
        "core.fsmonitor=false".to_owned(),
        "-c".to_owned(),
        "diff.external=".to_owned(),
    ];
    prefix.extend(crate::git::filter_overrides(root, deadline)?);
    Ok(prefix)
}

/// Git uses status 1 for an absent key. A timeout or configuration parse
/// failure leaves the setting unknown and must stop a trusted publication.
pub(super) fn optional_config(
    root: &Path,
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<Option<Vec<u8>>, Error> {
    let (status, bytes) = crate::git::run_with_env(root, args, &[], deadline, limit)?;
    if status.success() {
        return Ok(Some(bytes));
    }
    if status.code() == Some(1) {
        return Ok(None);
    }
    Err(format!("cannot determine Git configuration ({status})").into())
}

/// Resolves the repository's effective hooks directory and refuses if any
/// mandatory commit hook (`pre-commit`, `prepare-commit-msg`, `commit-msg`)
/// exists as an executable file or symlink.
pub(super) fn check_mandatory_hooks(root: &Path, deadline: Instant) -> Result<(), Error> {
    let configured = optional_config(
        root,
        &["config", "--path", "--get", "core.hooksPath"],
        deadline,
        8192,
    )?
    .map(|bytes| String::from_utf8(bytes).map(|s| s.trim().to_owned()))
    .transpose()?
    .filter(|path| !path.is_empty());

    let hooks_dir = match configured {
        Some(path) => {
            if path == NULL_HOOKS_PATH {
                return Ok(());
            }
            let p = PathBuf::from(path);
            if p.is_absolute() { p } else { root.join(p) }
        }
        None => {
            let out = crate::git::output(
                root,
                &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
                deadline,
                8192,
            )
            .map_err(|e| format!("cannot locate repository hooks directory: {e}"))?;
            PathBuf::from(String::from_utf8_lossy(&out).trim().to_owned())
        }
    };

    for hook in MANDATORY_HOOKS {
        let candidate = hooks_dir.join(hook);
        match fs::symlink_metadata(&candidate) {
            Ok(meta) => {
                let is_symlink = meta.file_type().is_symlink();
                let is_exec = fs::metadata(&candidate)
                    .map(|target| local::is_executable(&target))
                    .unwrap_or(true);
                if is_symlink || is_exec {
                    return Err(format!(
                        "mandatory repository commit hook `{hook}` is configured at {} and cannot run with the trusted writer's privileges (ADR 0062); nothing was committed",
                        candidate.display()
                    )
                    .into());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot inspect repository hook `{hook}` at {}: {error}; refusing commit",
                    candidate.display()
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Checks local and worktree Git configuration for repository-controlled
/// filters, external diff/textconv tools, fsmonitor commands, or local signing
/// programs.
pub(super) fn check_repo_controlled_config(root: &Path, deadline: Instant) -> Result<(), Error> {
    let listing = crate::git::output(
        root,
        &["config", "--includes", "--show-scope", "--null", "--list"],
        deadline,
        GIT_LIMIT,
    )?;
    let Some(listing) = listing.strip_suffix(&[0]) else {
        return if listing.is_empty() {
            Ok(())
        } else {
            Err("incomplete Git configuration".into())
        };
    };
    let mut records = listing.split(|byte| *byte == 0);
    while let Some(scope) = records.next() {
        let record = records.next().ok_or("incomplete Git configuration entry")?;
        if scope != b"local" && scope != b"worktree" {
            continue;
        }
        let entry = String::from_utf8_lossy(record);
        let (key, value) = entry.split_once('\n').unwrap_or((entry.as_ref(), ""));
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_filter_exec_key(key) {
            return Err(format!(
                    "repository-controlled Git filter `{key}` cannot run with the trusted writer's privileges (ADR 0062); nothing was committed"
                )
                .into());
        }
        if is_diff_exec_key(key) {
            return Err(format!(
                    "repository-controlled external diff tool `{key}` cannot run with the trusted writer's privileges (ADR 0062); nothing was committed"
                )
                .into());
        }
        if key == "core.fsmonitor" && !is_disabled_bool(trimmed) {
            return Err(
                    "repository-controlled `core.fsmonitor` cannot run with the trusted writer's privileges (ADR 0062); nothing was committed"
                        .into(),
                );
        }
        if is_gpg_program_key(key) {
            return Err(format!(
                    "repository-controlled signing program `{key}` cannot run with the trusted writer's privileges (ADR 0062); nothing was committed"
                )
                .into());
        }
    }
    Ok(())
}

fn is_filter_exec_key(key: &str) -> bool {
    key.starts_with("filter.")
        && (key.ends_with(".clean") || key.ends_with(".smudge") || key.ends_with(".process"))
}

fn is_diff_exec_key(key: &str) -> bool {
    key == "diff.external"
        || (key.starts_with("diff.") && (key.ends_with(".command") || key.ends_with(".textconv")))
}

fn is_gpg_program_key(key: &str) -> bool {
    matches!(
        key,
        "gpg.program"
            | "gpg.openpgp.program"
            | "gpg.ssh.program"
            | "gpg.ssh.defaultkeycommand"
            | "gpg.x509.program"
    )
}

fn is_disabled_bool(value: &str) -> bool {
    value.eq_ignore_ascii_case("false")
        || value.eq_ignore_ascii_case("no")
        || value.eq_ignore_ascii_case("off")
        || value == "0"
}

/// Checks whether any staged path has a `.gitattributes` `filter` attribute
/// backed by a configured clean/smudge/process command.
pub(super) fn check_active_path_filters(
    root: &Path,
    staged_paths: &[String],
    prefix: &[String],
    deadline: Instant,
) -> Result<(), Error> {
    if staged_paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["check-attr", "-z", "filter", "--"];
    args.extend(staged_paths.iter().map(String::as_str));
    let out = git_safe(root, prefix, &args, None, deadline, 256 * 1024)?;
    let fields: Vec<&[u8]> = out.split(|b| *b == 0).collect();
    for [path, _, value] in fields.as_chunks::<3>().0 {
        let path = String::from_utf8_lossy(path);
        let value = String::from_utf8_lossy(value);
        if value == "unspecified" || value == "unset" || value.is_empty() {
            continue;
        }
        let driver = value.as_ref();
        for suffix in ["clean", "smudge", "process"] {
            let key = format!("filter.{driver}.{suffix}");
            let configured = optional_config(root, &["config", "--get", &key], deadline, 4096)?
                .is_some_and(|value| !value.trim_ascii().is_empty());
            if configured {
                return Err(format!(
                    "Git filter `{driver}` ({key}) applies to `{path}` and cannot run with the trusted writer's privileges (ADR 0062); nothing was committed"
                )
                .into());
            }
        }
    }
    Ok(())
}
