//! The Codex host's `apply_patch` parser, which reads the patch text an
//! agent sends before admission.
#![no_main]

use langspan::regions::{patch_paths, unique_sections};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(patch) = std::str::from_utf8(data) else {
        return;
    };
    let _ = patch_paths(patch);
    let _ = unique_sections(patch);
});
