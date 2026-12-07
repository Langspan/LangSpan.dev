use crate::{install, user_install::detect::UserHome};
use std::{collections::BTreeMap, path::Path};

const REMEDY: &str = "To allow full access, set sandbox_mode = \"danger-full-access\" in your Codex config.toml (in the active profile if it sets sandbox_mode).";

pub(super) fn notice(home: Option<&Path>) -> Option<String> {
    // UserHome::files honors CODEX_HOME, the config location named in codex --help.
    let config = UserHome::new(home.map(Path::to_owned)).ok().and_then(|h| {
        install::read_text(&h.files(install::Vendor::Codex).mcp)
            .ok()
            .flatten()
    });
    let message = match config.as_deref().and_then(mode) {
        Some("danger-full-access") => return None,
        Some(mode @ ("read-only" | "workspace-write")) => format!(
            "Codex {mode} blocks LangSpan's socket. Coordination won't work in this member."
        ),
        _ => "LangSpan can't tell which Codex sandbox is active. If it blocks LangSpan's socket, coordination won't work in this member.".into(),
    };
    Some(format!("{message} {REMEDY}"))
}

// Accept a subset of TOML. An unsupported line anywhere makes the result unknown.
// Track implicit parent tables too, so a key cannot double as a table.
#[derive(PartialEq)]
enum Entry<'a> {
    Implicit,
    Table,
    Scalar(&'a str),
}

fn mode(text: &str) -> Option<&str> {
    let mut entries = BTreeMap::new();
    let mut table = Vec::new();
    for line in text.lines() {
        if line.chars().any(|c| c.is_ascii_control() && c != '\t') {
            return None;
        }
        let line = space(line);
        if finished(line) {
            continue;
        }
        if let Some(mut rest) = line.strip_prefix('[') {
            table.clear();
            loop {
                let (name, tail) = key(rest)?;
                table.push(name);
                // Each implicit parent keeps its path. Bound the work for deeply nested tables.
                if table.len() > 16 {
                    return None;
                }
                if let Some(next) = space(tail).strip_prefix('.') {
                    if matches!(
                        entries.entry(table.clone()).or_insert(Entry::Implicit),
                        Entry::Scalar(_)
                    ) {
                        return None;
                    }
                    rest = next;
                } else {
                    if !finished(space(tail).strip_prefix(']')?)
                        || entries
                            .insert(table.clone(), Entry::Table)
                            .is_some_and(|e| e != Entry::Implicit)
                    {
                        return None;
                    }
                    break;
                }
            }
        } else {
            let (name, tail) = key(line)?;
            let value = space(space(tail).strip_prefix('=')?);
            let scalar = if value.starts_with('"') {
                let (s, tail) = quoted(value)?;
                finished(tail).then_some(s)?
            } else {
                let token = value.split('#').next()?.trim_end_matches([' ', '\t']);
                if !matches!(token, "true" | "false")
                    && token.parse::<serde_json::Number>().is_err()
                {
                    return None;
                }
                // A non-string value cannot select a mode or profile.
                if matches!(name, "profile" | "sandbox_mode") {
                    return None;
                }
                token
            };
            let mut path = table.clone();
            path.push(name);
            if entries.insert(path, Entry::Scalar(scalar)).is_some() {
                return None;
            }
        }
    }
    if let Some(Entry::Scalar(profile)) = entries.get(&vec!["profile"]) {
        if let Some(Entry::Scalar(s)) = entries.get(&vec!["profiles", profile, "sandbox_mode"]) {
            return Some(s);
        }
        if entries.get(&vec!["profiles", profile]) != Some(&Entry::Table) {
            return None;
        }
    }
    match entries.get(&vec!["sandbox_mode"])? {
        Entry::Scalar(s) => Some(s),
        _ => None,
    }
}

fn space(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

fn finished(s: &str) -> bool {
    let s = space(s);
    s.is_empty() || s.starts_with('#')
}

fn quoted(s: &str) -> Option<(&str, &str)> {
    let (name, rest) = s.strip_prefix('"')?.split_once('"')?;
    (!name.contains('\\')).then_some((name, rest))
}

fn key(s: &str) -> Option<(&str, &str)> {
    let s = space(s);
    if s.starts_with('"') {
        return quoted(s);
    }
    let end = s
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        .count();
    (end > 0).then(|| s.split_at(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sandbox_notice_reads_without_changing_config() {
        let home = std::env::temp_dir().join(format!("codex-sandbox-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let dir = home.join(".codex");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        let warning = || notice(Some(&home));
        let unknown = "LangSpan can't tell which Codex sandbox is active.";
        assert!(warning().unwrap().starts_with(unknown));
        assert!(!file.exists());
        fs::create_dir(&file).unwrap();
        assert!(warning().unwrap().starts_with(unknown));
        fs::remove_dir(&file).unwrap();
        for (mode, expected) in [
            (
                "workspace-write",
                Some("Codex workspace-write blocks LangSpan's socket."),
            ),
            (
                "read-only",
                Some("Codex read-only blocks LangSpan's socket."),
            ),
            ("danger-full-access", None),
            ("future", Some(unknown)),
        ] {
            let config = format!("sandbox_mode = \"{mode}\"\r\n");
            fs::write(&file, &config).unwrap();
            let modified = file.metadata().unwrap().modified().unwrap();
            match expected {
                Some(prefix) => assert!(warning().unwrap().starts_with(prefix)),
                None => assert_eq!(warning(), None),
            }
            assert_eq!(fs::read(&file).unwrap(), config.as_bytes());
            assert_eq!(file.metadata().unwrap().modified().unwrap(), modified);
        }
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn only_the_active_profile_overrides_the_root() {
        for (root, active) in [
            ("danger-full-access", "read-only"),
            ("read-only", "danger-full-access"),
        ] {
            let config = format!(
                "sandbox_mode = \"{root}\"\nprofile = \"example\"\n[profiles.example]\nsandbox_mode = \"{active}\"\n[profiles.other]\nsandbox_mode = \"workspace-write\""
            );
            assert_eq!(mode(&config), Some(active));
            assert_eq!(
                mode(&config.replace(
                    &format!("sandbox_mode = \"{active}\""),
                    "model = \"example\""
                )),
                Some(root)
            );
        }
    }

    #[test]
    fn unsupported_or_ambiguous_config_warns_even_after_full_access() {
        assert_eq!(mode("model = \"example\""), None);
        for line in [
            "invalid line",
            "broken = \"unterminated",
            "text = \"\"\"first\nsecond\"\"\"",
            "settings = { key = 1 }",
            "profiles.example.sandbox_mode = \"read-only\"",
            "sandbox_mode = \"read-only\"",
            "profile = \"x\"\nprofile = \"y\"",
            "notify = [\"example\"]",
        ] {
            assert_eq!(
                mode(&format!("sandbox_mode = \"danger-full-access\"\n{line}")),
                None,
                "{line}"
            );
        }
    }

    #[test]
    fn appended_codex_tables_stay_in_their_own_scope() {
        let tables = r#"# langspan-managed:mcp:v1 begin
[mcp_servers.langspan]
command = "example"
[tui.model_availability_nux]
"example.model" = 1
[hooks.state."example"]
trusted_hash = "example"
[projects."/home/example/project"]
trust_level = "example"
sandbox_mode = "danger-full-access"
# langspan-managed:mcp:v1 end
"#;
        let config = format!("sandbox_mode = \"read-only\"\n{tables}");
        assert_eq!(mode(&config), Some("read-only"));
        assert_eq!(mode(&format!("{config}{tables}")), None);
        assert_eq!(mode(tables), None);
    }
}
