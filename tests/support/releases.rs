//! Which releases the tests ask a frozen event-type list and golden stores
//! of (issue #566, ADR 0058). The release workflow builds both from the
//! release pull request and pushes them to it, so the commit that bumps the
//! version also holds them, and the tag does too. The version this build
//! carries is therefore asked for them like every older one: a release pull
//! request without them fails, and publishing turns no branch red.

/// Whether `release` is `current`, the version this build carries, or
/// older, comparing the numbers of `MAJOR.MINOR.PATCH` (0.10.0 is newer
/// than 0.9.0).
pub fn required(release: &str, current: &str) -> bool {
    numbers(release) <= numbers(current)
}

fn numbers(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| {
            part.parse().unwrap_or_else(|_| {
                panic!("{version} is not a MAJOR.MINOR.PATCH version: fix the CHANGELOG.md heading or the manifest")
            })
        })
        .collect()
}
