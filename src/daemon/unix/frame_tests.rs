use super::*;

#[cfg(debug_assertions)]
#[test]
fn the_debug_idle_limit_defaults_to_five_minutes_and_zero_turns_it_off() {
    assert_eq!(idle_limit_of(None), Some(DEBUG_IDLE_LIMIT));
    assert_eq!(idle_limit_of(Some("soon")), Some(DEBUG_IDLE_LIMIT));
    assert_eq!(idle_limit_of(Some("0")), None);
    assert_eq!(idle_limit_of(Some("5")), Some(Duration::from_millis(100)));
    assert_eq!(
        idle_limit_of(Some(" 2500 ")),
        Some(Duration::from_millis(2500))
    );
}

#[test]
fn the_scan_interval_test_setting_only_shortens_and_keeps_the_urgent_ratio() {
    let default = (Duration::from_secs(2), Duration::from_secs(5));
    assert_eq!(scan_timing_of(None), default);
    assert_eq!(scan_timing_of(Some("soon")), default);
    assert_eq!(scan_timing_of(Some("-5")), default);
    assert_eq!(scan_timing_of(Some("99999")), default);
    assert_eq!(
        scan_timing_of(Some("0")),
        (Duration::from_millis(50), Duration::from_millis(125))
    );
    assert_eq!(
        scan_timing_of(Some(" 200 ")),
        (Duration::from_millis(200), Duration::from_millis(500))
    );
}

/// Starts on a simulated clock every scan the writer's schedule lets
/// through in 3 s, each taking `takes`, and returns their start
/// times in ms. A unit test: the schedule is pure, so load cannot
/// change the count (#469).
fn scan_starts(setting: Option<&str>, takes: Duration) -> Vec<u128> {
    let (every, _) = scan_timing_of(setting);
    let start = Instant::now();
    let mut next_scan = start;
    let mut running_until: Option<Instant> = None;
    let mut starts = Vec::new();
    for step in 0..3000 {
        let now = start + Duration::from_millis(step);
        if running_until.is_some_and(|until| now >= until) {
            running_until = None;
        }
        if scan_due(now, next_scan, running_until.is_some(), false) {
            starts.push(now.duration_since(start).as_millis());
            running_until = Some(now + takes);
            next_scan = now + every;
        }
    }
    starts
}

#[test]
fn the_scan_interval_test_setting_shortens_the_scan_tick() {
    let starts = scan_starts(Some("100"), Duration::ZERO);
    assert_eq!(starts, (0..30).map(|i| i * 100).collect::<Vec<_>>());
}

#[test]
fn without_the_test_setting_scans_start_two_seconds_apart() {
    assert_eq!(scan_starts(None, Duration::ZERO), [0, 2000]);
    assert_eq!(scan_starts(Some("soon"), Duration::ZERO), [0, 2000]);
}

#[test]
fn a_scan_slower_than_the_tick_delays_the_next_and_never_overlaps() {
    // A 250 ms scan at a 100 ms tick: the next starts as the
    // previous finishes, since its tick has already passed.
    let starts = scan_starts(Some("100"), Duration::from_millis(250));
    assert_eq!(starts, (0..12).map(|i| i * 250).collect::<Vec<_>>());
}

#[test]
fn an_urgent_rescan_skips_the_tick_but_never_overlaps_a_running_scan() {
    let now = Instant::now();
    let later = now + Duration::from_secs(2);
    assert!(!scan_due(now, later, false, false));
    assert!(scan_due(now, later, false, true));
    assert!(!scan_due(now, later, true, true));
    assert!(!scan_due(later, now, true, false));
    assert!(scan_due(later, now, false, false));
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_has_no_idle_limit() {
    assert_eq!(idle_limit(), None);
}
