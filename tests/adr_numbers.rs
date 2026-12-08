//! Each ADR in `docs/adr/` has a number of its own, and its title
//! (`# ADR NNNN: ...`) repeats its file name's number. A file whose title
//! starts `# Moved:` only points to an ADR's new number, so an old link keeps
//! working, and holds no number (issue #633). The index, `README.md`, links
//! every ADR that isn't a `# Moved:` pointer.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The problems in the ADRs given as (file name, first line).
fn problems(adrs: &[(String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, title) in adrs {
        if title.starts_with("# Moved:") {
            continue;
        }
        let number = name.split('-').next().unwrap_or_default();
        if !title.starts_with(&format!("# ADR {number}: ")) {
            problems.push(format!(
                "{name}: its title does not start `# ADR {number}: `"
            ));
        }
        owners.entry(number).or_default().push(name);
    }
    for (number, names) in owners {
        if names.len() > 1 {
            problems.push(format!("ADR {number} is used by {}", names.join(", ")));
        }
    }
    problems
}

#[test]
fn the_check_finds_a_shared_number_and_a_wrong_title() {
    let adr = |name: &str, title: &str| (name.to_string(), title.to_string());
    assert!(
        problems(&[
            adr("0001-a.md", "# ADR 0001: A"),
            adr("0001-b.md", "# Moved: ADR 0002, B"),
            adr("0002-b.md", "# ADR 0002: B"),
        ])
        .is_empty()
    );
    assert_eq!(
        problems(&[
            adr("0001-a.md", "# ADR 0001: A"),
            adr("0001-b.md", "# ADR 0001: B"),
            adr("0003-c.md", "# ADR 0002: C"),
        ]),
        [
            "0003-c.md: its title does not start `# ADR 0003: `",
            "ADR 0001 is used by 0001-a.md, 0001-b.md",
        ]
    );
}

/// Each ADR in `docs/adr/` as (file name, first line), in name order. The
/// index, `README.md`, is not an ADR.
fn adr_files() -> Vec<(String, String)> {
    adr_texts()
        .into_iter()
        .map(|(name, text)| (name, text.lines().next().unwrap_or_default().to_string()))
        .collect()
}

fn adr_texts() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/adr");
    let mut adrs: Vec<(String, String)> = fs::read_dir(&dir)
        .expect("list docs/adr")
        .map(|entry| entry.expect("read docs/adr").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .filter(|path| path.file_name().is_some_and(|name| name != "README.md"))
        .map(|path| {
            let text = fs::read_to_string(&path).expect("read an ADR");
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, text)
        })
        .collect();
    adrs.sort();
    adrs
}

#[test]
fn every_adr_has_a_number_of_its_own() {
    let problems = problems(&adr_files());
    assert!(
        problems.is_empty(),
        "Give each ADR the next free number, and leave a `# Moved:` file at an \
         old path:\n{}",
        problems.join("\n")
    );
}

/// The ADRs, other than `# Moved:` pointers, that `index` doesn't link to.
fn unlisted<'a>(adrs: &'a [(String, String)], index: &str) -> Vec<&'a str> {
    adrs.iter()
        .filter(|(_, title)| !title.starts_with("# Moved:"))
        .filter(|(name, _)| !index.contains(&format!("]({name})")))
        .map(|(name, _)| name.as_str())
        .collect()
}

#[test]
fn the_index_check_finds_an_unlisted_adr() {
    let adr = |name: &str, title: &str| (name.to_string(), title.to_string());
    let adrs = [
        adr("0001-a.md", "# ADR 0001: A"),
        adr("0002-b.md", "# Moved: ADR 0003, B"),
        adr("0003-b.md", "# ADR 0003: B"),
    ];
    assert_eq!(unlisted(&adrs, "- [ADR 0001](0001-a.md)"), ["0003-b.md"]);
}

#[test]
fn the_index_lists_every_adr() {
    let index = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/adr/README.md");
    let index = fs::read_to_string(index).expect("read docs/adr/README.md");
    let adrs = adr_files();
    let missing = unlisted(&adrs, &index);
    assert!(
        missing.is_empty(),
        "Add each ADR to docs/adr/README.md with a link to its file:\n{}",
        missing.join("\n")
    );
}

const CURRENT_DELIVERY_SECTION: &str = "## Current delivery decision";
const SUPERSEDED_FOR_DELIVERY: &str = "Superseded for delivery by: ";

struct IndexUnit {
    first_line: usize,
    in_current_delivery_section: bool,
    text: String,
}

