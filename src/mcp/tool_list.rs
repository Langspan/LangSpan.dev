use crate::hosts::tool_names::TOOL_NAMES;

pub fn compare_tool_names<'a>(served: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    use std::collections::BTreeSet;
    let mut problems = Vec::new();
    if let Some((a, b)) = TOOL_NAMES.windows(2).find_map(|pair| match pair {
        [a, b] if a >= b => Some((a, b)),
        _ => None,
    }) {
        problems.push(format!(
            "TOOL_NAMES is not in alphabetical order or repeats a name at {a:?} then {b:?}"
        ));
    }
    let expected: BTreeSet<&str> = TOOL_NAMES.iter().copied().collect();
    let (mut served_set, mut repeated) = (BTreeSet::new(), BTreeSet::new());
    for name in served {
        if !served_set.insert(name) {
            repeated.insert(name);
        }
    }
    let missing: Vec<_> = expected.difference(&served_set).collect();
    let unexpected: Vec<_> = served_set.difference(&expected).collect();
    for (label, list) in [
        ("listed in TOOL_NAMES but not served", &missing),
        (
            "served but not listed in TOOL_NAMES (src/mcp.rs)",
            &unexpected,
        ),
    ] {
        if !list.is_empty() {
            problems.push(format!("{label}: {list:?}"));
        }
    }
    if !repeated.is_empty() {
        problems.push(format!("served more than once: {repeated:?}"));
    }
    problems
        .is_empty()
        .then_some(())
        .ok_or_else(|| problems.join("; "))
}
