//! What `doctor` learned from the coordinator about where LangSpan is in
//! use, and which installed hooks name a workspace bound to another root
//! (issue #726): the coordinator refuses every registration from them with
//! `workspace_conflict`, so no session there is coordinated, and the hook
//! says so only on stderr, which the host doesn't show.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Registered workspaces and the hosts whose sessions work in them.
pub(super) struct InUse {
    /// Registered workspace roots.
    pub(super) roots: Vec<PathBuf>,
    /// The hosts named by registered sessions' IDs.
    pub(super) hosts: BTreeSet<String>,
    /// Each registered workspace ID's root.
    bound: BTreeMap<String, PathBuf>,
}

impl InUse {
    pub(super) fn new(state: &langspan_core::State) -> Self {
        let bound: BTreeMap<String, PathBuf> = state
            .workspaces()
            .values()
            .map(|workspace| (workspace.workspace_id.clone(), (&workspace.root).into()))
            .collect();
        InUse {
            roots: bound.values().cloned().collect(),
            hosts: state
                .sessions()
                .keys()
                .filter_map(|id| id.as_str().split_once('.').map(|(host, _)| host.to_owned()))
                .collect(),
            bound,
        }
    }

    /// One finding for each workspace ID `host`'s hooks register with a
    /// root other than the one the coordinator has it bound to. An ID the
    /// coordinator doesn't know is not one: the first hook registers it.
    pub(super) fn misbound<'a>(
        &self,
        host: &str,
        hooks: impl IntoIterator<Item = (&'a str, &'a Path)>,
    ) -> Vec<String> {
        let named: BTreeSet<(&str, &Path)> = hooks.into_iter().collect();
        named
            .into_iter()
            .filter_map(|(id, root)| {
                let bound = self.bound.get(id)?;
                if bound == root || crate::git::observer::same_root(bound, root) {
                    return None;
                }
                Some(format!(
                    "{host} hooks in {} register workspace {id}, which the coordinator has bound to {}{}, so it refuses every session there (workspace_conflict) and none is briefed, admitted or counted. If this checkout replaced that one, run `langspan workspace move {id} {}`; otherwise reinstall these hooks with a workspace ID of their own.",
                    root.display(),
                    bound.display(),
                    if bound.is_dir() {
                        ""
                    } else {
                        ", which no longer exists"
                    },
                    root.display()
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty directory of the test's own, removed with its contents.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("ls-doctor-bound-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(std::fs::canonicalize(dir).unwrap())
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn in_use(bound: &[(&str, &Path)]) -> InUse {
        InUse {
            roots: Vec::new(),
            hosts: BTreeSet::new(),
            bound: bound
                .iter()
                .map(|(id, root)| ((*id).to_owned(), root.to_path_buf()))
                .collect(),
        }
    }

    // Real directories: whether a bound root still exists, and whether two
    // spellings reach one directory, are what the finding reports.
    #[test]
    fn names_a_hook_whose_workspace_is_bound_to_another_root() {
        let dir = Scratch::new("named");
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir(&new).unwrap();
        let seen = in_use(&[("shared", &old)]).misbound(
            "Claude Code",
            [("shared", new.as_path()), ("shared", new.as_path())],
        );
        assert_eq!(
            seen.len(),
            1,
            "one finding per workspace and root: {seen:?}"
        );
        let text = &seen[0];
        for part in [
            format!(
                "Claude Code hooks in {} register workspace shared",
                new.display()
            ),
            format!("bound to {}, which no longer exists", old.display()),
            "workspace_conflict".into(),
            format!("`langspan workspace move shared {}`", new.display()),
        ] {
            assert!(text.contains(&part), "{part:?} in {text}");
        }
        // A bound root that still exists is named without "no longer exists".
        std::fs::create_dir(&old).unwrap();
        let text = &in_use(&[("shared", &old)]).misbound("Codex", [("shared", new.as_path())])[0];
        assert!(
            text.contains(&format!("bound to {}, so", old.display())),
            "{text}"
        );
    }

    #[test]
    fn a_hook_at_its_bound_root_or_an_unknown_id_is_not_named() {
        let dir = Scratch::new("quiet");
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        // The same directory spelled another way, as a hook may write it.
        let spelled = dir.path().join("repo/../repo");
        let in_use = in_use(&[("shared", &root)]);
        assert!(
            in_use
                .misbound("Claude Code", [("shared", spelled.as_path())])
                .is_empty()
        );
        assert!(
            in_use
                .misbound("Claude Code", [("other", dir.path())])
                .is_empty()
        );
    }
}
