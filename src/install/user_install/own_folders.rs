use crate::hosts::vendor::{CODEX_FOLDERS, FOLDERS};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PERMISSIONS: &str = "permissions";
const MORE: &str = "additionalDirectories";

pub(crate) fn plan(
    settings: &mut Value,
    (state_dir, allowed, with_landing): (&Path, bool, bool),
) -> Result<(), crate::Error> {
    if allowed && !with_landing {
        return Ok(());
    }
    let folders = state_dir.join(FOLDERS);
    let folders = folders.to_str().ok_or("the state folder is not UTF-8")?;
    let all = settings.as_object_mut().ok_or("not a JSON object")?;
    if !allowed && !all.contains_key(PERMISSIONS) {
        return Ok(());
    }
    let permissions = all.entry(PERMISSIONS).or_insert_with(|| json!({}));
    let permissions = permissions.as_object_mut();
    let permissions = permissions.ok_or("`permissions` is not a JSON object")?;
    if !allowed && !permissions.contains_key(MORE) {
        return Ok(());
    }
    let more = permissions.entry(MORE).or_insert_with(|| json!([]));
    let more = more.as_array_mut();
    let more = more.ok_or("`permissions.additionalDirectories` is not a list")?;
    let known = more.iter().position(|one| one == folders);
    match known {
        None if allowed => more.push(folders.into()),
        Some(at) if !allowed => {
            more.remove(at);
            if more.is_empty() {
                permissions.shift_remove(MORE);
            }
            if permissions.is_empty() {
                all.shift_remove(PERMISSIONS);
            }
        }
        _ => {}
    }
    Ok(())
}

const TABLE: &str = "sandbox_workspace_write";
const ROOTS: &str = "writable_roots";
const OURS: &str = "# langspan-managed:folders:v1";

fn roots(text: &str) -> Option<Vec<String>> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let Some(roots) = table.get(TABLE).and_then(|table| table.get(ROOTS)) else {
        return Some(Vec::new());
    };
    let root = |one: &toml::Value| one.as_str().map(str::to_owned);
    roots.as_array()?.iter().map(root).collect()
}

fn plan_codex_root(
    text: &str,
    (state_dir, allowed, with_landing): (&Path, bool, bool),
) -> Result<(String, Option<String>), crate::Error> {
    if allowed && !with_landing {
        return Ok((text.to_owned(), None));
    }
    let folders = state_dir.join(CODEX_FOLDERS);
    let folders = folders.to_str().ok_or("the state folder is not UTF-8")?;
    let quoted = super::toml_string(folders);
    let left_alone = |what: &str| {
        let note = format!(
            "Codex: {what} {quoted} by hand: `{ROOTS}` under `[{TABLE}]` in config.toml has a form LangSpan does not edit."
        );
        Ok((text.to_owned(), Some(note)))
    };
    let Some(before) = roots(text) else {
        return left_alone(if allowed { "add" } else { "remove" });
    };
    if before.iter().any(|one| one == folders) == allowed {
        return Ok((text.to_owned(), None));
    }
    let header = format!("[{TABLE}]\n");
    let block = format!("\n{OURS}\n{header}{ROOTS} = [{quoted}]\n");
    let line = format!("{ROOTS} = [{quoted}] {OURS}\n");
    let list = format!("{ROOTS} = [");
    let marked = format!("{list}\n{OURS}\n{quoted}");
    let first = format!("{marked}, ");
    let only = format!("{marked}]");
    let after = if !allowed {
        if !text.contains(OURS) {
            return Ok((text.to_owned(), None));
        }
        let config: toml::Table = toml::from_str(text)?;
        let keep = config
            .get(TABLE)
            .and_then(toml::Value::as_table)
            .is_some_and(|table| table.len() > 1);
        let rest = if keep { header.as_str() } else { "" };
        [
            (&block, rest),
            (&line, ""),
            (&first, &list),
            (&only, &format!("{list}]")),
        ]
        .into_iter()
        .find(|(ours, _)| text.contains(*ours))
        .map(|(ours, rest)| text.replacen(ours, rest, 1))
    } else if !before.is_empty() || text.contains(&list) {
        let more = if before.is_empty() { &marked } else { &first };
        Some(text.replacen(&list, more, 1))
    } else if text.contains(&header) {
        Some(text.replacen(&header, &format!("{header}{line}"), 1))
    } else {
        let end = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        Some(format!("{text}{end}{block}"))
    };
    let mut wanted = before;
    match allowed {
        true => wanted.insert(0, folders.to_owned()),
        false => wanted.retain(|one| one != folders),
    }
    match after.filter(|after| roots(after).as_ref() == Some(&wanted)) {
        Some(after) => Ok((after, None)),
        None => left_alone(if allowed { "add" } else { "remove" }),
    }
}

