use crate::install::{self, Vendor, service, user_install, user_install::detect::UserHome};
use std::path::{Path, PathBuf};

pub(super) fn finding(home: &UserHome) -> Option<(bool, String)> {
    let state_dir_chosen_for_this_session = home.env_path("LANGSPAN_STATE_DIR").is_some();
    if home.explicit() || state_dir_chosen_for_this_session {
        return None;
    }
    let xdg = home.env_path("XDG_STATE_HOME")?;
    let hosts: Vec<&str> = Vendor::ALL
        .into_iter()
        .filter(|&vendor| leaves_state_dir_out(vendor, home))
        .map(Vendor::name)
        .collect();
    split(&hosts, &xdg, &login_service_or_home_default(home))
}

fn split(hosts: &[&str], xdg: &Path, coordinator: &Path) -> Option<(bool, String)> {
    let reached = xdg.join("langspan");
    if hosts.is_empty() || install::same_directory(&reached, coordinator) {
        return None;
    }
    Some((
        false,
        format!(
            "{}: LangSpan's user-level entries leave the state directory out, so a host started from this environment (XDG_STATE_HOME={}) uses {}, while the coordinator uses {}: its sessions are not coordinated with the others. Run `XDG_STATE_HOME={} langspan setup --state-dir {}` from this environment: it pins every entry to {}; the coordinator stays where it is.",
            hosts.join(", "),
            xdg.display(),
            reached.display(),
            coordinator.display(),
            install::quote(&xdg.to_string_lossy()),
            install::quote(&coordinator.to_string_lossy()),
            coordinator.display(),
        ),
    ))
}

fn login_service_or_home_default(home: &UserHome) -> PathBuf {
    service::Manager::current()
        .and_then(|manager| {
            let text = service::read(&manager.file(home)).ok()??;
            manager.state_dir_of(&text)
        })
        .unwrap_or_else(|| home.home.join(".local/state/langspan"))
}

fn leaves_state_dir_out(vendor: Vendor, home: &UserHome) -> bool {
    let files = home.files(vendor);
    let hooks = install::read(&files.hooks)
        .ok()
        .flatten()
        .is_some_and(|settings| {
            install::managed_hooks(&settings, |hook| install::is_user_managed_for(vendor, hook))
                .iter()
                .filter_map(|hook| install::parse_user_hook_naming(vendor, hook))
                .any(|(_, named)| !named)
        });
    let mcp = matches!(
        vendor,
        Vendor::ClaudeCode | Vendor::Cursor | Vendor::Antigravity
    ) && install::read_mcp(vendor, &files.mcp)
        .ok()
        .flatten()
        .and_then(|config| {
            config
                .get("mcpServers")?
                .get(user_install::SERVER_NAME)
                .cloned()
        })
        .and_then(|entry| user_install::claude_entry_naming(&entry))
        .is_some_and(|(_, named)| !named);
    hooks || mcp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unpinned_entries_reaching_another_directory_are_reported() {
        let (xdg, home_default) = (Path::new("/x"), Path::new("/h/.local/state/langspan"));
        let (ok, text) = split(&["claude-code", "codex"], xdg, home_default).unwrap();
        assert!(!ok);
        assert!(text.starts_with("claude-code, codex: "), "{text}");
        assert!(
            text.contains("uses /x/langspan, while the coordinator uses /h/.local/state/langspan"),
            "{text}"
        );
        assert!(
            text.ends_with(
                "Run `XDG_STATE_HOME='/x' langspan setup --state-dir '/h/.local/state/langspan'` from this environment: it pins every entry to /h/.local/state/langspan; the coordinator stays where it is."
            ),
            "{text}"
        );
        assert_eq!(split(&[], xdg, home_default), None, "every entry pinned");
        assert_eq!(
            split(&["claude-code"], xdg, Path::new("/x/langspan/")),
            None,
            "a login service for the XDG directory"
        );
    }
}
