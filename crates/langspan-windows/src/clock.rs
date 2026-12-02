//! Sleep-inclusive monotonic clock on Windows (`QueryInterruptTime`, 100 ns
//! ticks since boot including sleep; requires Windows 10+).

use windows_sys::Win32::System::WindowsProgramming::QueryInterruptTime;

/// Returns milliseconds since boot on the interrupt-time clock, sleep included.
pub fn interrupt_time_ms() -> u64 {
    let mut ticks = 0u64;
    // SAFETY: QueryInterruptTime writes one u64 through a valid pointer and never fails.
    unsafe { QueryInterruptTime(&mut ticks) };
    ticks / 10_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

    #[test]
    fn the_interrupt_clock_is_never_behind_the_one_that_leaves_out_sleep() {
        let mut unbiased = 0u64;
        // SAFETY: one u64 written through a valid, exclusive pointer.
        assert_ne!(unsafe { QueryUnbiasedInterruptTime(&mut unbiased) }, 0);
        let now = interrupt_time_ms();
        assert!(
            now >= unbiased / 10_000,
            "{now} ms < {} ms",
            unbiased / 10_000
        );
    }

    #[test]
    fn the_interrupt_clock_counts_milliseconds_forward() {
        let ms = |elapsed: Duration| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        let outer = Instant::now();
        let before = interrupt_time_ms();
        let inner = Instant::now();
        std::thread::sleep(Duration::from_millis(100));
        let inner = ms(inner.elapsed());
        let after = interrupt_time_ms();
        let outer = ms(outer.elapsed());
        assert!(before > 0 && after >= before, "{before} then {after}");
        let gap = after - before;
        // Allow two 15.6 ms clock ticks of slack.
        assert!(
            gap + 32 >= inner,
            "{gap} ms on the clock, {inner} ms asleep"
        );
        assert!(
            gap <= outer + 32,
            "{gap} ms on the clock, {outer} ms in all"
        );
    }
}
