use langspan::time::clock::{BootMs, UnixMs, anchored_wall};
use langspan_core::ClockAnchor;
use std::time::Duration;

#[test]
fn unix_arithmetic() {
    let earlier = UnixMs::from_millis(2_000);
    let later = UnixMs::from_millis(5_000);
    let duration = Duration::from_millis(3_000);
    assert_eq!(later - earlier, duration);
    assert_eq!(earlier - later, Duration::ZERO);
    assert_eq!(earlier + duration, later);
    assert_eq!(later - duration, earlier);
    assert_eq!(later.as_millis(), 5_000);
}

#[test]
fn clock_readings() {
    let first = BootMs::now();
    assert!(BootMs::now() >= first);
    assert!(UnixMs::now().as_millis() > 1_577_836_800_000);
}

#[test]
fn anchored_wall_uses_anchor_when_present() {
    let anchor = ClockAnchor {
        generation: 1,
        clock_ms: 2_000,
        wall_ms: 1_600_000_000_000,
    };
    for millis in [1_000, 3_000] {
        let boot = BootMs::from_millis(millis);
        assert_eq!(boot.as_millis(), millis);
        assert_eq!(
            anchored_wall(Some(anchor), boot).as_millis(),
            anchor.wall(millis)
        );
    }
}

#[test]
fn missing_anchor_reads_wall_time() {
    let before = UnixMs::now();
    let wall = anchored_wall(None, BootMs::from_millis(42));
    let after = UnixMs::now();
    assert!((before.min(after)..=before.max(after)).contains(&wall));
}
