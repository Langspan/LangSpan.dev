//! Historical status frame regression from issue #888.
use langspan_core::{
    Command, Event, Outcome, State, StatusSummary, apply, decide, restore_status, shrink_status,
    status_view,
};
use proptest::prelude::*;

const PAGE_BYTES: usize = 48 * 1024;

fn booted() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    state
}

fn failed_observation(state: &mut State, index: usize, detail: &str) {
    let workspace_id = format!("w{index:03}");
    let commands = [
        Command::WorkspaceRegister {
            root: format!("/repos/{workspace_id}"),
            workspace_id: workspace_id.clone(),
        },
        Command::ObserveScan {
            workspace_id,
            failure: Some(detail.to_owned()),
            coverage: None,
        },
    ];
    for (step, command) in commands.into_iter().enumerate() {
        let result = decide(state, &command, &format!("p{index}-{step}"), 10);
        assert!(!matches!(result.outcome, Outcome::Error { .. }));
        for event in result.events {
            apply(state, &event).unwrap();
        }
    }
}

fn bytes(state: &State, summary: &StatusSummary) -> usize {
    serde_json::to_vec(&(state, summary)).unwrap().len()
}

fn fits_and_restores(state: &State, budget: usize) {
    let (mut view, mut summary) = status_view(state, 20);
    let initially_fits = bytes(&view, &summary) <= budget;
    shrink_status(&mut view, &mut summary, |view, summary| {
        bytes(view, summary) <= budget
    });
    assert!(
        bytes(&view, &summary) <= budget,
        "status exceeds {budget} bytes"
    );
    if summary.omitted.iter().any(|name| name == "scan_failures") {
        assert!(!initially_fits);
        assert!(view.scan_failures().is_empty());
        let previous_summary = summary.clone();
        restore_status(&mut view, &mut summary, state, &[]);
        assert!(view.scan_failures().is_empty());
        assert_eq!(summary, previous_summary);
        restore_status(&mut view, &mut summary, state, &["scan_failures"]);
        assert!(!summary.omitted.iter().any(|name| name == "scan_failures"));
    }
    assert_eq!(view.scan_failures(), state.scan_failures());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]
    #[test]
    fn status_fits_and_each_scan_diagnostic_is_present_or_recoverable(
        count in 0usize..33, width in 1usize..=200, symbol in prop_oneof![Just('x'), Just('λ'), Just('🦀')],
        budget in prop_oneof![1024usize..16384, Just(PAGE_BYTES)]
    ) {
        let mut state = booted();
        let detail: String = std::iter::repeat_n(symbol, width).collect();
        for index in 0..count { failed_observation(&mut state, index, &detail); }
        fits_and_restores(&state, budget);
    }
}

#[test]
fn first_oversized_200_character_ascii_prefix_fits_the_production_budget() {
    let mut state = booted();
    let detail = "x".repeat(200);
    for index in 0..152 {
        failed_observation(&mut state, index, &detail);
    }
    fits_and_restores(&state, PAGE_BYTES);
    failed_observation(&mut state, 152, &detail);
    assert_eq!(state.scan_failures().len(), 153);
    fits_and_restores(&state, PAGE_BYTES);
}

#[test]
fn six_short_unicode_diagnostics_fit_or_remain_recoverable() {
    let mut state = booted();
    for index in 0..6 {
        failed_observation(&mut state, index, &"🦀".repeat(35));
    }
    fits_and_restores(&state, 1024);
}
