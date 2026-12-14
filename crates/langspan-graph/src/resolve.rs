//! Import targets resolved to workspace paths (roadmap D3).
//!
//! By path alone: the target as written, the importing file's path and
//! whether a candidate file is one the workspace holds. No configuration
//! file, package manifest, search path or type is read. Go, Java, C# and
//! Swift name packages, namespaces or modules, and are never resolved here.

use crate::Language;

/// TypeScript and JavaScript extensions, in the order a bare relative
/// specifier tries them.
const SCRIPT: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// The workspace file an import of `target`, written in the workspace file
/// `importer`, names: the first candidate for which `exists` holds. `exists`
/// is asked only about relative paths without empty, `.` or `..` parts.
pub fn resolve_import(
    importer: &str,
    target: &str,
    mut exists: impl FnMut(&str) -> bool,
) -> Option<String> {
    let candidates = match Language::for_path(importer)? {
        Language::TypeScript | Language::Tsx => script(importer, target),
        Language::Python => python(importer, target),
        Language::Rust => return rust(importer, target, &mut exists, false),
        Language::C | Language::CHeader | Language::Cpp | Language::CppHeader
            if !target.starts_with('<') =>
        {
            return joined(directory(importer), target).filter(|c| exists(c));
        }
        Language::Php if target.starts_with('.') => {
            return joined(directory(importer), target).filter(|c| exists(c));
        }
        Language::Ruby if target.starts_with('.') => {
            return joined(directory(importer), target)
                .map(|p| {
                    if p.ends_with(".rb") {
                        p
                    } else {
                        format!("{p}.rb")
                    }
                })
                .filter(|c| exists(c));
        }
        Language::Kotlin => kotlin(importer, target),
        _ => Vec::new(),
    };
    candidates.into_iter().find(|candidate| exists(candidate))
}

