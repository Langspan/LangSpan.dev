use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

pub(crate) fn config(regressions: &'static str, cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
        ..ProptestConfig::default()
    }
}

pub(crate) const SESSIONS: [&str; 3] = ["s-a", "s-b", "s-c"];

pub(crate) fn session() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&SESSIONS[..])
}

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
