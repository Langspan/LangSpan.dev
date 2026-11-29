//! `plan_work` (roadmap B18, issue #34): the grouping rules, in-process.

use langspan_core::{
    LiveClaim, MAX_PLAN_PATHS, MAX_PLAN_UNITS, PlanLink, PlanReason, PlanUnit, plan_work,
};

fn unit(id: &str, paths: &[&str]) -> PlanUnit {
    PlanUnit {
        id: id.into(),
        paths: paths.iter().map(|p| (*p).into()).collect(),
        symbols: vec![],
    }
}

fn link(from: &str, to: &str, name: &str) -> PlanLink {
    PlanLink {
        from: from.into(),
        to: to.into(),
        name: name.into(),
    }
}

#[test]
fn units_on_different_files_with_no_mentions_are_in_separate_groups() {
    let plan = plan_work(
        &[unit("ui", &["src/ui.rs"]), unit("net", &["src/net.rs"])],
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(plan.groups, vec![vec!["ui"], vec!["net"]]);
    assert!(plan.edges.is_empty() && plan.live.is_empty());
}

#[test]
fn a_unit_editing_a_file_that_mentions_an_export_is_joined_with_reason_mentions() {
    let plan = plan_work(
        &[
            unit("ui", &["src/ui.rs"]),
            unit("net", &["src/net.rs"]),
            unit("cli", &["src/cli.rs"]),
        ],
        &[link("src/net.rs", "src/cli.rs", "upload")],
        &[],
    )
    .unwrap();
    assert_eq!(plan.groups, vec![vec!["ui"], vec!["net", "cli"]]);
    assert_eq!(plan.edges.len(), 1);
    let edge = &plan.edges[0];
    assert_eq!((edge.from.as_str(), edge.to.as_str()), ("net", "cli"));
    assert_eq!(edge.reason, PlanReason::Mentions);
    assert_eq!(edge.name, "upload");
}

#[test]
fn a_shared_file_joins_units_and_a_chain_joins_transitively() {
    let plan = plan_work(
        &[
            unit("a", &["x.rs"]),
            unit("b", &["x.rs", "y.rs"]),
            unit("c", &["z.rs"]),
            unit("d", &["w.rs"]),
        ],
        &[link("y.rs", "z.rs", "f")],
        &[],
    )
    .unwrap();
    assert_eq!(plan.groups, vec![vec!["a", "b", "c"], vec!["d"]]);
    assert!(
        plan.edges
            .iter()
            .any(|e| e.reason == PlanReason::SameFile && e.name == "x.rs")
    );
}

#[test]
fn a_mention_inside_one_unit_is_not_an_edge() {
    let plan = plan_work(
        &[unit("a", &["x.rs", "y.rs"])],
        &[link("x.rs", "y.rs", "f")],
        &[],
    )
    .unwrap();
    assert!(plan.edges.is_empty());
}

#[test]
fn a_unit_overlapping_a_live_admission_lists_it() {
    let plan = plan_work(
        &[unit("net", &["src/net.rs", "src/other.rs"])],
        &[],
        &[LiveClaim {
            path: "src/net.rs".into(),
            holder: "claude-code.1".into(),
        }],
    )
    .unwrap();
    assert_eq!(plan.live.len(), 1);
    assert_eq!(plan.live[0].unit, "net");
    assert_eq!(plan.live[0].path, "src/net.rs");
    assert_eq!(plan.live[0].holder, "claude-code.1");
}

#[test]
fn bad_plans_are_refused_with_the_fix() {
    let too_many: Vec<PlanUnit> = (0..=MAX_PLAN_UNITS)
        .map(|n| unit(&n.to_string(), &[]))
        .collect();
    assert!(plan_work(&too_many, &[], &[]).is_err());
    assert!(plan_work(&[], &[], &[]).is_err());
    assert!(plan_work(&[unit("a", &[]), unit("a", &[])], &[], &[]).is_err());
    assert!(plan_work(&[unit(" ", &[])], &[], &[]).is_err());
    let paths: Vec<String> = (0..=MAX_PLAN_PATHS).map(|n| format!("f{n}.rs")).collect();
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let error = plan_work(&[unit("a", &refs)], &[], &[]).unwrap_err();
    assert_eq!(error.code, "invalid_plan");
    assert!(error.message.contains("split it"));
}
