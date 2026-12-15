pub mod advisory_ignores;
pub mod claims;
pub mod coverage_report;
pub mod doc_read_set;
pub mod experiment_ledger;
pub mod fixed_sleeps;
pub mod gen_docs;
pub mod github_drift;
pub mod knowledge_check;
pub mod model_refs;
pub mod pr_title;
pub mod skill_size;
pub mod stray_followers;
pub mod test_budgets;
pub mod test_deadlines;
pub mod tier1;
pub mod wire_fields;

type Run = fn(&[String]) -> i32;

const COMMANDS: [(&str, Run); 18] = [
    ("tier1", tier1::main),
    ("land-target", tier1::land_target_main),
    ("gen-docs", gen_docs::main),
    ("claims", claims::main),
    ("knowledge-check", knowledge_check::main),
    ("model-refs", model_refs::main),
    ("skill-size", skill_size::main),
    ("fixed-sleeps", fixed_sleeps::main),
    ("stray-followers", stray_followers::main),
    ("test-deadlines", test_deadlines::main),
    ("test-budgets", test_budgets::main),
    ("advisory-ignores", advisory_ignores::main),
    ("wire-fields", wire_fields::main),
    ("doc-read-set", doc_read_set::main),
    ("experiment-ledger", experiment_ledger::main),
    ("github-drift", github_drift::main),
    ("coverage-report", coverage_report::main),
    ("pr-title", pr_title::main),
];

pub fn find(name: &str) -> Option<Run> {
    COMMANDS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, run)| *run)
}
