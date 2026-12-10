pub(crate) mod clock;
mod local_day;
mod zone;

pub(crate) use local_day::{
    local_midnight_ms, midnight_now_ms, offset_at, try_local_midnight_ms, with_offsets,
};
pub(crate) use zone::Zone;

#[cfg(test)]
pub(crate) fn dst_seeds(default: u64) -> std::ops::Range<u64> {
    let var = |name: &str| std::env::var(name).ok();
    seeds_of(
        var("LANGSPAN_DST_SEEDS").as_deref(),
        var("LANGSPAN_DST_SEED_START").as_deref(),
        default,
    )
}

#[cfg(test)]
fn seeds_of(count: Option<&str>, start: Option<&str>, default: u64) -> std::ops::Range<u64> {
    let count = count.map_or(default, |text| match text.trim().parse::<u64>() {
        Ok(count) if count > 0 => count,
        _ => panic!("LANGSPAN_DST_SEEDS must be a positive integer, got {text:?}"),
    });
    let start = start.map_or(0, |text| {
        text.trim().parse::<u64>().unwrap_or_else(|_| {
            panic!("LANGSPAN_DST_SEED_START must be a non-negative integer, got {text:?}")
        })
    });
    let end = start.checked_add(count).unwrap_or_else(|| {
        panic!("LANGSPAN_DST_SEED_START {start} + LANGSPAN_DST_SEEDS {count} overflows")
    });
    start..end
}

#[cfg(test)]
pub(crate) fn run_dst_seeds(default: u64, mut run: impl FnMut(u64)) {
    for seed in dst_seeds(default) {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(seed))).is_err() {
            panic!(
                "DST seed {seed} failed; rerun it alone with LANGSPAN_DST_SEED_START={seed} LANGSPAN_DST_SEEDS=1"
            );
        }
    }
}

#[cfg(test)]
mod dst_seed_tests {
    use super::seeds_of;

    #[test]
    fn dst_seed_ranges_default_scale_and_shard() {
        assert_eq!(seeds_of(None, None, 24), 0..24);
        assert_eq!(seeds_of(Some("2000"), None, 24), 0..2000);
        assert_eq!(seeds_of(Some("100"), Some("500"), 24), 500..600);
    }

    #[test]
    #[should_panic(expected = "LANGSPAN_DST_SEEDS must be a positive integer, got \"0\"")]
    fn a_zero_seed_count_is_refused() {
        seeds_of(Some("0"), None, 24);
    }

    #[test]
    #[should_panic(expected = "LANGSPAN_DST_SEEDS must be a positive integer, got \"many\"")]
    fn a_seed_count_that_is_not_a_number_is_refused() {
        seeds_of(Some("many"), None, 24);
    }

    #[test]
    #[should_panic(expected = "LANGSPAN_DST_SEED_START must be a non-negative integer")]
    fn a_bad_seed_start_is_refused() {
        seeds_of(None, Some("-1"), 24);
    }
}
