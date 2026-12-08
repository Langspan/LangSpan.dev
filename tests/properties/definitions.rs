//! Properties of `definitions::compare` (issue #265). Compiled into the
//! library's tests from `src/checks/definitions.rs`, as `compare`, `Branch`,
//! `Definition`, and `Use` are private to the crate.
//!
//! - With time remaining, `compare` returns a prefix of the full unbounded
//!   findings list, capped at `MAX_SYMBOL_FINDINGS` and `FINDINGS_BYTES`,
//!   and `more` is the exact count of findings omitted past those bounds
//!   (including per-line deduplication past the cap).
//! - Past its `deadline`, `compare` stops immediately and reports `cut = true`
//!   whenever there is a definition comparison to perform.

use super::*;
use proptest::prelude::*;

// Each property module of the library loads its own copy.
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "generators.rs"]
mod generators;

use generators as g;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/definitions.txt"
        ),
        96,
    )
}

const NAMES: [&str; 4] = ["save", "load", "sync", "run"];

const LANGUAGES: [Language; 6] = [
    Language::Rust,
    Language::TypeScript,
    Language::Tsx,
    Language::C,
    Language::CHeader,
    Language::Python,
];

fn signature(language: Language, name: &str, params: usize) -> String {
    match language {
        Language::Rust => {
            let args: Vec<String> = (0..params).map(|i| format!("p{i}: u32")).collect();
            format!("pub fn {name}({})", args.join(", "))
        }
        Language::TypeScript | Language::Tsx => {
            let args: Vec<String> = (0..params).map(|i| format!("p{i}: number")).collect();
            format!("export function {name}({})", args.join(", "))
        }
        Language::C | Language::CHeader => {
            let args: Vec<String> = (0..params).map(|i| format!("int p{i}")).collect();
            let list = if args.is_empty() {
                "void".to_owned()
            } else {
                args.join(", ")
            };
            format!("void {name}({list})")
        }
        Language::Python => {
            let args: Vec<String> = (0..params).map(|i| format!("p{i}")).collect();
            format!("def {name}({})", args.join(", "))
        }
        _ => format!("pub fn {name}()"),
    }
}

fn def_path(language: Language, slot: usize, long: bool) -> String {
    let ext = match language {
        Language::Rust => "rs",
        Language::TypeScript => "ts",
        Language::Tsx => "tsx",
        Language::C => "c",
        Language::CHeader => "h",
        Language::Python => "py",
        _ => "rs",
    };
    if long {
        let pad = "\"".repeat(220);
        format!("src/{pad}-{slot}.{ext}")
    } else {
        format!("src/f{slot}.{ext}")
    }
}

fn definition_strategy(long: bool) -> impl Strategy<Value = Definition> {
    (
        prop::sample::select(&LANGUAGES[..]),
        prop::sample::select(&NAMES[..]),
        0_usize..3,
        1_u32..50,
        0_usize..=3,
        prop_oneof![
            2 => (0_usize..=3).prop_map(Some),
            2 => Just(None),
        ],
        any::<bool>(),
    )
        .prop_map(
            move |(language, name, slot, line, before_params, after_params, renamed)| {
                let before = if after_params.is_none() && long {
                    "\"".repeat(MAX_SYMBOL_FINDING_TEXT)
                } else {
                    signature(language, name, before_params)
                };
                let after = after_params.map(|n| signature(language, name, n));
                let renamed_to = (after.is_none() && renamed).then(|| {
                    if long {
                        "\"".repeat(MAX_SYMBOL_FINDING_TEXT)
                    } else {
                        format!("{name}_v2")
                    }
                });
                Definition {
                    path: def_path(language, slot, long),
                    language,
                    name: name.to_owned(),
                    kind: SymbolKind::Function,
                    line,
                    before,
                    after,
                    renamed_to,
                }
            },
        )
}

fn use_strategy(long: bool) -> impl Strategy<Value = Use> {
    (
        prop::sample::select(&LANGUAGES[..]),
        prop::sample::select(&NAMES[..]),
        0_usize..2,
        1_u32..48,
        prop_oneof![
            3 => (0_u32..=3, any::<bool>()).prop_map(Some),
            1 => Just(None),
        ],
    )
        .prop_map(move |(language, name, slot, line, call)| Use {
            path: def_path(language, slot, long),
            language,
            name: name.to_owned(),
            line,
            call,
        })
}

fn family_pair() -> impl Strategy<Value = (Language, Language)> {
    prop::sample::select(
        &[
            (Language::Rust, Language::Rust),
            (Language::TypeScript, Language::Tsx),
            (Language::Tsx, Language::TypeScript),
            (Language::C, Language::CHeader),
            (Language::CHeader, Language::C),
            (Language::Python, Language::Python),
        ][..],
    )
}

