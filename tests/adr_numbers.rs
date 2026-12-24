//! Each ADR in `docs/adr/` has a number of its own, and its title
//! (`# ADR NNNN: ...`) repeats its file name's number. A file whose title
//! starts `# Moved:` only points to an ADR's new number, so an old link keeps
//! working, and holds no number (issue #633). The index, `README.md`, links
//! every ADR and names the one that decides delivery.

use std::{collections::BTreeMap, fs, path::Path};

/// What is wrong with the index and the ADRs, given as (file name, text).
fn problems(index: &str, adrs: &[(&str, &str)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut owners: BTreeMap<&str, &str> = BTreeMap::new();
    let section = index.split("## Current delivery decision\n").nth(1);
    let decision = section.and_then(|text| text.trim_start().split("\n\n").next());
    let decision = decision.unwrap_or_default();
    let mut deciding = 0;
    for (name, text) in adrs {
        if text.starts_with("# Moved:") {
            continue;
        }
        let number = name.split('-').next().unwrap();
        if !text.starts_with(&format!("# ADR {number}: ")) {
            problems.push(format!("{name}: its title is not `# ADR {number}: `"));
        }
        if let Some(other) = owners.insert(number, name) {
            problems.push(format!("ADR {number} is both {other} and {name}"));
        }
        let link = format!("]({name})");
        if !index.contains(&link) {
            problems.push(format!("{name}: README.md does not link it"));
        }
        if decision.contains(&link) {
            deciding += 1;
            if text.contains("Superseded for delivery by: ") {
                problems.push(format!("{name}: decides delivery, but is superseded"));
            }
        }
    }
    if deciding != 1 {
        problems.push(format!("{deciding} ADRs decide delivery, not one"));
    }
    problems
}

#[test]
fn the_check_finds_each_fault() {
    let index =
        "- [A](0001-a.md)\n## Current delivery decision\n\n[C](0003-c.md)\n\n[A](0001-a.md)";
    let c = ("0003-c.md", "# ADR 0003: C");
    let good = [
        ("0001-a.md", "# ADR 0001: A"),
        ("0001-b.md", "# Moved: C"),
        c,
    ];
    assert_eq!(problems(index, &good), [""; 0]);
    let superseded = "# ADR 0003: C\nSuperseded for delivery by: D";
    for (adrs, wrong) in [
        (
            &[c, ("0003-d.md", "# ADR 0003: D](0003-d.md)")][..],
            "ADR 0003 is both",
        ),
        (
            &[c, ("0001-a.md", "# ADR 0002: A")],
            "its title is not `# ADR 0001: `",
        ),
        (
            &[c, ("0004-e.md", "# ADR 0004: E")],
            "README.md does not link it",
        ),
        (&[("0003-c.md", superseded)], "but is superseded"),
        (&good[..2], "0 ADRs decide delivery"),
    ] {
        let found = problems(index, adrs).join("\n");
        assert!(found.contains(wrong), "{wrong}: {found}");
    }
}

#[test]
fn every_adr_has_a_number_of_its_own_and_a_line_in_the_index() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/adr");
    let mut adrs = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if name.ends_with(".md") {
            adrs.insert(name, fs::read_to_string(&path).unwrap());
        }
    }
    let index = adrs.remove("README.md").unwrap();
    let adrs: Vec<_> = adrs.iter().map(|(name, text)| (&**name, &**text)).collect();
    let problems = problems(&index, &adrs);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
