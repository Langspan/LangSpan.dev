//! `langspan_graph::extract` over C source and headers: the tree-sitter
//! grammar's C code, run on repository text inside the coordinator. A `.h`
//! file is parsed by the same grammar, so one target covers both.
#![no_main]

use langspan_graph::{Language, extract};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = extract(Language::C, data);
});