fn dense_overflow_strategy(long: bool) -> impl Strategy<Value = Vec<Branch>> {
    (
        family_pair(),
        prop::sample::select(&NAMES[..]),
        any::<bool>(),
        prop::collection::vec(1_u32..=60, 35..=70),
    )
        .prop_map(move |((def_lang, use_lang), name, removed, lines)| {
            let def = if removed {
                Definition {
                    path: def_path(def_lang, 0, long),
                    language: def_lang,
                    name: name.to_owned(),
                    kind: SymbolKind::Function,
                    line: 1,
                    before: if long {
                        "\"".repeat(MAX_SYMBOL_FINDING_TEXT)
                    } else {
                        signature(def_lang, name, 1)
                    },
                    after: None,
                    renamed_to: long.then(|| "\"".repeat(MAX_SYMBOL_FINDING_TEXT)),
                }
            } else {
                Definition {
                    path: def_path(def_lang, 0, long),
                    language: def_lang,
                    name: name.to_owned(),
                    kind: SymbolKind::Function,
                    line: 1,
                    before: signature(def_lang, name, 1),
                    after: Some(signature(def_lang, name, 2)),
                    renamed_to: None,
                }
            };
            let uses: Vec<Use> = lines
                .into_iter()
                .map(|line| Use {
                    path: def_path(use_lang, 1, long),
                    language: use_lang,
                    name: name.to_owned(),
                    line,
                    call: Some((1, false)),
                })
                .collect();
            let b0_name = if long {
                format!("b0-{}", "\"".repeat(240))
            } else {
                "branch-0".to_owned()
            };
            let b1_name = if long {
                format!("b1-{}", "\"".repeat(240))
            } else {
                "branch-1".to_owned()
            };
            vec![
                Branch {
                    name: b0_name,
                    changed: vec![def],
                    uses: Vec::new(),
                    added: BTreeSet::new(),
                },
                Branch {
                    name: b1_name,
                    changed: Vec::new(),
                    uses,
                    added: BTreeSet::new(),
                },
            ]
        })
}

fn branches_strategy() -> impl Strategy<Value = Vec<Branch>> {
    let general = prop_oneof![3 => Just(false), 1 => Just(true)].prop_flat_map(|long| {
        let count = 2_usize..=3;
        prop::collection::vec(
            (
                prop::collection::vec(definition_strategy(long), 0..=4),
                prop::collection::vec(use_strategy(long), 0..=55),
                prop::collection::vec(
                    (
                        prop::sample::select(&LANGUAGES[..]),
                        prop::sample::select(&NAMES[..]),
                    ),
                    0..=2,
                ),
            ),
            count,
        )
        .prop_map(move |raw| {
            raw.into_iter()
                .enumerate()
                .map(|(idx, (changed, uses, added))| Branch {
                    name: if long {
                        format!("b{idx}-{}", "\"".repeat(240))
                    } else {
                        format!("branch-{idx}")
                    },
                    changed,
                    uses,
                    added: added
                        .into_iter()
                        .map(|(lang, name)| (family(lang), name.to_owned()))
                        .collect(),
                })
                .collect()
        })
    });
    // Mix general multi-language cases with dense cases that cross
    // `MAX_SYMBOL_FINDINGS` (32) and long-text cases that cross
    // `FINDINGS_BYTES` (32 KiB) before or alongside the count cap.
    prop_oneof![
        2 => general,
        2 => dense_overflow_strategy(false),
        1 => dense_overflow_strategy(true),
    ]
}

