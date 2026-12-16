use langspan::tui::{App, fixtures, frame};
use proptest::prelude::*;

fn check_copy(text: &str) {
    let lower = text.to_ascii_lowercase();
    for word in lower.split(|c: char| !c.is_alphanumeric() && c != '-') {
        assert!(
            !matches!(
                word,
                "wcp"
                    | "session"
                    | "sessions"
                    | "lease"
                    | "leases"
                    | "handoff"
                    | "handoffs"
                    | "oid"
                    | "one-way"
                    | "two-way"
            ),
            "{text}"
        );
    }
    for phrase in ["gate receipt", "0 need you", "0 needs you"] {
        assert!(!lower.contains(phrase), "{text}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn every_fixture_fits_any_terminal_and_keeps_plain_copy(
        fixture in 0..fixtures::all().len(),
        unavailable in any::<bool>(),
        columns in 0u16..=160,
        rows in 0u16..=48,
    ) {
        let mut app = App::with_env(None, None);
        app.fixture = fixture;
        app.unavailable = unavailable;
        let text = frame(&app, columns, rows);
        prop_assert!(text.lines().count() <= usize::from(rows), "{}", text);
        prop_assert!(
            text.lines().all(|line| line.chars().count() <= usize::from(columns)),
            "{}",
            text
        );
        check_copy(&text);
    }
}