fn is_ident(segment: &str) -> bool {
    !segment.is_empty() && segment.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn directory(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    parts.pop();
    parts
}

/// `directory(importer)` and each ancestor directory up to the workspace root.
fn ancestors(importer: &str) -> impl Iterator<Item = Vec<&str>> {
    let mut dir = Some(directory(importer));
    std::iter::from_fn(move || {
        let current = dir.clone()?;
        if dir.as_mut().and_then(Vec::pop).is_none() {
            dir = None;
        }
        Some(current)
    })
}

/// `parts` joined after applying each `.` and `..` of `relative`.
/// `None` above the workspace root or for control characters or backslashes.
fn joined<'a>(mut parts: Vec<&'a str>, relative: &'a str) -> Option<String> {
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ if part.chars().any(|c| c.is_control() || c == '\\') => return None,
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn kotlin(importer: &str, target: &str) -> Vec<String> {
    let segments: Vec<&str> = target.split('.').collect();
    if !segments.iter().all(|s| is_ident(s)) {
        return Vec::new();
    }
    let file = format!("{}.kt", segments.join("/"));
    ancestors(importer)
        .filter_map(|root| joined(root, &file))
        .collect()
}

fn script(importer: &str, target: &str) -> Vec<String> {
    if !matches!(target, "." | "..") && !target.starts_with("./") && !target.starts_with("../") {
        return Vec::new();
    }
    let Some(base) = joined(directory(importer), target) else {
        return match joined(directory(importer), &format!("{target}/index")).as_deref() {
            Some("index") => SCRIPT.iter().map(|ext| format!("index.{ext}")).collect(),
            _ => Vec::new(),
        };
    };
    let mut candidates = Vec::new();
    let file = base.rsplit('/').next().unwrap_or(&base);
    if let Some((stem, extension)) = base.rsplit_once('.')
        && file.contains('.')
        && SCRIPT.contains(&extension)
    {
        candidates.push(base.clone());
        let emitted_from: &[&str] = match extension {
            "js" => &["ts", "tsx"],
            "jsx" => &["tsx"],
            "mjs" => &["mts"],
            "cjs" => &["cts"],
            _ => &[],
        };
        candidates.extend(emitted_from.iter().map(|ts| format!("{stem}.{ts}")));
    }
    candidates.extend(SCRIPT.iter().map(|ext| format!("{base}.{ext}")));
    candidates.extend(SCRIPT.iter().map(|ext| format!("{base}/index.{ext}")));
    candidates
}

fn python_module(base: &str) -> [String; 3] {
    [
        format!("{base}.py"),
        format!("{base}.pyi"),
        format!("{base}/__init__.py"),
    ]
}

fn python(importer: &str, target: &str) -> Vec<String> {
    let target = target.split(" as ").next().unwrap_or(target).trim();
    let rest = target.trim_start_matches('.');
    let dots = target.len() - rest.len();
    let module = rest.replace('.', "/");
    if dots > 0 {
        let mut package = directory(importer);
        if package.len() < dots - 1 {
            return Vec::new();
        }
        package.truncate(package.len() - (dots - 1));
        return match joined(package, &module) {
            Some(base) if !module.is_empty() => python_module(&base).into(),
            Some(base) => vec![format!("{base}/__init__.py")],
            None if module.is_empty() => vec!["__init__.py".into()],
            None => Vec::new(),
        };
    }
    if module.is_empty() {
        return Vec::new();
    }
    ancestors(importer)
        .filter_map(|pkg| joined(pkg, &module))
        .flat_map(|base| python_module(&base))
        .collect()
}

fn rust_module_directory(importer: &str) -> Vec<&str> {
    let mut parts = directory(importer);
    let file = importer.rsplit('/').next().unwrap_or(importer);
    let stem = file.strip_suffix(".rs").unwrap_or(file);
    if !matches!(stem, "mod" | "lib" | "main") && !stem.is_empty() {
        parts.push(stem);
    }
    parts
}

pub fn resolve_direct_import(
    importer: &str,
    target: &str,
    mut exists: impl FnMut(&str) -> bool,
) -> Option<String> {
    if Language::for_path(importer) == Some(Language::Rust) {
        if target
            .split_once('{')
            .is_some_and(|(_, group)| group.contains("::"))
        {
            return None;
        }
        return rust(importer, target, &mut exists, true);
    }
    resolve_import(importer, target, exists)
}

fn rust(
    importer: &str,
    target: &str,
    exists: &mut impl FnMut(&str) -> bool,
    direct: bool,
) -> Option<String> {
    let path = target.split('{').next().unwrap_or(target);
    let path = path
        .split(" as ")
        .next()
        .unwrap_or(path)
        .trim()
        .trim_end_matches('*')
        .trim_end_matches(':');
    let segments: Vec<&str> = path.split("::").map(str::trim).collect();
    if !segments.iter().all(|s| is_ident(s)) {
        return None;
    }
    let mut rest = segments.as_slice();
    let mut crate_root = None;
    let base = if let Some(after) = rest.strip_prefix(&["crate"]) {
        rest = after;
        let first = if importer.rsplit('/').next() == Some("main.rs") {
            ["main.rs", "lib.rs"]
        } else {
            ["lib.rs", "main.rs"]
        };
        let (parts, root) = ancestors(importer).find_map(|parts| {
            let root = first.into_iter().find_map(|name| {
                let path = joined(parts.clone(), name)?;
                exists(&path).then_some(path)
            })?;
            Some((parts, root))
        })?;
        crate_root = Some(root);
        parts
    } else if let Some(after) = rest.strip_prefix(&["self"]) {
        rest = after;
        rust_module_directory(importer)
    } else {
        if direct && rest.first() != Some(&"super") {
            return None;
        }
        let mut parts = rust_module_directory(importer);
        while let Some(after) = rest.strip_prefix(&["super"]) {
            rest = after;
            parts.pop()?;
        }
        parts
    };
    let min_segments = if direct {
        if target.contains('{') || target.ends_with('*') {
            rest.len()
        } else {
            rest.len().saturating_sub(1)
        }
    } else {
        0
    };
    (min_segments.max(1)..=rest.len())
        .rev()
        .find_map(|len| {
            let stem = joined(base.clone(), &rest.get(..len)?.join("/"))?;
            [format!("{stem}.rs"), format!("{stem}/mod.rs")]
                .into_iter()
                .find(|candidate| exists(candidate))
        })
        .or_else(|| crate_root.filter(|_| !direct || target.trim() == "crate::*"))
}
