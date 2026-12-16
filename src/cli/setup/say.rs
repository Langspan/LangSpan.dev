pub(super) fn captured<R>(work: impl FnOnce() -> R) -> (R, Vec<String>) {
    (work(), Vec::new())
}
