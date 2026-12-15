use std::path::Path;
use std::process::Command;

const INTERNAL: &[&str] = &["docs/mission.md", "docs/evidence/", "docs/positioning.md"];

const ALLOWED_ADR_REFERENCES: &[(&str, &str, usize)] = &[
    (
        "docs/adr/0063-start-a-crew-from-langspan.md",
        "hive mind",
        1,
    ),
    (
        "docs/adr/0016-hosted-service-features-out-of-scope.md",
        "hosted service",
        2,
    ),
    (
        "docs/adr/0019-person-facing-surfaces-and-usage-accounting.md",
        "hosted service",
        1,
    ),
    (
        "docs/adr/0043-coordination-protocol.md",
        "hosted service",
        1,
    ),
    (
        "docs/adr/0057-open-core-and-an-optional-team-layer.md",
        "hosted service",
        2,
    ),
];

const REFUSED: &[(&str, &str)] = &[
    (
        "| as a |",
        "the internal planning form (docs/mission.md); write ordinary prose with an example",
    ),
    (
        "| i want |",
        "the internal planning form (docs/mission.md); write ordinary prose with an example",
    ),
    ("jira integration", "a Jira integration, which is not built"),
    (
        "integrates with jira",
        "a Jira integration, which is not built",
    ),
    ("jira support", "a Jira integration, which is not built"),
    (
        "github issues integration",
        "a GitHub issues integration, which is not built",
    ),
    (
        "integrates with github issues",
        "a GitHub issues integration, which is not built",
    ),
    (
        "github issues support",
        "a GitHub issues integration, which is not built",
    ),
    (
        "your agents. on the same page",
        "a retired headline (docs/positioning.md); use the current shipping-layer headline",
    ),
    (
        "run agents in parallel. build as a team",
        "a retired headline (docs/positioning.md); use the current shipping-layer headline",
    ),
    (
        "the open-source coordination layer",
        "a retired headline (docs/positioning.md); use the current shipping-layer headline",
    ),
    (
        "hive mind",
        "an avoided metaphor (docs/positioning.md); describe each agent keeping its own harness and context",
    ),
    (
        "hive-mind",
        "an avoided metaphor (docs/positioning.md); describe each agent keeping its own harness and context",
    ),
    (
        "langspan is an orchestrator",
        "an inaccurate category (docs/positioning.md); say the lead orchestrates and LangSpan coordinates",
    ),
    (
        "langspan orchestrates",
        "an inaccurate category (docs/positioning.md); say the lead orchestrates and LangSpan coordinates",
    ),
    (
        "saves tokens",
        "an unsupported token-savings claim (docs/positioning.md); cite measured trial totals instead",
    ),
    (
        "token savings",
        "an unsupported token-savings claim (docs/positioning.md); cite measured trial totals instead",
    ),
    (
        "reduces token usage",
        "an unsupported token-savings claim (docs/positioning.md); cite measured trial totals instead",
    ),
    (
        "cuts token",
        "an unsupported token-savings claim (docs/positioning.md); cite measured trial totals instead",
    ),
    (
        "enterprise features",
        "an unbuilt enterprise offering (docs/positioning.md); describe only the Apache-2.0 local product",
    ),
    (
        "enterprise tier",
        "an unbuilt enterprise offering (docs/positioning.md); describe only the Apache-2.0 local product",
    ),
    (
        "enterprise plan",
        "an unbuilt enterprise offering (docs/positioning.md); describe only the Apache-2.0 local product",
    ),
    (
        "enterprise edition",
        "an unbuilt enterprise offering (docs/positioning.md); describe only the Apache-2.0 local product",
    ),
    (
        "hosted tier",
        "an unbuilt hosted service (docs/positioning.md); describe only the local coordinator",
    ),
    (
        "hosted service",
        "an unbuilt hosted service (docs/positioning.md); describe only the local coordinator",
    ),
    (
        "hosted cloud",
        "an unbuilt hosted service (docs/positioning.md); describe only the local coordinator",
    ),
    (
        "cloud tier",
        "an unbuilt hosted service (docs/positioning.md); describe only the local coordinator",
    ),
    (
        "langspan cloud",
        "an unbuilt hosted service (docs/positioning.md); describe only the local coordinator",
    ),
];

fn public_markdown(root: &Path) -> Vec<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--", "*.md"])
        .output()
        .unwrap();
    assert!(output.status.success(), "git ls-files failed");
    String::from_utf8(output.stdout)
        .unwrap()
        .split('\0')
        .filter(|path| !path.is_empty() && !INTERNAL.iter().any(|skip| path.starts_with(skip)))
        .map(str::to_owned)
        .collect()
}

