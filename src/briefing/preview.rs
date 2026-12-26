use super::inflight::inflight_group_lines;
use super::render::compose_context_within;

pub(crate) fn shows_all_inflight(
    briefing: &langspan_core::Briefing,
    text: &str,
    own_root: Option<&str>,
) -> bool {
    inflight_group_lines(&briefing.inflight, own_root)
        .iter()
        .all(|(_, line)| text.contains(line))
}

pub(crate) fn fits_whole(
    peers: &langspan_core::Briefing,
    code: Option<(&[langspan_core::NameContext], &langspan_core::GraphCoverage)>,
    room: usize,
    own_root: Option<&str>,
) -> bool {
    compose_context_within(Some(peers), code, room, own_root)
        .is_some_and(|text| text.len() <= room && shows_all_inflight(peers, &text, own_root))
}
