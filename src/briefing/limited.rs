//! The words of a peer's briefing line for a session that stopped on a usage
//! or rate limit (issue #93). The times are UTC, as the briefing's other
//! wall-clock values are told without a local zone.

use langspan_core::{LimitKind, Limited};

/// ` (stopped on a usage limit at 14:10 UTC, resets 19:00 UTC; ...)`,
/// to follow a peer's name. Fixed words only: nothing from the host.
pub(crate) fn text(limited: Option<&Limited>) -> String {
    let Some(limited) = limited else {
        return String::new();
    };
    let what = match limited.kind {
        LimitKind::UsageLimit => "usage limit",
        LimitKind::RateLimit => "rate limit",
    };
    let resets = limited
        .resets_at_ms
        .map(|ms| format!(", resets {}", clock(ms)))
        .unwrap_or_default();
    format!(
        " (stopped on a {what} at {}{resets}; not a request to you)",
        clock(limited.at_ms)
    )
}

/// A peer whose only news is that it ended, may have ended or is limited.
pub(crate) fn status_only(peer: &langspan_core::PeerWork) -> bool {
    peer.ended
        || peer.limited.is_some()
        || peer.liveness == Some(langspan_core::LivenessStatus::Unknown)
}

fn clock(ms: u64) -> String {
    let minutes = ms / 60_000;
    format!("{:02}:{:02} UTC", (minutes / 60) % 24, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_limit_and_the_reset_time() {
        let limited = Limited {
            kind: LimitKind::UsageLimit,
            resets_at_ms: Some((19 * 60) * 60_000),
            at_ms: (14 * 60 + 10) * 60_000,
        };
        assert_eq!(
            text(Some(&limited)),
            " (stopped on a usage limit at 14:10 UTC, resets 19:00 UTC; not a request to you)"
        );
    }

    #[test]
    fn a_rate_limit_without_a_reset_time_names_none() {
        let limited = Limited {
            kind: LimitKind::RateLimit,
            resets_at_ms: None,
            at_ms: 0,
        };
        assert_eq!(
            text(Some(&limited)),
            " (stopped on a rate limit at 00:00 UTC; not a request to you)"
        );
    }
}
