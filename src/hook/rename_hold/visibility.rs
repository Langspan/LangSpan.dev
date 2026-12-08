use super::Renamed;
use langspan_graph::{FileGraph, Language, MAX_SOURCE_BYTES, Symbol, SymbolKind};
use std::{
    path::{Component, Path, PathBuf},
    time::Instant,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PrivateScope {
    modules: Vec<String>,
    children: Vec<PathBuf>,
}

fn enclosing_modules<'a>(graph: &'a FileGraph, symbol: &Symbol) -> Vec<&'a Symbol> {
    let mut enclosing: Vec<_> = graph
        .symbols
        .iter()
        .filter(|other| {
            other.kind == SymbolKind::Module
                && other.bytes.start < symbol.bytes.start
                && other.bytes.end >= symbol.bytes.end
        })
        .collect();
    enclosing.sort_unstable_by_key(|module| module.bytes.start);
    enclosing
}

fn module_names(graph: &FileGraph, symbol: &Symbol) -> Vec<String> {
    enclosing_modules(graph, symbol)
        .into_iter()
        .map(|m| m.name.clone())
        .collect()
}

fn child_files(file: &str, graph: &FileGraph, source: &[u8], modules: &[String]) -> Vec<PathBuf> {
    let file = Path::new(file);
    let parent = file.parent().unwrap_or(Path::new(""));
    let directory = match file.file_name().and_then(|s| s.to_str()) {
        Some("lib.rs" | "main.rs" | "mod.rs") => parent.to_owned(),
        _ => file.with_extension(""),
    };
    let mut children = Vec::new();
    for child in graph.symbols.iter().filter(|s| {
        s.kind == SymbolKind::Module
            && source
                .get(s.bytes.clone())
                .is_some_and(|b| b.ends_with(b";"))
    }) {
        let enclosing = enclosing_modules(graph, child);
        if !enclosing
            .iter()
            .map(|s| &s.name)
            .take(modules.len())
            .eq(modules)
        {
            continue;
        }
        let mut standard = directory.clone();
        let mut attributes = parent.to_owned();
        for item in enclosing.into_iter().chain([child]) {
            if let Some(custom) = graph.rust_module_paths.get(&item.bytes.start) {
                standard =
                    attributes
                        .join(custom)
                        .components()
                        .fold(PathBuf::new(), |mut path, part| {
                            if part == Component::ParentDir && path.file_name().is_some() {
                                path.pop();
                            } else {
                                path.push(part);
                            }
                            path
                        });
            } else {
                standard.push(item.name.trim_start_matches("r#"));
                if item == child {
                    children.push(standard.with_extension("rs"));
                }
            }
            attributes.clone_from(&standard);
        }
        children.push(standard);
    }
    children
}

impl PrivateScope {
    pub(super) fn narrowing(
        path: &str,
        change: &langspan_graph::SymbolChange,
        old: &FileGraph,
        new: &FileGraph,
        source: &[u8],
    ) -> Option<Self> {
        let same = |s: &&Symbol| s.kind == change.kind && s.name == change.name;
        let mut previous = old.symbols.iter().filter(same).filter(|s| s.exported);
        let modules = module_names(old, previous.next()?);
        if previous.next().is_some()
            || !new
                .symbols
                .iter()
                .filter(same)
                .any(|s| !s.exported && module_names(new, s) == modules)
        {
            return None;
        }
        Some(Self {
            children: child_files(path, new, source, &modules),
            modules,
        })
    }

    pub(super) fn retain_outside(
        &self,
        change: &Renamed,
        caller: &mut langspan_core::PeerCallers,
        deadline: Instant,
    ) {
        let within = |path: &str, children: &[PathBuf]| {
            children
                .iter()
                .any(|child| Path::new(path).starts_with(child))
        };
        caller.paths.retain(|path| {
            !within(path, &self.children) && (path != &change.path || !self.modules.is_empty())
        });
        if caller.paths.is_empty() {
            return;
        }
        let Some((_, mut bytes)) = crate::git::observer::regular_content(
            Path::new(&caller.worktree),
            &change.path,
            MAX_SOURCE_BYTES,
            deadline,
        ) else {
            caller.paths.retain(|path| path != &change.path);
            return;
        };
        let Ok(peer) = langspan_graph::extract(Language::Rust, &bytes) else {
            return;
        };
        let children = child_files(&change.path, &peer, &bytes, &self.modules);
        caller.paths.retain(|path| !within(path, &children));
        if caller.paths.contains(&change.path)
            && let Some((name, parents)) = self.modules.split_last()
        {
            for module in peer
                .symbols
                .iter()
                .filter(|m| m.kind == SymbolKind::Module && m.name == *name)
            {
                if module_names(&peer, module) == parents
                    && let Some(body) = bytes.get_mut(module.bytes.clone())
                {
                    body.fill(b' ');
                }
            }
            let outside = langspan_graph::extract(Language::Rust, &bytes)
                .is_ok_and(|rest| rest.references.iter().any(|r| r.name == change.name));
            caller.paths.retain(|path| path != &change.path || outside);
        }
    }
}