fn index_units(index: &str) -> Vec<IndexUnit> {
    let mut units: Vec<IndexUnit> = Vec::new();
    let mut in_section = false;
    let mut unit_open = false;
    for (offset, line) in index.lines().enumerate() {
        let is_heading = line.starts_with('#');
        if is_heading {
            in_section = line.trim_end() == CURRENT_DELIVERY_SECTION;
        }
        if line.trim().is_empty() {
            unit_open = false;
        } else if unit_open && !line.starts_with("- ") {
            let last = units.last_mut().expect("an open unit");
            last.text.push('\n');
            last.text.push_str(line);
        } else {
            units.push(IndexUnit {
                first_line: offset + 1,
                in_current_delivery_section: in_section,
                text: line.to_string(),
            });
            unit_open = !is_heading;
        }
    }
    units
}

fn four_digit_numbers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|token| token.len() == 4)
}

fn linked_adr_numbers(text: &str) -> Vec<&str> {
    text.split("](")
        .skip(1)
        .filter_map(|target| target.get(..5))
        .filter(|prefix| prefix.ends_with('-') && prefix[..4].bytes().all(|b| b.is_ascii_digit()))
        .map(|prefix| &prefix[..4])
        .collect()
}

fn calls_a_record_current_for_delivery(text: &str) -> bool {
    let text = text.to_lowercase();
    let calls_current =
        text.contains("governs") || (text.contains("current") && text.contains("decision"));
    calls_current
        && ["deliver", "landing", "trunk", "promot"]
            .iter()
            .any(|word| text.contains(word))
}

fn superseded_for_delivery_by(record: &str) -> Option<&str> {
    let (_, after) = record.split_once(SUPERSEDED_FOR_DELIVERY)?;
    let (_, number) = after.split_once("ADR ")?;
    number
        .get(..4)
        .filter(|number| number.bytes().all(|b| b.is_ascii_digit()))
}

