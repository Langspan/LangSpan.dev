//! The sleep-inclusive monotonic clock on Windows.
//!
//! `QueryInterruptTime` counts 100-nanosecond intervals since boot and, as
//! Microsoft documents, includes time spent in sleep or hibernation. Its
//! "unbiased" counterpart, `QueryUnbiasedInterruptTime`, leaves that time
//! out, so LangSpan doesn't use it. Both need Windows 10 or later.

use windows_sys::Win32::System::WindowsProgramming::QueryInterruptTime;

/// Milliseconds since boot on the interrupt-time clock, sleep included.
pub fn interrupt_time_ms() -> u64 {
    let mut ticks = 0u64;
    // SAFETY: QueryInterruptTime writes one u64 through a valid, exclusive
    // pointer and has no failure mode.
    unsafe { QueryInterruptTime(&mut ticks) };
    ticks / 10_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

    /// The unbiased clock leaves sleep out, so the clock that counts sleep
    /// can't be behind it (they are equal if the machine hasn't slept since
    /// boot). It tells the two Win32 clocks apart only on a machine that has
    /// slept, and catches a unit that runs slower than the unbiased one's.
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

    /// The value is milliseconds and moves forward. Its two readings sit
    /// between two pairs of `Instant` readings, so the gap between them is
    /// no shorter than the inner pair's and no longer than the outer pair's,
    /// give or take two of the clock's ticks of about 15.6 ms each. Load can
    /// stretch both pairs, never reorder them.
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
