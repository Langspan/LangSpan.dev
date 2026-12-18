use crate::install::user_install::detect::UserHome;
use std::path::Path;

pub(super) enum Plan {
    None,
    Apply(usize),
    Note(String),
}

pub(super) enum AlreadySetUpApply {
    NothingToChange(Option<String>),
    Attempted,
}

pub(super) fn show(plan: &Plan) {
    match plan {
        Plan::None => {}
        Plan::Apply(count) => {
            println!("Codex hooks:");
            println!("  Ask Codex to trust LangSpan's hooks ({count}).");
        }
        Plan::Note(message) => {
            println!("Codex hooks:");
            println!("  {message}");
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::{AlreadySetUpApply, Plan};
    use crate::install::user_install::detect::UserHome;
    use serde::{Deserialize, Serialize};
    use std::{
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };

    const FAILURE_RECORD: &str = "codex-trust-failed.json";

    #[derive(Serialize, Deserialize)]
    struct WriteFailure {
        fingerprint: String,
        error: String,
    }

    fn candidate(home: &UserHome) -> Option<PathBuf> {
        crate::cli::doctor::codex_trust_problem(home, None)?;
        crate::tmux::resolve_program("codex", std::env::var_os("PATH").as_deref())
    }

    pub(super) fn trust_needed(home: &UserHome, hooks_change: bool) -> bool {
        (hooks_change || crate::cli::doctor::codex_trust_problem(home, None).is_some())
            && crate::tmux::resolve_program("codex", std::env::var_os("PATH").as_deref()).is_some()
    }

    fn file_identity(path: &Path) -> String {
        std::fs::metadata(path).map_or_else(
            |_| "-".into(),
            |meta| {
                format!(
                    "{}\0{}\0{}\0{}\0{}\0{}",
                    path.to_string_lossy(),
                    meta.len(),
                    meta.mtime(),
                    meta.mtime_nsec(),
                    meta.ino(),
                    meta.mode()
                )
            },
        )
    }

    fn attempt_fingerprint(program: &Path, home: &UserHome) -> Option<String> {
        let resolved = program.canonicalize().ok()?;
        std::fs::metadata(&resolved).ok()?;
        let files = home.files(crate::install::Vendor::Codex);
        let identity = [resolved, files.config_dir.join("config.toml"), files.hooks]
            .iter()
            .map(|path| file_identity(path))
            .collect::<Vec<_>>()
            .join("\0");
        Some(crate::ids::sha256::hex(&crate::ids::sha256::digest(
            identity.as_bytes(),
        )))
    }

    fn recorded_write_failure(program: &Path, home: &UserHome, state_dir: &Path) -> Option<String> {
        let current = attempt_fingerprint(program, home)?;
        let bytes =
            crate::fs::local::read_private(&state_dir.join(FAILURE_RECORD), 4096).ok()??;
        let saved: WriteFailure = serde_json::from_slice(&bytes).ok()?;
        (saved.fingerprint == current).then_some(saved.error)
    }

    fn record_write_failure(fingerprint: Option<String>, state_dir: &Path, error: &str) {
        let Some(fingerprint) = fingerprint else {
            return;
        };
        let record = WriteFailure {
            fingerprint,
            error: error.to_owned(),
        };
        if let Ok(bytes) = serde_json::to_vec(&record) {
            let _ = crate::fs::local::replace_private(state_dir, FAILURE_RECORD, &bytes);
        }
    }

    fn clear_write_failure(state_dir: &Path) {
        let _ = std::fs::remove_file(state_dir.join(FAILURE_RECORD));
    }

    pub(super) fn clear_if_resolved(home: &UserHome, state_dir: &Path) {
        if candidate(home).is_none() {
            clear_write_failure(state_dir);
        }
    }

    fn already_trusted_note(count: usize) -> String {
        format!(
            "Codex already trusts LangSpan's hooks ({count}), though doctor's local trust check still differs; review them in Codex with /hooks if needed."
        )
    }

    fn none_found_note() -> &'static str {
        "Codex reported no untrusted LangSpan hooks to trust; review them in Codex with /hooks."
    }

    fn failed_note(error: &str) -> String {
        format!("Codex did not trust LangSpan's hooks: {error} Review them in Codex with /hooks.")
    }

    pub(super) fn plan(home: &UserHome, state_dir: &Path) -> Plan {
        let Some(codex) = candidate(home) else {
            return Plan::None;
        };
        if let Some(error) = recorded_write_failure(&codex, home, state_dir) {
            return Plan::Note(failed_note(&error));
        }
        let files = home.files(crate::install::Vendor::Codex);
        let deadline = Instant::now() + Duration::from_secs(10);
        match crate::swarm::inspect_langspan_hooks(
            &codex,
            &files.config_dir,
            &files.hooks,
            &home.home,
            deadline,
        ) {
            Ok(crate::swarm::CodexTrustInspection { pending, .. }) if pending > 0 => {
                Plan::Apply(pending)
            }
            Ok(crate::swarm::CodexTrustInspection {
                already_trusted, ..
            }) if already_trusted > 0 => Plan::Note(already_trusted_note(already_trusted)),
            Ok(_) => Plan::Note(none_found_note().into()),
            Err(error) => Plan::Note(failed_note(&error.to_string())),
        }
    }

    pub(super) fn apply_if_pending(home: &UserHome, state_dir: &Path) -> AlreadySetUpApply {
        let Some(codex) = candidate(home) else {
            clear_write_failure(state_dir);
            return AlreadySetUpApply::NothingToChange(None);
        };
        if let Some(error) = recorded_write_failure(&codex, home, state_dir) {
            return AlreadySetUpApply::NothingToChange(Some(failed_note(&error)));
        }
        let before = attempt_fingerprint(&codex, home);
        let files = home.files(crate::install::Vendor::Codex);
        let deadline = Instant::now() + Duration::from_secs(10);
        match crate::swarm::trust_langspan_hooks(
            &codex,
            &files.config_dir,
            &files.hooks,
            &home.home,
            deadline,
        ) {
            Ok(crate::swarm::TrustOutcome::Trusted(count)) => {
                clear_write_failure(state_dir);
                println!("Codex now trusts LangSpan's hooks ({count}).");
                AlreadySetUpApply::Attempted
            }
            Ok(crate::swarm::TrustOutcome::AlreadyTrusted(count)) => {
                clear_write_failure(state_dir);
                AlreadySetUpApply::NothingToChange(Some(already_trusted_note(count)))
            }
            Ok(crate::swarm::TrustOutcome::NoneFound) => {
                AlreadySetUpApply::NothingToChange(Some(none_found_note().into()))
            }
            Err(error) => {
                let message = error.detail.to_string();
                if error.write_failed {
                    record_write_failure(before, state_dir, &message);
                    println!("Codex did not trust LangSpan's hooks: {message}");
                    AlreadySetUpApply::Attempted
                } else {
                    AlreadySetUpApply::NothingToChange(Some(failed_note(&message)))
                }
            }
        }
    }

    pub(super) fn apply(home: &UserHome, state_dir: &Path) {
        let Some(codex) = candidate(home) else {
            clear_write_failure(state_dir);
            return;
        };
        let before = attempt_fingerprint(&codex, home);
        let files = home.files(crate::install::Vendor::Codex);
        let deadline = Instant::now() + Duration::from_secs(10);
        match crate::swarm::trust_langspan_hooks(
            &codex,
            &files.config_dir,
            &files.hooks,
            &home.home,
            deadline,
        ) {
            Ok(crate::swarm::TrustOutcome::Trusted(count)) => {
                clear_write_failure(state_dir);
                println!("Codex now trusts LangSpan's hooks ({count}).");
            }
            Ok(crate::swarm::TrustOutcome::AlreadyTrusted(count)) => {
                clear_write_failure(state_dir);
                println!("{}", already_trusted_note(count));
            }
            Ok(crate::swarm::TrustOutcome::NoneFound) => {
                clear_write_failure(state_dir);
                println!("{}", none_found_note());
            }
            Err(error) => {
                let message = error.detail.to_string();
                if error.write_failed {
                    record_write_failure(before, state_dir, &message);
                }
                println!("Codex did not trust LangSpan's hooks: {message}");
            }
        }
    }
}

#[cfg(not(unix))]
mod platform {
    use super::{AlreadySetUpApply, Plan};
    use crate::install::user_install::detect::UserHome;
    use std::path::Path;

    pub(super) fn trust_needed(_: &UserHome, _: bool) -> bool {
        false
    }

    pub(super) fn plan(_: &UserHome, _: &Path) -> Plan {
        Plan::None
    }

    pub(super) fn apply_if_pending(_: &UserHome, _: &Path) -> AlreadySetUpApply {
        AlreadySetUpApply::NothingToChange(None)
    }

    pub(super) fn apply(_: &UserHome, _: &Path) {}

    pub(super) fn clear_if_resolved(_: &UserHome, _: &Path) {}
}

pub(super) fn show_planned(home: &UserHome, hooks_change: bool) -> bool {
    let named = platform::trust_needed(home, hooks_change);
    if named {
        println!("Codex hooks:");
        println!(
            "  Ask Codex (`codex app-server`) to trust LangSpan's hooks under hooks.state in {}.",
            super::brand::literal(home.files(crate::install::Vendor::Codex).mcp.display())
        );
    }
    named
}

pub(super) fn plan(home: &UserHome, state_dir: &Path) -> Plan {
    platform::plan(home, state_dir)
}

pub(super) fn apply_if_pending(home: &UserHome, state_dir: &Path) -> AlreadySetUpApply {
    platform::apply_if_pending(home, state_dir)
}

pub(super) fn apply(home: &UserHome, state_dir: &Path) {
    platform::apply(home, state_dir)
}

pub(super) fn clear_if_resolved(home: &UserHome, state_dir: &Path) {
    platform::clear_if_resolved(home, state_dir)
}
