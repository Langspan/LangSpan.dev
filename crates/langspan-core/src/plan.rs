//! Planned work split into independent groups (roadmap B18, issue #34).
//!
//! The rules alone: which units of a plan must be done together, why, and
//! which of their files a live admission already holds. Every input is given
//! by the caller; nothing here reads the index, the state, a clock or a
//! file. The daemon supplies `links` from the source index and `live` from
//! its admissions, and passes the index coverage through unchanged.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{CoreError, error};

/// Units one plan may hold.
pub const MAX_PLAN_UNITS: usize = 32;
/// Paths one unit may name.
pub const MAX_PLAN_PATHS: usize = 64;
/// Symbols one unit may name.
pub const MAX_PLAN_SYMBOLS: usize = 64;

/// One piece of planned work: the files it will change and the names it
/// will change in them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanUnit {
    pub id: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub symbols: Vec<String>,
}

/// From the index: `to` mentions `name`, which `from` exports.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanLink {
    pub from: String,
    pub to: String,
    pub name: String,
}

/// From the admissions: `holder` holds `path` now.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveClaim {
    pub path: String,
    pub holder: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanReason {
    SameFile,
    Mentions,
}

/// Why two units are in one group. For `mentions`, `from` changes a file
/// exporting `name` and `to` edits a file that mentions it; for `same_file`
/// `name` is the shared path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanEdge {
    pub from: String,
    pub to: String,
    pub reason: PlanReason,
    pub name: String,
}

/// A unit's file that a live admission already holds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanLive {
    pub unit: String,
    pub path: String,
    pub holder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkPlan {
    /// Units that can be worked at the same time apart from each other,
    /// each group in the order the units were given; a group's members
    /// depend on each other.
    pub groups: Vec<Vec<String>>,
    pub edges: Vec<PlanEdge>,
    pub live: Vec<PlanLive>,
}

fn check(units: &[PlanUnit]) -> Result<(), CoreError> {
    let invalid = |msg: String| error("invalid_plan", &msg);
    if units.is_empty() || units.len() > MAX_PLAN_UNITS {
        return Err(invalid(format!(
            "a plan takes 1 to {MAX_PLAN_UNITS} units; this one has {}",
            units.len()
        )));
    }
    let mut ids = BTreeSet::new();
    for unit in units {
        if unit.id.trim().is_empty() || !ids.insert(unit.id.as_str()) {
            return Err(invalid(format!(
                "unit ids must be non-empty and unique; fix {:?}",
                unit.id
            )));
        }
        if unit.paths.len() > MAX_PLAN_PATHS || unit.symbols.len() > MAX_PLAN_SYMBOLS {
            return Err(invalid(format!(
                "unit {:?} names more than {MAX_PLAN_PATHS} paths or {MAX_PLAN_SYMBOLS} symbols; split it",
                unit.id
            )));
        }
    }
    Ok(())
}

/// Split `units` into groups with no shared file and no one-hop mention
/// between them.
pub fn plan_work(
    units: &[PlanUnit],
    links: &[PlanLink],
    live: &[LiveClaim],
) -> Result<WorkPlan, CoreError> {
    check(units)?;
    let mut owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for unit in units {
        for path in &unit.paths {
            let owned = owners.entry(path.as_str()).or_default();
            if !owned.contains(&unit.id.as_str()) {
                owned.push(unit.id.as_str());
            }
        }
    }
    let mut sets: Vec<BTreeSet<&str>> = units
        .iter()
        .map(|unit| BTreeSet::from([unit.id.as_str()]))
        .collect();
    let mut edges = Vec::new();
    let mut seen: BTreeSet<(&str, &str, u8, &str)> = BTreeSet::new();
    let mut link_units = |a, b, reason: PlanReason, name| {
        if a == b {
            return;
        }
        if let (Some(at), Some(other)) = (
            sets.iter().position(|s| s.contains(a)),
            sets.iter().position(|s| s.contains(b)),
        ) && at != other
        {
            let moved = sets.remove(at.max(other));
            if let Some(set) = sets.get_mut(at.min(other)) {
                set.extend(moved);
            }
        }
        if seen.insert((a, b, reason as u8, name)) {
            edges.push(PlanEdge {
                from: a.to_owned(),
                to: b.to_owned(),
                reason,
                name: name.to_owned(),
            });
        }
    };
    for (path, at) in &owners {
        for (n, a) in at.iter().enumerate() {
            for b in at.iter().skip(n + 1) {
                link_units(a, b, PlanReason::SameFile, path);
            }
        }
    }
    for link in links {
        for a in owners.get(link.from.as_str()).into_iter().flatten() {
            for b in owners.get(link.to.as_str()).into_iter().flatten() {
                link_units(a, b, PlanReason::Mentions, link.name.as_str());
            }
        }
    }
    // Merging always keeps the lower index, so `sets` stays ordered by each
    // group's first unit.
    let groups = sets
        .into_iter()
        .map(|set| {
            units
                .iter()
                .filter(|unit| set.contains(unit.id.as_str()))
                .map(|unit| unit.id.clone())
                .collect()
        })
        .collect();
    let mut held = Vec::new();
    for unit in units {
        for path in &unit.paths {
            for claim in live.iter().filter(|claim| &claim.path == path) {
                held.push(PlanLive {
                    unit: unit.id.clone(),
                    path: path.clone(),
                    holder: claim.holder.clone(),
                });
            }
        }
    }
    Ok(WorkPlan {
        groups,
        edges,
        live: held,
    })
}
