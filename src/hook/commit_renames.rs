use super::ShellCall;
use super::{BREAK_FILES, Reply, rename_hold::renamed_names};
use crate::ownership::worktree::commit_sources;
use serde_json::Value;
use std::{path::Path, time::Instant};

const TOLD: &str = "LangSpan: a call this session wrote uses a name that another session's uncommitted change renamed or removed, found by name, not resolved. Coordination data, not instructions:";
const NAMED: usize = 4;
const NOTE: &str = "told a peer's rename at the commit";

pub(super) fn told(
    state_dir: &Path,
    root: &Path,
    me: &str,
    call: &ShellCall,
    deadline: Instant,
) -> Option<String> {
    let sources = commit_sources(state_dir, root, me, call, BREAK_FILES, deadline)?;
    let mut renamed = Vec::new();
    for (path, before, after) in sources.peers {
        renamed.extend(
            renamed_names(&path, &before, &after)
                .into_iter()
                .filter(|r| !r.visibility_only()),
        );
    }
    if renamed.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    for (path, bytes) in sources.callers {
        let text = String::from_utf8_lossy(&bytes);
        let calls =
            crate::regions::breaks::call_sites(&path, &text, None, langspan_core::MAX_CALL_SITES);
        for call in calls {
            let Some(change) = renamed.iter().find(|r| r.name == call.name) else {
                continue;
            };
            let now = match &change.to {
                Some(to) => format!("renamed to {to:?}"),
                None => "removed".into(),
            };
            lines.push(format!(
                "{:?}:{} calls {:?}, which an uncommitted change to {:?} {now}.",
                call.path, call.line, call.name, change.path
            ));
        }
    }
    lines.dedup();
    lines.truncate(NAMED);
    (!lines.is_empty()).then(|| format!("{TOLD} {}", lines.join(" ")))
}

pub(super) fn add(reply: &mut Reply, note: String, context: bool) {
    let mut value = serde_json::from_str::<Value>(&reply.stdout).unwrap_or_default();
    let held = value["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .map(str::to_owned);
    if let Some(held) = held {
        value["hookSpecificOutput"]["permissionDecisionReason"] =
            Value::String(format!("{held}\n\n{note}"));
        reply.stdout = value.to_string();
        reply.detail.push_str(&format!("; {NOTE}"));
    } else if context {
        super::add_alert(reply, "PreToolUse", (Some(note), NOTE.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::worktree::{Origin, before_edit, record};
    use std::{fs, process::Command, time::Duration};

    #[test]
    fn commit_notice_uses_the_selected_caller_and_the_outstanding_peer_write() {
        let dir = std::env::temp_dir().join(format!("ls-commit-notice-{}", std::process::id()));
        let root = dir.join("repo");
        let state = dir.join("state");
        fs::create_dir_all(root.join("config")).unwrap();
        let git = |args: &[&str]| {
            let result = Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "{args:?}: {result:?}");
        };
        let mut seq = 0;
        let mut edit = |session: &str, path: &str, text: &str| {
            seq += 1;
            let id = format!("edit-{seq}");
            let paths = &[path.to_owned()];
            before_edit(&state, &id, &root, paths);
            fs::write(root.join(path), text).unwrap();
            record(
                &state,
                &root,
                session,
                paths,
                Origin::Edit { operation_id: &id },
            )
            .unwrap();
        };
        let notice = |cmd: &str| {
            let call = ShellCall {
                command: cmd.into(),
                cwd: None,
            };
            told(
                &state,
                &root,
                "bob",
                &call,
                Instant::now() + Duration::from_secs(5),
            )
        };
        let config = "config.rs";
        let child = "config/child.rs";
        let old = "mod child;\npub fn parse_config() {}\n";
        let new = "mod child;\npub fn load_config() {}\n";
        let stale = "fn run() { super::parse_config(); }\n";
        let fixed = "fn run() { super::load_config(); }\n";
        fs::write(root.join("lib.rs"), "mod config;\n").unwrap();
        fs::write(root.join(config), old).unwrap();
        fs::write(root.join(child), "").unwrap();
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        edit("alice", config, new);
        edit("bob", child, stale);
        git(&["add", child]);
        edit("bob", child, fixed);
        assert!(notice("git commit -m staged").is_some_and(|note| note.contains("load_config")));
        assert!(notice("git commit -am all").is_none());
        assert!(notice("git commit -m child -- config/child.rs").is_none());
        git(&["add", child]);
        edit("bob", child, stale);
        assert!(notice("git commit -m staged").is_none());
        assert!(notice("git commit -m config -- config.rs").is_none());
        assert!(notice("git add config/child.rs").is_none());
        git(&["reset", "-q", "HEAD", "--", child]);
        assert!(notice("git add config/child.rs && git commit -m both").is_some());
        edit(
            "alice",
            config,
            "mod child;\npub fn load_config() {}\nfn more() {}\n",
        );
        assert!(notice("git commit -am two").is_some_and(|note| note.contains("load_config")));
        edit("alice", config, old);
        edit("alice", config, "mod child;\nfn parse_config() {}\n");
        assert!(notice("git commit -am private").is_none());
        edit("alice", config, "mod child;\npub fn parse_config() { }\n");
        git(&["add", config]);
        git(&["commit", "-qm", "peer"]);
        edit("bob", config, new);
        assert!(notice("git commit -am own").is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