fn refusal_hits(file: &str, text: &str) -> Vec<(String, &'static str, String)> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let lower = line.to_lowercase();
        for (phrase, why) in REFUSED {
            if lower.contains(phrase) {
                found.push((
                    file.to_owned(),
                    *phrase,
                    format!("{file}:{}: \"{phrase}\" states {why}", index + 1),
                ));
            }
        }
    }
    found
}

fn refusals(file: &str, text: &str) -> Vec<String> {
    refusal_hits(file, text)
        .into_iter()
        .map(|(_, _, message)| message)
        .collect()
}

#[test]
fn a_planted_planning_form_or_jira_claim_is_refused() {
    let planted = "Intro\n| As a | developer |\nLangSpan integrates with Jira.\n";
    assert_eq!(refusals("x.md", planted).len(), 2);
    assert!(refusals("x.md", "Jira epics describe the intended workflow.\n").is_empty());
    assert_eq!(
        refusals("x.md", "LangSpan integrates with GitHub issues.\n").len(),
        1
    );
}

#[test]
fn planted_positioning_violations_are_refused() {
    for (line, expected) in [
        ("Your agents. On the same page.", "retired headline"),
        (
            "Run agents in parallel. Build as a team.",
            "retired headline",
        ),
        ("The open-source coordination layer.", "retired headline"),
        ("Agents act as a hive mind.", "avoided metaphor"),
        (
            "LangSpan is an orchestrator for agents.",
            "inaccurate category",
        ),
        ("LangSpan saves tokens on every run.", "token-savings claim"),
        ("Measured token savings across runs.", "token-savings claim"),
        (
            "Coming soon: enterprise features and a hosted tier.",
            "unbuilt enterprise offering",
        ),
        ("Sign up for our hosted service.", "unbuilt hosted service"),
    ] {
        let hits = refusals("x.md", line);
        assert!(
            hits.iter().any(|hit| hit.contains(expected)),
            "{line}: {hits:?}"
        );
    }
    assert!(
        refusals(
            "x.md",
            "The shipping layer for AI coding agents coordinates edits locally.\n"
        )
        .is_empty()
    );
}

#[test]
fn public_markdown_keeps_the_planning_form_and_unbuilt_integrations_out() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = public_markdown(root);
    assert!(
        files.len() > 50,
        "public_markdown found only {} files; the scan is broken",
        files.len()
    );
    let mut allowed_counts = vec![0usize; ALLOWED_ADR_REFERENCES.len()];
    let mut found = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        for (hit_file, phrase, message) in refusal_hits(file, &text) {
            if let Some(slot) =
                ALLOWED_ADR_REFERENCES
                    .iter()
                    .position(|(allowed_file, allowed_phrase, _)| {
                        *allowed_file == hit_file && *allowed_phrase == phrase
                    })
            {
                allowed_counts[slot] += 1;
                if allowed_counts[slot] > ALLOWED_ADR_REFERENCES[slot].2 {
                    found.push(message);
                }
            } else {
                found.push(message);
            }
        }
    }
    for ((file, phrase, limit), count) in ALLOWED_ADR_REFERENCES.iter().zip(allowed_counts) {
        if count < *limit {
            found.push(format!(
                "{file}: \"{phrase}\" now appears {count} times; lower its allowance from {limit} to {count} in tests/public_claims.rs"
            ));
        }
    }
    assert!(
        found.is_empty(),
        "public docs keep out the internal planning form, retired positioning claims and unbuilt offerings; \
         reword each line to match docs/positioning.md:\n{}",
        found.join("\n")
    );
}

const HEADLESS_SENTENCES: &[&str] = &[
    "`langspan watch --ndjson` prints one JSON line per event.",
    "`langspan status --json` adds `summary` counts.",
    "`langspan session list`, `langspan claim`, `langspan release` and `langspan gate status` script sessions, leases and check receipts.",
    "Claude Code installs its status line: `langspan install --hosts claude-code --statusline on --apply`.",
    "A shell prompt shows the same line with `langspan statusline --root /path/to/checkout`.",
    "Powered by [WCP, the Workspace Coordination Protocol](docs/wcp.md).",
    "Recorded terminal, scripted session: one agent waits for a file; another pauses on a breaking change, then both resume.",
];

