use crate::py::{self, is_digits, read_text, repr};
use crate::re;
use crate::ws::{ARCHITECTURE, LAYERS, MAX_DEPTH, NAMESPACES};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Namespaces {
    pub layer: BTreeMap<String, Option<String>>,
    pub allow: BTreeMap<String, BTreeSet<String>>,
    pub only: BTreeMap<String, BTreeSet<String>>,
    pub roles: BTreeMap<String, String>,
}

const ROLES: [&str; 3] = ["adapter", "feature", "module"];

pub fn parse_namespaces(text: &str, place: &str) -> Result<Namespaces, String> {
    let mut ns = Namespaces::default();
    let (mut named, mut role_targets, mut module_names) = (Vec::new(), Vec::new(), Vec::new());
    for (number, line) in text.split('\n').enumerate() {
        let row = py::words(line);
        let at = format!("{place}:{}", number + 1);
        if row.is_empty() || row[0].starts_with('#') {
            continue;
        }
        let role_ok = |name: &str| {
            let depth = name.matches("::").count();
            (1..MAX_DEPTH).contains(&depth) && name.split("::").all(|s| !s.is_empty())
        };
        if row[0] == "namespace" && row.len() == 3 {
            if !LAYERS.contains(&row[2]) && row[2] != "-" {
                return Err(format!(
                    "{at}: unknown layer {}; use one of {}, or -",
                    repr(row[2]),
                    LAYERS.join(", ")
                ));
            }
            ns.layer.insert(
                row[1].to_string(),
                (row[2] != "-").then(|| row[2].to_string()),
            );
        } else if row[0] == "allow" && row.len() == 3 {
            ns.allow
                .entry(row[2].to_string())
                .or_default()
                .insert(row[1].to_string());
            module_names.push((at.clone(), row[1].to_string()));
            if row[2].contains("::") {
                role_targets.push((at, row[2].to_string()));
            } else {
                named.push((at, row[2].to_string()));
            }
        } else if row[0] == "only" && row.len() >= 3 {
            ns.only.insert(
                row[1].to_string(),
                row[2..].iter().map(|s| s.to_string()).collect(),
            );
            module_names.extend(row[1..].iter().map(|n| (at.clone(), n.to_string())));
        } else if row[0] == "role" && row.len() == 3 && role_ok(row[1]) {
            if !ROLES.contains(&row[2]) {
                return Err(format!(
                    "{at}: unknown role {}; use one of {}",
                    repr(row[2]),
                    ROLES.join(", ")
                ));
            }
            ns.roles.insert(row[1].to_string(), row[2].to_string());
            named.push((at, row[1].split("::").next().unwrap_or("").to_string()));
        } else {
            return Err(format!(
                "{at}: expected `namespace NAME LAYER`, `allow FROM TO`, `only TARGET IMPORTER...` or `role NAMESPACE::FILE ROLE`; got {}",
                repr(line)
            ));
        }
    }
    for (at, name) in module_names {
        if !name.contains("::") {
            named.push((at, name));
        } else if ns.roles.get(&name).map(String::as_str) != Some("module") {
            return Err(format!(
                "{at}: {name} must have role module here; name a module or its namespace"
            ));
        }
    }
    for (at, name) in named {
        if !ns.layer.contains_key(&name) && name != "main" {
            return Err(format!(
                "{at}: {name} is not a namespace; add a `namespace {name} LAYER` row"
            ));
        }
    }
    for (at, name) in role_targets {
        if !ns.roles.contains_key(&name) {
            return Err(format!(
                "{at}: {name} has no role; name a declared role or namespace"
            ));
        }
    }
    Ok(ns)
}

pub fn load_namespaces(root: &str) -> Result<Option<Namespaces>, String> {
    let path = py::join(root, NAMESPACES);
    if !path.exists() {
        return Ok(None);
    }
    parse_namespaces(&read_text(&path)?, NAMESPACES).map(Some)
}

pub type ModuleMap = (
    BTreeMap<String, Option<String>>,
    BTreeMap<String, Option<String>>,
);

pub fn load_module_map(root: &str) -> Result<Option<ModuleMap>, String> {
    let path = py::join(root, ARCHITECTURE);
    if !path.is_file() {
        return Ok(None);
    }
    let text = read_text(&path)?;
    let section = text.split_once("\n### Module map\n").map_or("", |p| p.1);
    let (mut names, mut holds) = (BTreeMap::new(), BTreeMap::new());
    let (mut layer, mut rows): (Option<String>, bool) = (None, false);
    for line in section.split('\n') {
        if !line.starts_with('|') {
            if rows {
                break;
            }
            continue;
        }
        rows = true;
        let trimmed = py::strip(line).trim_matches('|');
        let cells: Vec<&str> = trimmed.split('|').map(py::strip).collect();
        if cells.len() != 3 {
            continue;
        }
        let Some(m) = re!(r"^`(\w+)`$").captures(cells[1]) else {
            continue;
        };
        if !cells[0].is_empty() {
            layer = Some(cells[0].to_string());
        }
        names.insert(m[1].to_string(), layer.clone());
        for held in py::finds(re!(r"`(\w+)`"), cells[2], 0) {
            holds
                .entry(held[1].to_string())
                .or_insert_with(|| layer.clone());
        }
    }
    Ok(Some((names, holds)))
}

pub fn load_crate_rows(root: &str, name: &str) -> Result<BTreeMap<String, i64>, String> {
    let path = py::join(root, name);
    let mut out = BTreeMap::new();
    if !path.exists() {
        return Ok(out);
    }
    let text = read_text(&path)?;
    for (number, line) in text.split('\n').enumerate() {
        let row: Vec<&str> = line.split('\t').collect();
        if py::strip(line).is_empty() || line.starts_with('#') {
            continue;
        }
        if row.len() != 2
            || !is_digits(row[1])
            || crate::rules::common::has_embedded_line_break(line)
        {
            return Err(format!(
                "{name}:{}: expected `CRATE N`, tab-separated; got {}",
                number + 1,
                repr(line)
            ));
        }
        out.insert(row[0].to_string(), row[1].parse().unwrap_or(0));
    }
    Ok(out)
}