fn current_delivery_problems(index: &str, adrs: &[(String, String)]) -> Vec<String> {
    let records: BTreeMap<&str, &str> = adrs
        .iter()
        .filter(|(_, text)| !text.starts_with("# Moved:"))
        .map(|(name, text)| (name.split('-').next().unwrap_or_default(), text.as_str()))
        .collect();
    let mut targets: Vec<(String, String)> = Vec::new();
    let mut section_paragraph_read = false;
    for unit in index_units(index) {
        let place = format!("line {}", unit.first_line);
        let named: Vec<&str> = if unit.in_current_delivery_section {
            if unit.text.starts_with('#') || section_paragraph_read {
                continue;
            }
            section_paragraph_read = true;
            linked_adr_numbers(&unit.text)
        } else if calls_a_record_current_for_delivery(&unit.text) {
            four_digit_numbers(&unit.text)
                .filter(|number| records.contains_key(number))
                .collect()
        } else {
            continue;
        };
        for number in named {
            if !targets.iter().any(|(seen, _)| seen == number) {
                targets.push((number.to_string(), place.clone()));
            }
        }
    }
    let mut problems = Vec::new();
    match targets.len() {
        0 => problems.push(format!(
            "docs/adr/README.md names no current delivery decision: link one ADR in the \
             first paragraph under `{CURRENT_DELIVERY_SECTION}`"
        )),
        1 => {}
        count => problems.push(format!(
            "docs/adr/README.md names {count} current delivery decisions: {}; link one under \
             `{CURRENT_DELIVERY_SECTION}` and describe the others as history, without calling \
             them current or saying they govern",
            targets
                .iter()
                .map(|(number, place)| format!("ADR {number} ({place})"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
    for (number, place) in &targets {
        match records.get(number.as_str()) {
            None => problems.push(format!(
                "ADR {number}, named current for delivery at {place} of docs/adr/README.md, \
                 has no record in docs/adr"
            )),
            Some(record) => {
                if let Some(replacement) = superseded_for_delivery_by(record) {
                    problems.push(format!(
                        "ADR {number}, named current for delivery at {place} of \
                         docs/adr/README.md, is superseded for delivery by ADR {replacement}; \
                         name ADR {replacement} instead"
                    ));
                }
            }
        }
    }
    problems
}

fn record(name: &str, text: &str) -> (String, String) {
    (name.to_string(), text.to_string())
}

fn delivery_records() -> Vec<(String, String)> {
    vec![
        record(
            "0054-gate.md",
            "# ADR 0054: Gate\n\n**Status:** Superseded for delivery by: \
             [ADR 0065](0065-pipeline.md), 4 December 2026, in part: the strict gate. \
             The repository still declares its own gate.\n",
        ),
        record(
            "0060-fat.md",
            "# ADR 0060: Fat gate\n\n**Status:** Superseded for delivery by: \
             [ADR 0065](0065-pipeline.md), 4 December 2026, in part: packing.\n",
        ),
        record(
            "0065-pipeline.md",
            "# ADR 0065: Pipeline\n\n**Status:** Accepted.\n",
        ),
    ]
}

#[test]
fn the_delivery_check_rejects_a_current_pointer_to_a_superseded_record() {
    let index = "# Index\n\n## Current delivery decision\n\n\
                 [ADR 0060](0060-fat.md) decides delivery.\n\n## Records\n";
    assert_eq!(
        current_delivery_problems(index, &delivery_records()),
        [
            "ADR 0060, named current for delivery at line 5 of docs/adr/README.md, is \
             superseded for delivery by ADR 0065; name ADR 0065 instead"
        ]
    );
}

#[test]
fn the_delivery_check_accepts_an_older_record_linked_as_history() {
    let index = "# Index\n\n## Current delivery decision\n\n\
                 [ADR 0065](0065-pipeline.md) decides delivery.\n\n\
                 [ADR 0060](0060-fat.md) is history.\n\n## Records\n\n\
                 - [ADR 0060](0060-fat.md): Queue ready landings and batch current waiters\n\
                 - [ADR 0065](0065-pipeline.md): Pipeline\n";
    assert!(current_delivery_problems(index, &delivery_records()).is_empty());
}

#[test]
fn the_delivery_check_accepts_a_record_whose_other_provisions_stand() {
    let index = "# Index\n\n## Current delivery decision\n\n\
                 [ADR 0065](0065-pipeline.md) decides delivery.\n\n\
                 [ADR 0054](0054-gate.md) still decides that the repository declares its gate.\n\n\
                 ## Records\n\n\
                 - [ADR 0054](0054-gate.md): Gate (delivery clauses superseded by ADR 0065)\n";
    assert!(current_delivery_problems(index, &delivery_records()).is_empty());
}

#[test]
fn the_delivery_check_rejects_a_missing_or_a_competing_current_decision() {
    let records = delivery_records();
    assert_eq!(
        current_delivery_problems(
            "# Index\n\n- [ADR 0065](0065-pipeline.md): Pipeline\n",
            &records
        ),
        [
            "docs/adr/README.md names no current delivery decision: link one ADR in the first \
             paragraph under `## Current delivery decision`"
        ]
    );
    assert_eq!(
        current_delivery_problems(
            "# Index\n\n## Current delivery decision\n\n[ADR 0099](0099-gone.md) decides.\n",
            &records
        ),
        [
            "ADR 0099, named current for delivery at line 5 of docs/adr/README.md, has no \
             record in docs/adr"
        ]
    );
    let competing = "# Index\n\nADR 0054 is the current landing decision.\n\n\
                     ## Current delivery decision\n\n[ADR 0065](0065-pipeline.md) decides.\n";
    assert_eq!(
        current_delivery_problems(competing, &records),
        [
            "docs/adr/README.md names 2 current delivery decisions: ADR 0054 (line 3), \
             ADR 0065 (line 7); link one under `## Current delivery decision` and describe the \
             others as history, without calling them current or saying they govern",
            "ADR 0054, named current for delivery at line 3 of docs/adr/README.md, is \
             superseded for delivery by ADR 0065; name ADR 0065 instead",
        ]
    );
}

#[test]
fn the_delivery_check_rejects_the_index_of_6a535de7_for_its_competing_current_decisions() {
    let index_at_6a535de7 = "# Architecture decisions\n\n\
        **Amended 4 December 2026.** Entries 0060 and 0061 name the current landing\n\
        decisions. Keep earlier links and moved records when a decision changes.\n\n\
        - [ADR 0060](0060-fat.md): Queue ready landings and batch current waiters\n\
        - [ADR 0061](0061-lane.md): Verification before and after a trunk push\n\
        - [ADR 0065](0065-pipeline.md) governs trunk verification, promotion and release.\n";
    let records_at_6a535de7 = [
        record(
            "0060-fat.md",
            "# ADR 0060: Fat gate\n\n**Status:** [ADR 0065](0065-pipeline.md) supersedes \
             the fat-gate batching and handoff standard.\n",
        ),
        record(
            "0061-lane.md",
            "# ADR 0061: Lane\n\n**Status:** [ADR 0065](0065-pipeline.md) supersedes the \
             presubmit lane and its budget.\n",
        ),
        record(
            "0065-pipeline.md",
            "# ADR 0065: Pipeline\n\n**Status:** Accepted.\n",
        ),
    ];
    assert_eq!(
        current_delivery_problems(index_at_6a535de7, &records_at_6a535de7),
        [
            "docs/adr/README.md names 3 current delivery decisions: ADR 0060 (line 3), \
             ADR 0061 (line 3), ADR 0065 (line 8); link one under `## Current delivery \
             decision` and describe the others as history, without calling them current or \
             saying they govern"
        ]
    );
}

#[test]
fn the_index_names_one_current_delivery_decision() {
    let index = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/adr/README.md");
    let index = fs::read_to_string(index).expect("read docs/adr/README.md");
    let problems = current_delivery_problems(&index, &adr_texts());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
