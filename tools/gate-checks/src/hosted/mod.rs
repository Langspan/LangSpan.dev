pub mod ci_main_red;
pub mod ci_shards;
pub mod cla;
pub mod flaky_tests;
pub mod incident_guard;
pub mod issue_close;
pub mod slow_tests;
pub mod test_integrity;

type Run = fn(&[String]) -> i32;

const COMMANDS: [(&str, Run); 8] = [
    ("ci-shards", ci_shards::main),
    ("flaky-tests", flaky_tests::main),
    ("slow-tests", slow_tests::main),
    ("ci-main-red", ci_main_red::main),
    ("cla", cla::main),
    ("incident-guard", incident_guard::main),
    ("issue-close", issue_close::main),
    ("test-integrity", test_integrity::main),
];

pub fn find(name: &str) -> Option<Run> {
    COMMANDS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, run)| *run)
}
