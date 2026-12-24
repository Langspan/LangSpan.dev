use super::*;

#[test]
fn the_idle_limit_is_five_minutes_and_none_for_one_that_no_hook_would_start_again() {
    assert_eq!(idle_limit_of(None, false), Some(Duration::from_secs(300)));
    assert_eq!(idle_limit_of(Some("soon"), false), Some(IDLE_LIMIT));
    assert_eq!(idle_limit_of(None, true), None);
    assert_eq!(idle_limit_of(Some("0"), false), None);
    let shortest = Some(Duration::from_millis(100));
    assert_eq!(idle_limit_of(Some("5"), false), shortest);
    let set = Some(Duration::from_millis(2500));
    assert_eq!(idle_limit_of(Some(" 2500 "), true), set);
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

#[test]
fn a_turn_rests_forty_nine_times_its_look_and_two_seconds_at_most_while_something_stirs() {
    let ms = Duration::from_millis;
    let rest = |took, quiet, checkouts| {
        owner::rest_of_turn(ms(took), ms(2000), ms(quiet), checkouts).as_millis()
    };
    assert_eq!(
        [1, 10, 20, 41].map(|took| rest(took, 0, 1)),
        [50, 490, 980, 2000]
    );
    assert_eq!(
        [500, 1000, 9000].map(|took| rest(took, 0, 1)),
        [2000, 4000, 30_000]
    );
    assert_eq!(
        [2, 5, 50].map(|checkouts| rest(20, 0, checkouts)),
        [480, 180, 180]
    );
    let quiet = [4_000, 40_000, 120_000, 9_000_000];
    assert_eq!(
        quiet.map(|quiet| rest(20, quiet, 1)),
        [1000, 10_000, 30_000, 30_000]
    );
    assert_eq!(
        quiet.map(|quiet| rest(4100, quiet, 1)),
        [16_400, 16_400, 30_000, 36_900]
    );
    assert_eq!(
        quiet.map(|quiet| rest(20, quiet, 3)),
        [1000, 10_000, 10_000, 10_000]
    );
}
