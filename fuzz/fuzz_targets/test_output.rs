//! Test-name classification of a check command's output (cargo test, go
//! test, pytest), as the coordinator reads it after a run.
#![no_main]

use langspan::checks::test_output::read;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&flags, output)) = data.split_first() else {
        return;
    };
    let prefer = if flags & 2 == 0 {
        Vec::new()
    } else {
        vec!["tests::a".to_owned()]
    };
    let _ = read(output, false, flags & 1 == 1, &prefer);
});
