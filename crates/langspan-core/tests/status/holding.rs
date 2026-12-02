//! Default status must show every holder when the live records fit the budget.
use super::{NOW, base, lease, session, size};
use langspan_core::{LeaseStatus, Workspace, restore_status, shrink_status, status_view};
use proptest::prelude::*;

fn check_holders(holders: usize, signatures: usize, old_worktrees: usize, budget: Option<usize>) {
    let mut state = base();
    for index in 0..holders {
        let id = format!("agent-{index}");
        session(&mut state, &id, Some(NOW));
        langspan_core::StatusRecord::Lease {
            key: id.clone(),
            lease: lease(&id, &id, LeaseStatus::Active),
        }
        .apply(&mut state)
        .unwrap();
    }
    let (essential, counts) = status_view(&state, NOW);
    // Allow room to name both omitted fields. Each holder, admission and active
    // workspace must still fit without any discretionary history.
    let budget = budget.unwrap_or_else(|| size(&essential, &counts) + 64);
    assert!(size(&essential, &counts) + 64 <= budget);
    for (key, mut activity) in state.activity().clone() {
        activity.inflight_told = (0..signatures).map(|n| format!("{n:064x}")).collect();
        langspan_core::StatusRecord::Activity { key, activity }
            .apply(&mut state)
            .unwrap();
    }
    for index in 0..old_worktrees {
        let id = format!("old-{index}");
        langspan_core::StatusRecord::Workspace {
            key: id.as_str().into(),
            workspace: Workspace {
                workspace_id: id.as_str().into(),
                root: format!("/repos/worktrees/{id}"),
                verified_overlaps: Vec::new(),
            },
        }
        .apply(&mut state)
        .unwrap();
    }
    let (mut view, mut summary) = status_view(&state, NOW);
    shrink_status(&mut view, &mut summary, |v, s| size(v, s) <= budget);
    assert!(size(&view, &summary) <= budget, "frame exceeds {budget}");
    assert_eq!(
        view.leases(),
        essential.leases(),
        "an active admission disappeared"
    );
    assert_eq!(
        view.sessions(),
        essential.sessions(),
        "a current holder disappeared"
    );
    assert_eq!(summary.omitted_open, 0);
    assert_eq!(view.workspaces().get("w"), essential.workspaces().get("w"));
    restore_status(
        &mut view,
        &mut summary,
        &state,
        &["workspaces", "activity.inflight_told"],
    );
    assert_eq!(view.workspaces(), state.workspaces());
    assert_eq!(view.activity(), state.activity());
}

#[test]
fn one_holders_signature_never_displaces_its_admission() {
    check_holders(1, 1, 0, None);
}

#[test]
fn a_real_page_budget_keeps_ten_holders_in_one_checkout() {
    check_holders(10, 100, 300, Some(48 * 1024));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]
    #[test]
    fn history_never_displaces_holders_that_fit(
        holders in 1usize..9, signatures in 0usize..65, old_worktrees in 0usize..161,
        real_page in any::<bool>()
    ) {
        check_holders(holders, signatures, old_worktrees, real_page.then_some(48 * 1024));
    }
}

#[test]
fn one_old_checkout_never_displaces_a_current_holder() {
    check_holders(1, 0, 1, None);
}
