//! Generators and settings shared by the property tests of `tests/properties/`
//! (issue #764). Each module there states the general property a fixed bug
//! violated; these build the records those properties range over.
//!
//! A module for a crate-private part of `src/` is compiled into the library's
//! own tests (a `#[cfg(test)] #[path]` module beside the code), the others into
//! the `properties` test binary; both load this file the same way.

use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

/// Settings for one property module: `cases` generated inputs, and failing
/// cases saved to `regressions` (an absolute path) and replayed first on
/// every later run; commit that file with the fix.
pub(crate) fn config(regressions: &'static str, cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
        ..ProptestConfig::default()
    }
}

/// Session IDs from a small pool, so generated records name the same
/// sessions often. `me` is the acting session in the properties that have
/// one; the pool never generates it.
pub(crate) const SESSIONS: [&str; 3] = ["s-a", "s-b", "s-c"];

/// One of `SESSIONS`.
pub(crate) fn session() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&SESSIONS[..])
}

/// A secret in one of the shapes the redactor documents, as written in
/// text, and its value: what must not survive redaction. Values are
/// uppercase letters and digits, so they never occur in lowercase filler.
/// Keys are assembled at run time, so no literal here looks like one.
pub(crate) fn secret() -> impl Strategy<Value = (String, String)> {
    prop_oneof![
        "[A-Z0-9]{1,14}".prop_map(|value| (format!("--token {value}"), value)),
        "[A-Z0-9]{1,14}".prop_map(|value| (format!("password={value}"), value)),
        "[A-Z0-9]{20,30}".prop_map(|value| {
            let key = format!("{}{value}", "sk-");
            (key.clone(), key)
        }),
        "[A-Z0-9]{36}".prop_map(|value| {
            let key = format!("{}{value}", "ghp_");
            (key.clone(), key)
        }),
    ]
}

/// A word no other call with a different `index` gives, so lines built of
/// such words never share content (the journal matches lines by content).
pub(crate) fn word(index: usize) -> String {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
    let mut word = String::from("w");
    let mut rest = index;
    loop {
        word.push(char::from(LETTERS[rest % LETTERS.len()]));
        rest /= LETTERS.len();
        if rest == 0 {
            return word;
        }
    }
}