/// Straightforward unbounded reference implementation of `compare`: scans
/// every use directly without `MAX_SYMBOL_FINDINGS`, `FINDINGS_BYTES`,
/// `uses_by_name`, or `deadline`.
fn unbounded_compare(branches: &[Branch]) -> Vec<SymbolFinding> {
    let mut all = Vec::new();
    let mut seen = BTreeSet::new();
    let clean_text = |s: &str| clean(s, MAX_SYMBOL_FINDING_TEXT);
    let make =
        |kind, a: &Branch, d: &Definition, b: &Branch, path: &str, line: u32| SymbolFinding {
            finding: kind,
            name: clean_text(&d.name),
            branch: clean_text(&a.name),
            path: clean_text(&d.path),
            line: d.line.max(1),
            before: clean_text(&d.before),
            after: d.after.as_deref().map(clean_text),
            renamed_to: d.renamed_to.as_deref().map(clean_text),
            other_branch: clean_text(&b.name),
            other_path: clean_text(path),
            other_line: line.max(1),
            other_after: None,
            args: None,
            takes: None,
        };
    for (i, a) in branches.iter().enumerate() {
        for (j, b) in branches.iter().enumerate() {
            if i == j {
                continue;
            }
            for d in a.changed.iter().filter(|d| !d.before.is_empty()) {
                let fam = family(d.language);
                if let Some(after) = &d.after
                    && i < j
                {
                    for other in &b.changed {
                        if let Some(other_after) = &other.after
                            && other.path == d.path
                            && other.name == d.name
                            && other.kind == d.kind
                            && !langspan_graph::same_signature(after, other_after)
                        {
                            all.push(SymbolFinding {
                                other_after: Some(clean_text(other_after)),
                                ..make(
                                    SymbolFindingKind::BothChanged,
                                    a,
                                    d,
                                    b,
                                    &other.path,
                                    other.line,
                                )
                            });
                        }
                    }
                }
                let touches = b.added.contains(&(fam, d.name.clone()))
                    || b.changed
                        .iter()
                        .any(|o| o.name == d.name && family(o.language) == fam);
                if touches {
                    continue;
                }
                let arities = match &d.after {
                    Some(after) => match (arity(d.language, &d.before), arity(d.language, after)) {
                        (Some(old), Some(new)) => Some((old, new)),
                        _ => continue,
                    },
                    None => None,
                };
                for used in &b.uses {
                    if used.name != d.name || family(used.language) != fam {
                        continue;
                    }
                    let mismatch = match arities {
                        Some((old, new)) => match used.call {
                            Some((args, member))
                                if old.fits(args, member) && !new.fits(args, member) =>
                            {
                                Some((args, new))
                            }
                            _ => continue,
                        },
                        None => None,
                    };
                    if !seen.insert((i, j, d.name.clone(), used.path.clone(), used.line)) {
                        continue;
                    }
                    all.push(match mismatch {
                        Some((args, new)) => SymbolFinding {
                            args: Some(args),
                            takes: Some(new),
                            ..make(
                                SymbolFindingKind::ChangedAndCalled,
                                a,
                                d,
                                b,
                                &used.path,
                                used.line,
                            )
                        },
                        None => make(
                            SymbolFindingKind::RemovedAndUsed,
                            a,
                            d,
                            b,
                            &used.path,
                            used.line,
                        ),
                    });
                }
            }
        }
    }
    all
}

fn finding_bytes(f: &SymbolFinding) -> usize {
    serde_json::to_vec(f).map_or(FINDINGS_BYTES, |json| json.len() + 1)
}

proptest! {
    #![proptest_config(config())]

    /// Issue #265: bounded findings are an exact prefix of the unbounded list
    /// within `MAX_SYMBOL_FINDINGS` and `FINDINGS_BYTES`, `more` is the exact
    /// count of omitted findings, and an expired deadline stops immediately
    /// with `cut = true`.
    #[test]
    fn bounded_findings_are_a_prefix_of_the_unbounded_list_and_more_is_exact(
        branches in branches_strategy(),
    ) {
        let far = Instant::now() + Duration::from_secs(3600);
        let (findings, more, cut) = compare(&branches, far);
        let unbounded = unbounded_compare(&branches);

        prop_assert!(!cut);
        prop_assert!(findings.len() <= MAX_SYMBOL_FINDINGS);
        prop_assert!(findings.len() <= unbounded.len());
        prop_assert_eq!(&findings[..], &unbounded[..findings.len()]);
        prop_assert_eq!(findings.len() + more as usize, unbounded.len());

        // Serialized byte cap holds and the returned prefix is maximal under
        // both `MAX_SYMBOL_FINDINGS` and `FINDINGS_BYTES`.
        let used_bytes: usize = findings.iter().map(finding_bytes).sum();
        prop_assert!(
            used_bytes <= FINDINGS_BYTES,
            "findings took {used_bytes} bytes > {FINDINGS_BYTES}"
        );
        if findings.len() < unbounded.len() {
            let at_count_cap = findings.len() == MAX_SYMBOL_FINDINGS;
            let next_exceeds_bytes =
                used_bytes + finding_bytes(&unbounded[findings.len()]) > FINDINGS_BYTES;
            prop_assert!(
                at_count_cap || next_exceeds_bytes,
                "truncated early at {} of {} ({used_bytes} bytes)",
                findings.len(),
                unbounded.len()
            );
        }

        // Past deadline: stops before producing findings and reports `cut = true`
        // whenever there is any branch pair with a non-empty changed definition.
        let has_work = branches.len() >= 2
            && branches
                .iter()
                .any(|b| b.changed.iter().any(|d| !d.before.is_empty()));
        let expired = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        let (cut_findings, cut_more, was_cut) = compare(&branches, expired);
        prop_assert_eq!(cut_findings, Vec::new());
        prop_assert_eq!(cut_more, 0);
        prop_assert_eq!(was_cut, has_work);
    }
}
