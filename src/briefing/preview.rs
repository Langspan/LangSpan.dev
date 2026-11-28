//! Whether a briefing looked at without delivery fits the room a reply has.
use super::render::{compose_context_within, inflight_line};

/// Whether `text` holds the line of every in-flight notice in `briefing`.
/// Delivering a briefing records its notices as told, so one whose line
/// did not fit must wait for a later briefing instead (review comment
/// 4704149464).
pub(crate) fn shows_all_inflight(
    briefing: &langspan_core::Briefing,
    text: &str,
    own_root: Option<&str>,
) -> bool {
    briefing
        .inflight
        .iter()
        .all(|notice| text.contains(&inflight_line(notice, own_root)))
}

/// Whether a preview of `peers`, composed with `code`, fits `room` with
/// every in-flight line shown, so that delivering it loses nothing.
pub(crate) fn fits_whole(
    peers: &langspan_core::Briefing,
    code: Option<(&[langspan_core::NameContext], &langspan_core::GraphCoverage)>,
    room: usize,
    own_root: Option<&str>,
) -> bool {
    compose_context_within(Some(peers), code, room, own_root)
        .is_some_and(|text| text.len() <= room && shows_all_inflight(peers, &text, own_root))
}
