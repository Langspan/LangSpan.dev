use crate::lex::{self, Keep, PATCH_MARK, strip};
use crate::paths::{named_paths, normpath};
use crate::py::{self, finds, read_text, repr};
use crate::re;
use crate::source::Source;
use crate::tables::{Namespaces, load_crate_rows, load_module_map, load_namespaces};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

pub const LAYERS: [&str; 4] = ["utility", "infrastructure", "application", "interface"];
pub const NAMESPACES: &str = "scripts/ratchets/namespaces.tsv";
pub const ARCHITECTURE: &str = "docs/architecture.md";
pub const MAX_DEPTH: usize = 3;
pub type Edges = BTreeMap<String, BTreeSet<String>>;
pub type Debt = BTreeMap<String, BTreeMap<String, String>>;

pub struct Workspace {
    pub root: String,
    pub order: Vec<String>,
    pub sources: HashMap<String, Source>,
    pub crate_of: HashMap<String, String>,
    pub test_sources: Vec<(String, Source)>,
    pub root_crate: String,
    pub paths: Vec<String>,
    pub roles: BTreeMap<String, String>,
    pub ns: Option<Namespaces>,
    pub modules: BTreeSet<String>,
    pub aliases: BTreeMap<String, Vec<String>>,
    used: RefCell<BTreeSet<String>>,
    edges: OnceCell<Edges>,
    layers: RefCell<HashMap<String, Option<String>>>,
}

pub fn crate_name(manifest: &Path) -> Result<String, String> {
    let text = read_text(manifest)?;
    let found = re!(r#"(?ms)^\[package\][^\[]*?^name\s*=\s*"([^"]+)""#).captures(&text);
    match found {
        Some(c) => Ok(c[1].to_string()),
        None => Err(format!(
            "{}: no [package] name; the checker needs one per crate",
            manifest.to_string_lossy()
        )),
    }
}

pub fn walk(root: &Path, rel: &str, skip: &dyn Fn(&str, &str) -> bool, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(root.join(rel)) else {
        return;
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let full = entry.path();
        if full.is_dir() {
            if !entry.file_type().is_ok_and(|t| t.is_symlink()) {
                dirs.push(name);
            }
        } else {
            files.push(name);
        }
    }
    files.sort();
    dirs.sort();
    out.extend(files.iter().map(|f| join_rel(rel, f)));
    for d in dirs {
        if !skip(rel, &d) {
            walk(root, &join_rel(rel, &d), skip, out);
        }
    }
}

pub fn join_rel(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        name.to_string()
    } else {
        format!("{rel}/{name}")
    }
}

pub fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}

pub fn module_path(path: &str) -> Vec<String> {
    let inner = path.get(4..path.len().saturating_sub(3)).unwrap_or("");
    let mut parts: Vec<String> = inner.split('/').map(str::to_string).collect();
    if parts.last().is_some_and(|p| p == "mod") {
        parts.pop();
    }
    if parts == ["lib"] { Vec::new() } else { parts }
}

pub fn list_crates(root: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(py::join(root, "crates")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            out.push(name);
        }
    }
    out.sort();
    out
}

fn no_skip(_: &str, _: &str) -> bool {
    false
}