pub(crate) fn plan_codex(
    text: Option<&str>,
    server: Option<&super::McpServer>,
    folders: (&Path, bool, bool),
    file: &Path,
) -> Result<(String, Option<String>), crate::Error> {
    let named = |why: crate::Error| format!("{}: {why}", file.display());
    let (text, note) = plan_codex_root(text.unwrap_or_default(), folders).map_err(named)?;
    let text = super::plan_codex(Some(&text), server).map_err(|why| named(why.into()))?;
    Ok((text, note))
}

pub(crate) fn codex_may_write(state_dir: &Path) -> bool {
    let dir = std::env::var_os("CODEX_HOME").map(PathBuf::from);
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return false;
    };
    let files = super::host_files(crate::hosts::vendor::Vendor::Codex, &home, dir);
    let text = std::fs::read_to_string(files.mcp).unwrap_or_default();
    let folders = state_dir.join(CODEX_FOLDERS);
    roots(&text).is_some_and(|roots| roots.iter().any(|one| Path::new(one) == folders))
}

#[cfg(test)]
mod tests {
    use super::{plan_codex_root, roots};
    use std::path::Path;

    fn plan(text: &str, install: bool) -> String {
        let server = super::super::McpServer {
            executable: "/bin/langspan".into(),
            state_dir: "/s".into(),
        };
        let folders = (server.state_dir.as_path(), install, true);
        super::plan_codex(
            Some(text),
            install.then_some(&server),
            folders,
            Path::new("config.toml"),
        )
        .unwrap()
        .0
    }

    #[test]
    fn codex_keeps_personal_keys_under_the_table_setup_created() {
        let with = plan("[other]\nx = 1\n", true);
        let with = with.replace("folders\"]\n", "folders\"]\nnetwork_access = true\n");
        let after = plan(&with, false);
        let parsed: toml::Table = toml::from_str(&after).unwrap();
        assert_eq!(parsed[super::TABLE]["network_access"].as_bool(), Some(true));
        assert_eq!(roots(&after), Some(vec![]));
    }

    #[test]
    fn codex_keeps_an_unmarked_root() {
        for more in ["", ", \"/other\""] {
            let before = format!(
                "[sandbox_workspace_write]\nwritable_roots = [\"/s/codex-folders\"{more}]\n"
            );
            assert_eq!(plan(&plan(&before, true), false), before);
        }
    }

    #[test]
    fn codex_gets_one_more_root_and_its_file_back_as_it_was() {
        let ours = "/s/codex-folders".to_owned();
        for (before, theirs) in [
            ("", vec![]),
            (
                "model = \"x\"\n\n[projects.\"/p\"]\ntrust_level = \"trusted\"\n",
                vec![],
            ),
            ("[sandbox_workspace_write]\nnetwork_access = true\n", vec![]),
            (
                "[sandbox_workspace_write]\nwritable_roots = [\"/a\", \"/b\"]\n",
                vec!["/a", "/b"],
            ),
            ("[sandbox_workspace_write]\nwritable_roots = []\n", vec![]),
            (
                "sandbox_workspace_write = { writable_roots = [\"/a\"] }\n",
                vec!["/a"],
            ),
        ] {
            let plan =
                |text: &str, allowed| plan_codex_root(text, (Path::new("/s"), allowed, true));
            let (with, note) = plan(before, true).unwrap();
            let all: Vec<_> = [&*ours]
                .into_iter()
                .chain(theirs)
                .map(str::to_owned)
                .collect();
            assert_eq!(roots(&with), Some(all), "{with}");
            assert!(note.is_none());
            assert_eq!(plan(&with, true).unwrap().0, with);
            assert_eq!(plan(&with, false).unwrap(), (before.to_owned(), None));
        }
    }

    #[test]
    fn a_form_that_cannot_be_edited_is_left_alone_and_named() {
        for text in [
            "sandbox_workspace_write = { network_access = true }\n",
            "sandbox_workspace_write.network_access = true\n",
            "[sandbox_workspace_write]\nwritable_roots=[\n  \"/a\",\n]\n",
        ] {
            let (after, note) = plan_codex_root(text, (Path::new("/s"), true, true)).unwrap();
            assert_eq!(after, text);
            assert!(note.unwrap().contains("\"/s/codex-folders\""));
        }
    }
}
