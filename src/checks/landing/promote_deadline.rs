use crate::git;
use std::time::{Duration, Instant};

pub(super) const BUDGET: Duration = Duration::from_secs(120);
pub(super) const CALL: Duration = Duration::from_secs(20);

#[cfg(debug_assertions)]
const BUDGET_OVERRIDE_ENV: &str = "LANGSPAN_TEST_PROMOTE_BUDGET_MS";
#[cfg(debug_assertions)]
const CALL_OVERRIDE_ENV: &str = "LANGSPAN_TEST_PROMOTE_CALL_MS";
#[cfg(debug_assertions)]
const MIN_OVERRIDE_MS: u64 = 100;

#[cfg(debug_assertions)]
fn bounded_override(default: Duration, value: Option<&str>) -> Duration {
    let max_ms = u64::try_from(default.as_millis()).unwrap_or(u64::MAX);
    value
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|ms| (MIN_OVERRIDE_MS..=max_ms).contains(ms))
        .map_or(default, Duration::from_millis)
}

#[cfg(debug_assertions)]
pub(super) fn budget() -> Duration {
    bounded_override(BUDGET, std::env::var(BUDGET_OVERRIDE_ENV).ok().as_deref())
}

#[cfg(not(debug_assertions))]
pub(super) fn budget() -> Duration {
    BUDGET
}

#[cfg(debug_assertions)]
pub(super) fn call_limit() -> Duration {
    bounded_override(CALL, std::env::var(CALL_OVERRIDE_ENV).ok().as_deref())
}

#[cfg(not(debug_assertions))]
pub(super) fn call_limit() -> Duration {
    CALL
}

pub(super) fn fresh_budget() -> Instant {
    Instant::now() + budget()
}

pub(super) fn format_limit(limit: Duration) -> String {
    if limit.subsec_nanos() == 0 {
        format!("{} s", limit.as_secs())
    } else {
        format!("{} ms", limit.as_millis())
    }
}

pub(super) fn is_timeout(error: &crate::Error) -> bool {
    if error.downcast_ref::<git::GitError>() == Some(&git::GitError::TimedOut) {
        return true;
    }
    let text = error.to_string();
    text.contains("Git operation deadline elapsed") || text.starts_with("gh did not answer within ")
}

pub(super) fn step<T>(
    name: &str,
    limit: Duration,
    op: impl FnOnce(Instant) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let deadline = Instant::now() + limit;
    op(deadline).map_err(|error| {
        if is_timeout(&error) {
            format!("{name} ran out of its {} deadline", format_limit(limit)).into()
        } else {
            error
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_deadlines_and_debug_overrides_are_pinned_and_bounded() {
        assert_eq!(BUDGET, Duration::from_secs(120));
        assert_eq!(CALL, Duration::from_secs(20));
        assert_eq!(format_limit(BUDGET), "120 s");
        assert_eq!(format_limit(CALL), "20 s");
        assert_eq!(format_limit(Duration::from_millis(500)), "500 ms");
        #[cfg(debug_assertions)]
        {
            for invalid in [None, Some(""), Some("0"), Some("99"), Some("abc")] {
                assert_eq!(bounded_override(BUDGET, invalid), BUDGET);
                assert_eq!(bounded_override(CALL, invalid), CALL);
            }
            assert_eq!(bounded_override(BUDGET, Some("120001")), BUDGET);
            assert_eq!(bounded_override(CALL, Some("20001")), CALL);
            assert_eq!(
                bounded_override(BUDGET, Some("100")),
                Duration::from_millis(100)
            );
            assert_eq!(
                bounded_override(BUDGET, Some("1500")),
                Duration::from_millis(1500)
            );
            assert_eq!(bounded_override(BUDGET, Some("120000")), BUDGET);
            assert_eq!(
                bounded_override(CALL, Some("100")),
                Duration::from_millis(100)
            );
            assert_eq!(
                bounded_override(CALL, Some("500")),
                Duration::from_millis(500)
            );
            assert_eq!(bounded_override(CALL, Some("20000")), CALL);
            if std::env::var_os(BUDGET_OVERRIDE_ENV).is_none() {
                assert_eq!(budget(), BUDGET);
            }
            if std::env::var_os(CALL_OVERRIDE_ENV).is_none() {
                assert_eq!(call_limit(), CALL);
            }
        }
        #[cfg(not(debug_assertions))]
        {
            assert_eq!(budget(), BUDGET);
            assert_eq!(call_limit(), CALL);
        }
    }

    #[test]
    fn step_names_timeout_and_preserves_other_errors() {
        let timed_out = step::<()>("pushing promote/0123456789ab", CALL, |_| {
            Err(git::GitError::TimedOut.into())
        })
        .unwrap_err();
        assert_eq!(
            timed_out.to_string(),
            "pushing promote/0123456789ab ran out of its 20 s deadline"
        );
        let gh_timed_out = step::<()>(
            "opening pull request for promote/0123456789ab",
            CALL,
            |_| Err("gh did not answer within 20 seconds".into()),
        )
        .unwrap_err();
        assert_eq!(
            gh_timed_out.to_string(),
            "opening pull request for promote/0123456789ab ran out of its 20 s deadline"
        );
        let other = step::<()>("pushing promote/0123456789ab", CALL, |_| {
            Err("permission denied".into())
        })
        .unwrap_err();
        assert_eq!(other.to_string(), "permission denied");
    }
}