impl Workspace {
    pub fn new(root: &str) -> Result<Workspace, String> {
        let mut dirs = vec![String::new()];
        for d in list_crates(root) {
            if py::join(root, &format!("crates/{d}/Cargo.toml")).is_file() {
                dirs.push(format!("crates/{d}"));
            }
        }
        let root_crate = crate_name(&py::join(root, "Cargo.toml"))?;
        let mut ws = Workspace {
            root: root.to_string(),
            order: Vec::new(),
            sources: HashMap::new(),
            crate_of: HashMap::new(),
            test_sources: Vec::new(),
            root_crate,
            paths: Vec::new(),
            roles: BTreeMap::new(),
            ns: None,
            modules: BTreeSet::new(),
            aliases: BTreeMap::new(),
            used: RefCell::new(BTreeSet::new()),
            edges: OnceCell::new(),
            layers: RefCell::new(HashMap::new()),
        };
        let mut tests: HashSet<String> = HashSet::new();
        let mut test_dirs: Vec<String> = Vec::new();
        for d in &dirs {
            let krate = crate_name(&py::join(root, &join_rel(d, "Cargo.toml")))?;
            let mut files = Vec::new();
            walk(Path::new(root), &join_rel(d, "src"), &no_skip, &mut files);
            for path in files.into_iter().filter(|f| f.ends_with(".rs")) {
                let text = read_text(&py::join(root, &path))?;
                let source = Source::new(&text);
                if krate == ws.root_crate {
                    ws.paths.push(path.clone());
                    ws.role_mark(&path, &text)?;
                }
                let file = path.rsplit('/').next().unwrap_or("");
                let parent = if ["lib.rs", "main.rs", "mod.rs"].contains(&file) {
                    dirname(&path).to_string()
                } else {
                    path[..path.len() - 3].to_string()
                };
                for (scope, name) in &source.test_path_attrs {
                    let base = if scope.is_empty() {
                        dirname(&path)
                    } else {
                        parent.as_str()
                    };
                    let mut joined = base.to_string();
                    for part in scope.iter().chain(std::iter::once(name)) {
                        joined = if part.starts_with('/') {
                            part.clone()
                        } else {
                            join_rel(&joined, part)
                        };
                    }
                    tests.insert(normpath(&joined));
                }
                test_dirs.extend(
                    source
                        .test_module_dirs
                        .iter()
                        .map(|n| format!("{parent}/{n}/")),
                );
                for name in &source.test_modules {
                    tests.insert(format!("{parent}/{name}.rs"));
                    tests.insert(format!("{parent}/{name}/mod.rs"));
                }
                if !ws.sources.contains_key(&path) {
                    ws.order.push(path.clone());
                }
                ws.sources.insert(path.clone(), source);
                ws.crate_of.insert(path, krate.clone());
            }
        }
        let order = std::mem::take(&mut ws.order);
        for path in order {
            if tests.contains(&path) || test_dirs.iter().any(|d| path.starts_with(d.as_str())) {
                if let Some(source) = ws.sources.remove(&path) {
                    ws.test_sources.push((path.clone(), source));
                }
                ws.crate_of.remove(&path);
            } else {
                ws.order.push(path);
            }
        }
        ws.ns = load_namespaces(root)?;
        if let Some(ns) = &ws.ns {
            ws.roles
                .extend(ns.roles.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        ws.modules = ws
            .order
            .iter()
            .filter(|p| ws.in_src(p))
            .filter_map(|p| module_path(p).first().cloned())
            .collect();
        let lib = ws.sources.get("src/lib.rs").map_or("", |s| s.text.as_str());
        let alias_re =
            re!(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?use\s+(\w+(?:::\w+)+)(?:\s+as\s+(\w+))?\s*;");
        let mut aliases = BTreeMap::new();
        for m in finds(alias_re, lib, 0) {
            let segs: Vec<String> = m[1].split("::").map(str::to_string).collect();
            if ws.modules.contains(&segs[0]) {
                let key = m
                    .get(2)
                    .map_or_else(|| segs[segs.len() - 1].clone(), |g| g.as_str().to_string());
                aliases.insert(key, segs);
            }
        }
        ws.aliases = aliases;
        Ok(ws)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Source)> {
        self.order
            .iter()
            .filter_map(|p| self.sources.get(p).map(|s| (p, s)))
    }

    pub fn sorted(&self) -> Vec<(&String, &Source)> {
        let mut all: Vec<_> = self.iter().collect();
        all.sort_by(|a, b| a.0.cmp(b.0));
        all
    }

    pub fn crate_of(&self, path: &str) -> &str {
        self.crate_of.get(path).map_or("", String::as_str)
    }

    fn in_src(&self, path: &str) -> bool {
        self.crate_of.get(path) == Some(&self.root_crate) && path.starts_with("src/")
    }

    fn role_mark(&mut self, path: &str, text: &str) -> Result<(), String> {
        let Some(m) = re!(r"(?m)^//\s*role:\s*(\S*)\s*$").captures(text) else {
            return Ok(());
        };
        let parts = module_path(path);
        let role = &m[1];
        if !(2..=MAX_DEPTH).contains(&parts.len())
            || !["adapter", "feature", "module"].contains(&role)
        {
            return Err(format!(
                "{path}: a `// role:` marker is `adapter` or `feature`, in src/<namespace>/<file>.rs or src/<namespace>/<sub>/<file>.rs; got {}",
                repr(role)
            ));
        }
        self.roles.insert(parts.join("::"), role.to_string());
        Ok(())
    }

    fn node(&self, segs: &[String]) -> Option<String> {
        if segs.is_empty() || !self.modules.contains(&segs[0]) {
            return None;
        }
        for n in (2..=segs.len().min(MAX_DEPTH)).rev() {
            let candidate = segs[..n].join("::");
            if self.roles.contains_key(&candidate) {
                return Some(candidate);
            }
        }
        Some(segs[0].clone())
    }

    pub fn resolve(&self, segs: &[String], used: bool) -> Option<String> {
        if let Some(first) = segs.first()
            && let Some(alias) = self.aliases.get(first)
        {
            if used {
                self.used.borrow_mut().insert(first.clone());
            }
            let full: Vec<String> = alias.iter().chain(&segs[1..]).cloned().collect();
            return self.node(&full);
        }
        self.node(segs)
    }

    pub fn module_of(&self, path: &str) -> Option<String> {
        if self.in_src(path) {
            self.node(&module_path(path))
        } else {
            None
        }
    }

    pub fn module_root(&self, module: &str) -> Option<String> {
        let base = format!("src/{}", module.replace("::", "/"));
        [format!("{base}.rs"), format!("{base}/mod.rs")]
            .into_iter()
            .find(|p| self.sources.contains_key(p))
    }

    pub fn edges(&self) -> &Edges {
        self.edges.get_or_init(|| {
            let mut edges: Edges = self
                .modules
                .iter()
                .chain(self.roles.keys())
                .map(|n| (n.clone(), BTreeSet::new()))
                .collect();
            for (path, source) in self.iter() {
                let Some(node) = self.module_of(path) else {
                    continue;
                };
                let found = if node == "main" {
                    named_paths(&source.text, None, &[], &["crate", "langspan"], MAX_DEPTH)
                } else {
                    let children = children(&source.text);
                    named_paths(
                        &source.text,
                        Some(&module_path(path)),
                        &children,
                        &["crate"],
                        MAX_DEPTH,
                    )
                };
                for segs in found {
                    if let Some(target) = self.resolve(&segs, true)
                        && target != node
                    {
                        edges.entry(node.clone()).or_default().insert(target);
                    }
                }
            }
            edges
        })
    }

    pub fn layer(&self, module: &str) -> Result<Option<String>, String> {
        if let Some(Some(layer)) = self.ns.as_ref().and_then(|ns| ns.layer.get(module)) {
            return Ok(Some(layer.clone()));
        }
        if let Some(cached) = self.layers.borrow().get(module) {
            return Ok(cached.clone());
        }
        let Some(path) = self.module_root(module) else {
            return Err(format!(
                "{module}: no module root file to read a `// layer:` marker from"
            ));
        };
        let text = read_text(&py::join(&self.root, &path))?;
        let found = re!(r"(?m)^//\s*layer:\s*(\S*)\s*$")
            .captures(&text)
            .map(|c| c[1].to_string());
        if let Some(layer) = &found
            && !LAYERS.contains(&layer.as_str())
        {
            return Err(format!(
                "{path}: unknown layer {} in its `// layer:` marker; use one of {}",
                repr(layer),
                LAYERS.join(", ")
            ));
        }
        self.layers
            .borrow_mut()
            .insert(module.to_string(), found.clone());
        Ok(found)
    }

    fn role(&self, node: &str) -> Option<&str> {
        self.roles.get(node).map(String::as_str)
    }

    fn reason(
        &self,
        a: &str,
        b: &str,
        comp: &HashMap<String, String>,
    ) -> Result<Option<String>, String> {
        let pa = a.split("::").next().unwrap_or("");
        let pb = b.split("::").next().unwrap_or("");
        let la = self.layer(pa)?;
        let lb = self.layer(pb)?;
        let na = if self.role(a) == Some("module") {
            a
        } else {
            pa
        };
        let nb = if self.role(b) == Some("module") {
            b
        } else {
            pb
        };
        let some = |s: &str| Ok(Some(s.to_string()));
        if comp.get(a) == comp.get(b) {
            return some("cycle");
        }
        if a == "graph::index_file" && lb.as_deref() == Some("infrastructure") {
            return some("index format boundary (keep storage and adapter calls in the caller)");
        }
        let ownership = [
            "adopt",
            "commit",
            "formatter",
            "journal",
            "lines",
            "ownership",
        ];
        if a == "hook" && ownership.contains(&pb) && b != "ownership::worktree" {
            return some("ownership boundary (use ownership::worktree)");
        }
        if a == "hook"
            && ["briefing", "recent", "since", "trail"].contains(&pb)
            && b != "briefing::context"
        {
            return some("briefing boundary (use briefing::context)");
        }
        if pa == "ownership"
            && a != "ownership::worktree"
            && (["formatter", "lines"].contains(&pb)
                || ["ownership::formatter", "ownership::lines"].contains(&nb))
        {
            return some("ownership boundary (use ownership::worktree)");
        }
        if ["formatter", "ownership::formatter"].contains(&a)
            && pb == "ownership"
            && b != "ownership::rewrite_hold"
        {
            return some("ownership boundary (request the hold through ownership::rewrite_hold)");
        }
        let hook_ok = [
            "hook",
            "hook_workspace",
            "hosts",
            "regions",
            "ids",
            "text",
            "fs",
        ];
        if pa == "hook" && self.role(a) == Some("adapter") && !hook_ok.contains(&b) {
            return some("hook adapter (use the hook port or the host catalog)");
        }
        let rank = |l: &str| LAYERS.iter().position(|x| *x == l).unwrap_or(0);
        if let (Some(la), Some(lb)) = (&la, &lb)
            && rank(la) < rank(lb)
        {
            return Ok(Some(format!("outward ({la} -> {lb})")));
        }
        if pa == pb && self.role(b) == Some("adapter") && self.role(a) != Some("adapter") {
            return Ok(Some(format!("adapter (a pipeline may not name {b})")));
        }
        let Some(ns) = &self.ns else {
            return Ok(None);
        };
        if na == nb {
            return Ok(None);
        }
        for target in [nb, pb] {
            if let Some(only) = ns.only.get(target)
                && !only.contains(na)
            {
                let names: Vec<&str> = only.iter().map(String::as_str).collect();
                return Ok(Some(format!(
                    "only-list ({target} is imported only from {})",
                    names.join(", ")
                )));
            }
        }
        let target = if ns.allow.contains_key(b) { b } else { nb };
        let allowed = ns.allow.get(target).is_some_and(|s| s.contains(na));
        if let Some(la) = &la
            && Some(la) == lb.as_ref()
            && !allowed
        {
            return Ok(Some(format!(
                "same-layer ({la}, no `allow {na} {target}` row)"
            )));
        }
        Ok(None)
    }

    pub fn debt(&self) -> Result<Debt, String> {
        let edges = self.edges();
        let comp = components(edges);
        for module in &self.modules {
            self.layer(module)?;
        }
        let mut out = Debt::new();
        for (a, targets) in edges {
            for b in targets {
                if let Some(reason) = self.reason(a, b, &comp)? {
                    out.entry(a.clone()).or_default().insert(b.clone(), reason);
                }
            }
        }
        Ok(out)
    }

    pub fn src_top_levels(&self) -> BTreeMap<String, String> {
        let mut tops = BTreeMap::new();
        for path in &self.paths {
            let parts: Vec<&str> = path.split('/').collect();
            let name = if parts.len() == 2 {
                &parts[1][..parts[1].len() - 3]
            } else {
                parts[1]
            };
            if name != "lib" && name != "main" && !tops.contains_key(name) {
                tops.insert(
                    name.to_string(),
                    self.module_root(name).unwrap_or_else(|| path.clone()),
                );
            }
        }
        let src = py::join(&self.root, "src");
        if let Ok(entries) = std::fs::read_dir(&src) {
            let mut names: Vec<String> = entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            for entry in names {
                if !entry.starts_with('.')
                    && src.join(&entry).is_dir()
                    && !tops.contains_key(&entry)
                {
                    tops.insert(entry.clone(), format!("src/{entry}"));
                }
            }
        }
        tops
    }

    pub fn layout(&self) -> Result<Vec<String>, String> {
        let mut failures = Vec::new();
        let host_counts = load_crate_rows(&self.root, "scripts/ratchets/hook-identities.tsv")?;
        let patch_counts = load_crate_rows(&self.root, "scripts/ratchets/patch-directives.tsv")?;
        for path in &self.paths {
            let parts: Vec<&str> = path.split('/').collect();
            if parts.len() > MAX_DEPTH + 1 {
                failures.push(format!(
                    "{path}: deeper than src/<namespace>/<sub>/<file>.rs; move it up into {}/",
                    parts[..MAX_DEPTH].join("/")
                ));
            }
        }
        let tops = self.src_top_levels();
        if let Some(ns) = &self.ns {
            failures.extend(self.namespace_failures(ns, &tops)?);
        }
        for path in &self.paths {
            failures.extend(self.file_layout(path, &host_counts, &patch_counts)?);
        }
        let mut tests = Vec::new();
        walk(Path::new(&self.root), "tests", &no_skip, &mut tests);
        for path in tests.iter().filter(|p| p.ends_with(".rs")) {
            let text = strip(&read_text(&py::join(&self.root, path))?, lex::PLAIN);
            for segs in named_paths(&text, None, &[], &["langspan"], MAX_DEPTH) {
                self.resolve(&segs, true);
            }
        }
        let used = self.used.borrow();
        for (name, segs) in &self.aliases {
            if !used.contains(name) {
                failures.push(format!(
                    "src/lib.rs: compatibility alias {name} ({}) has no users; delete it",
                    segs.join("::")
                ));
            }
        }
        Ok(failures)
    }

    fn namespace_failures(
        &self,
        ns: &Namespaces,
        tops: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, String> {
        let mut failures = Vec::new();
        for (name, path) in tops.iter().filter(|t| !ns.layer.contains_key(t.0)) {
            failures.push(format!(
                "{path}: {name} is not a namespace in {NAMESPACES}; move it into a namespace (git mv, with a re-export in lib.rs's compatibility block) or add a `namespace {name} LAYER` row"
            ));
        }
        for name in ns.layer.keys().filter(|n| !tops.contains_key(*n)) {
            failures.push(format!(
                "{NAMESPACES}: namespace {name} has no src/{name}.rs or src/{name}/mod.rs; delete its rows"
            ));
        }
        if let Some((names, holds)) = load_module_map(&self.root)? {
            for (name, path) in tops.iter().filter(|t| ns.layer.contains_key(t.0)) {
                let listed = match names.get(name) {
                    Some(Some(l)) if !l.is_empty() => Some(l.clone()),
                    _ => holds.get(name).cloned().flatten().filter(|l| !l.is_empty()),
                };
                let layer = ns.layer.get(name).cloned().flatten();
                let wrong = match (&listed, &layer) {
                    (None, _) => true,
                    (Some(l), Some(want)) => l != want,
                    (Some(_), None) => false,
                };
                if wrong {
                    let within = layer
                        .map(|l| format!(" in the {l} layer"))
                        .unwrap_or_default();
                    failures.push(format!(
                        "{path}: {ARCHITECTURE}'s module map doesn't place {name}{within}; move it into a namespace the table lists, or add it to the table"
                    ));
                }
            }
        }
        for role in ns.roles.keys().filter(|r| self.module_root(r).is_none()) {
            failures.push(format!(
                "{NAMESPACES}: role {role} has no src/{}.rs; delete its row",
                role.replace("::", "/")
            ));
        }
        Ok(failures)
    }

    fn file_layout(
        &self,
        path: &str,
        host_counts: &BTreeMap<String, i64>,
        patch_counts: &BTreeMap<String, i64>,
    ) -> Result<Vec<String>, String> {
        let mut failures = Vec::new();
        let raw = read_text(&py::join(&self.root, path))?;
        let text = strip(&raw, lex::PLAIN);
        let module = module_path(path);
        let hook = module.first().is_some_and(|m| m == "hook");
        let adapter = self
            .module_of(path)
            .is_some_and(|n| self.role(&n) == Some("adapter"));
        if let Some(source) = self.sources.get(path).filter(|_| hook) {
            if adapter {
                let marked = source.production_of(&strip(
                    &raw,
                    Keep {
                        patch: true,
                        ..lex::PLAIN
                    },
                ));
                let count = marked.bytes().filter(|&c| c == PATCH_MARK).count() as i64;
                if count > patch_counts.get(path).copied().unwrap_or(0) {
                    let sites: Vec<String> = marked
                        .split('\n')
                        .enumerate()
                        .filter(|l| l.1.as_bytes().contains(&PATCH_MARK))
                        .map(|l| (l.0 + 1).to_string())
                        .collect();
                    failures.push(format!(
                        "{path}:{}: parse patch text through crate::regions::patch",
                        sites.join(", ")
                    ));
                }
            } else {
                let marked = source.production_of(&strip(
                    &raw,
                    Keep {
                        hosts: true,
                        ..lex::PLAIN
                    },
                ));
                let identity = re!(
                    r"\x03|\b[A-Z]\w*\s*::\s*(?:ClaudeCode|Codex|Cursor|Gemini|Antigravity|Hermes)\b|\bVendor\s*::\s*[\{*]|\b(?:CLAUDE_CODE|CODEX|CURSOR|GEMINI|ANTIGRAVITY|HERMES)_(?:HOST|SOURCE)\b|\b(?:claude_code|codex|cursor|antigravity|hermes)\s*::\s*SOURCE\b"
                );
                let lines: Vec<String> = finds(identity, &marked, 0)
                    .iter()
                    .map(|m| {
                        (py::count_nl(&marked, m.get(0).map_or(0, |x| x.start())) + 1).to_string()
                    })
                    .collect();
                if lines.len() as i64 > host_counts.get(path).copied().unwrap_or(0) {
                    failures.push(format!(
                        "{path}:{}: get host identity from the host catalog; interpret host-specific events in the adapter",
                        lines.join(", ")
                    ));
                }
            }
        }
        if module.first().is_some_and(|m| m == "swarm") && re!(r"\.\s*exec\s*\(").is_match(&text) {
            failures.push(format!("{path}: move interactive exec to the tmux adapter"));
        }
        if [
            "src/cli/swarm.rs",
            "src/cli/setup/native.rs",
            "src/cli/swarm_control/swarm.rs",
        ]
        .contains(&path)
            && named_paths(&text, Some(&module), &[], &["crate", "langspan"], 2)
                .iter()
                .any(|p| p[0] == "tmux")
        {
            failures.push(format!("{path}: request terminal handoff through swarm"));
        }
        if hook
            && re!(r"\b(SwarmGet|ObserveSwarm|SwarmMemberState|SwarmMemberRebound)\b")
                .is_match(&text)
        {
            failures.push(format!(
                "{path}: report member and pane through SwarmAttach"
            ));
        }
        let found = if module == ["main"] {
            named_paths(&text, None, &[], &["crate", "langspan"], MAX_DEPTH)
        } else {
            let mut kids = children(&text);
            if module.is_empty() {
                kids.extend(self.aliases.keys().cloned());
            }
            named_paths(&text, Some(&module), &kids, &["crate"], MAX_DEPTH)
        };
        for segs in found {
            self.resolve(&segs, true);
        }
        Ok(failures)
    }
}

pub fn children(text: &str) -> Vec<String> {
    finds(
        re!(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;"),
        text,
        0,
    )
    .iter()
    .map(|m| m[1].to_string())
    .collect()
}

pub fn components(edges: &Edges) -> HashMap<String, String> {
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut low: HashMap<&str, usize> = HashMap::new();
    let mut stack: Vec<&str> = Vec::new();
    let mut on: HashSet<&str> = HashSet::new();
    let mut comp = HashMap::new();
    let mut counter = 0;
    let empty = BTreeSet::new();
    let targets = |n: &str| {
        edges
            .get(n)
            .unwrap_or(&empty)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    };
    for root in edges.keys().map(String::as_str) {
        if index.contains_key(root) {
            continue;
        }
        let mut work: Vec<(&str, Vec<&str>, usize)> = vec![(root, targets(root), 0)];
        index.insert(root, counter);
        low.insert(root, counter);
        counter += 1;
        stack.push(root);
        on.insert(root);
        while let Some(top) = work.last_mut() {
            let v = top.0;
            if top.2 < top.1.len() {
                let w = top.1[top.2];
                top.2 += 1;
                if !index.contains_key(w) {
                    index.insert(w, counter);
                    low.insert(w, counter);
                    counter += 1;
                    stack.push(w);
                    on.insert(w);
                    work.push((w, targets(w), 0));
                } else if on.contains(w) {
                    let lw = index[w];
                    let lv = low[v];
                    low.insert(v, lv.min(lw));
                }
                continue;
            }
            work.pop();
            if let Some(parent) = work.last() {
                let (p, lv) = (parent.0, low[v]);
                let lp = low[p];
                low.insert(p, lp.min(lv));
            }
            if low[v] == index[v] {
                while let Some(w) = stack.pop() {
                    on.remove(w);
                    comp.insert(w.to_string(), v.to_string());
                    if w == v {
                        break;
                    }
                }
            }
        }
    }
    comp
}
