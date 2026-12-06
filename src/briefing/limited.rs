/// A peer whose only news is that it ended, may have ended, or is limited.
pub(crate) fn status_only(peer: &langspan_core::PeerWork) -> bool {
    peer.ended
        || peer.limited.is_some()
        || peer.liveness == Some(langspan_core::LivenessStatus::Unknown)
}