#[test]
fn readme_headless_sentences_have_claim_entries() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
    let claims: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("docs/claims.json")).unwrap())
            .unwrap();
    let entries = claims.as_array().unwrap();
    assert!(
        readme.contains("## Run it headless"),
        "missing Run it headless"
    );
    assert!(
        readme.contains("## A status bar in your harness"),
        "missing status bar section"
    );
    assert!(
        readme.contains("langspan watch --ndjson --max-lines 1"),
        "missing watch example"
    );
    let bar = readme
        .split_once("## A status bar in your harness")
        .unwrap()
        .1
        .split_once("\n## ")
        .unwrap()
        .0;
    for name in ["Codex", "Antigravity", "Cursor", "Grok", "Hermes"] {
        assert!(!bar.contains(name), "status bar names {name}");
    }
    for sentence in HEADLESS_SENTENCES {
        assert!(readme.contains(sentence), "README lacks {sentence}");
        assert!(
            refusals("README.md", sentence).is_empty(),
            "public claims refuse {sentence}: {:?}",
            refusals("README.md", sentence)
        );
        assert!(
            entries.iter().any(|entry| {
                entry.get("sentence").and_then(|value| value.as_str()) == Some(*sentence)
                    && entry.get("id").and_then(|value| value.as_str()).is_some()
                    && entry
                        .get("evidence")
                        .and_then(|value| value.as_str())
                        .is_some()
                    && entry
                        .get("reproduce")
                        .and_then(|value| value.as_str())
                        .is_some()
                    && entry
                        .get("values")
                        .and_then(|value| value.as_object())
                        .is_some_and(|values| values.is_empty())
            }),
            "docs/claims.json lacks an entry for {sentence}"
        );
    }
}

const STORY_SENTENCES: &[&str] = &[
    "[One TUI](#follow-the-work-in-the-terminal); also [fully headless](#run-it-headless); also [a status bar in your own harness](#a-status-bar-in-your-harness); all powered by [WCP](docs/wcp.md).",
    "MCP connects agents to tools; WCP connects agents to each other.",
];

fn claim_entry_for(entries: &[serde_json::Value], sentence: &str) -> bool {
    entries.iter().any(|entry| {
        entry.get("sentence").and_then(|value| value.as_str()) == Some(sentence)
            && ["id", "evidence", "reproduce"]
                .iter()
                .all(|key| entry.get(*key).and_then(|value| value.as_str()).is_some())
            && entry
                .get("values")
                .and_then(|value| value.as_object())
                .is_some_and(|values| values.is_empty())
    })
}

#[test]
fn readme_opens_with_the_four_part_story() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
    let claims: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("docs/claims.json")).unwrap())
            .unwrap();
    let entries = claims.as_array().unwrap();
    let opening = readme.split_once("\n## ").unwrap().0;
    for sentence in STORY_SENTENCES {
        assert!(
            opening.contains(sentence),
            "README opening lacks {sentence}"
        );
        assert!(
            refusals("README.md", sentence).is_empty(),
            "public claims refuse {sentence}"
        );
        assert!(
            claim_entry_for(entries, sentence),
            "docs/claims.json lacks an entry for {sentence}"
        );
    }
    for anchor in [
        "#follow-the-work-in-the-terminal",
        "#run-it-headless",
        "#a-status-bar-in-your-harness",
    ] {
        let heading = anchor.trim_start_matches('#').replace('-', " ");
        assert!(
            readme.lines().any(|line| line
                .strip_prefix("## ")
                .is_some_and(|title| title.to_lowercase() == heading)),
            "README has no section for {anchor}"
        );
    }
    let story = opening.find(STORY_SENTENCES[0]).unwrap();
    let recording = opening.find("docs/assets/recordings/story.gif");
    assert!(
        recording.is_some_and(|at| story < at),
        "the story precedes the recording in the README opening"
    );
    let protocol = std::fs::read_to_string(root.join("docs/wcp.md")).unwrap();
    assert!(
        protocol.contains("(../spec/wcp/v0.1/spec.md)"),
        "docs/wcp.md does not point at spec/wcp/v0.1"
    );
}

#[test]
fn readme_wcp_link_names_the_protocol() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let protocol = std::fs::read_to_string(root.join("docs/wcp.md")).unwrap();
    assert!(
        protocol.contains("# Workspace coordination protocol (WCP)"),
        "docs/wcp.md does not name the protocol"
    );
    assert!(
        protocol.contains("**WCP (Workspace Coordination Protocol)**"),
        "docs/wcp.md does not define WCP"
    );
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
    assert!(readme.contains("Powered by [WCP, the Workspace Coordination Protocol](docs/wcp.md)."));
}
