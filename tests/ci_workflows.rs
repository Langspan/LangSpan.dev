#![cfg(unix)]
//! The workflows that provide required checks also run on merge-queue
//! commits, and scripts/ci-changes.sh, which each check.yml job runs to
//! decide what the change touches, decides from the merge group's base
//! there. It runs here with bash in temporary git repositories. The tests
//! that run under nextest and the report of those that passed only on retry
//! are checked here too.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

mod support;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    let path = root().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn workflow(name: &str) -> String {
    read(&format!(".github/workflows/{name}"))
}

/// The text of one job in a workflow: from `  id:` to the next job.
fn job(text: &str, id: &str) -> String {
    let header = format!("  {id}:");
    let mut lines = text.lines().skip_while(|line| *line != header);
    let first = lines.next().unwrap_or_else(|| panic!("no job {id}"));
    let body = lines.take_while(|line| line.is_empty() || line.starts_with("   "));
    std::iter::once(first)
        .chain(body)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn lane_checkout_covers_the_exact_revert_branch_matcher() {
    let script = read("scripts/ci-changes.sh");
    let (prefixes, _) = script
        .split_once("${REVERT_BRANCH:-} =~ ^(")
        .expect("exact-revert branch matcher")
        .1
        .split_once(')')
        .expect("revert prefix alternatives");
    let conditions: Vec<_> = prefixes
        .split('|')
        .map(|prefix| format!("startsWith(github.head_ref, '{prefix}')"))
        .collect();
    let lane = job(&workflow("check.yml"), "lane");
    let checkout = steps(&lane)
        .into_iter()
        .find(|step| step.contains("uses: actions/checkout@"))
        .expect("lane checkout");
    let depth = checkout
        .lines()
        .find_map(|line| line.trim().strip_prefix("fetch-depth: "))
        .expect("checkout fetch-depth");
    assert_eq!(
        depth,
        format!("${{{{ ({}) && '0' || '2' }}}}", conditions.join(" || "))
    );
}

#[test]
fn frozen_decisions_authenticate_both_fetches_before_running_candidate_code() {
    let text = workflow("decision-oracle.yml");
    assert!(text.contains("\npermissions:\n  contents: read\njobs:"));
    assert_eq!(text.matches("permissions:").count(), 1);
    let steps = steps(&job(&text, "decisions"));
    let [checkout, prepare, compare] = steps.as_slice() else {
        panic!("split checkout, authenticated fetches and oracle execution into separate steps");
    };
    assert!(checkout.contains("uses: actions/checkout@"));
    assert!(checkout.contains("\n          persist-credentials: false"));
    assert!(prepare.contains("\n        env:\n          FETCH_TOKEN: ${{ github.token }}"));
    assert_eq!(text.to_lowercase().matches("github.token").count(), 1);
    assert!(!text.to_lowercase().contains("secrets."));
    assert!(!compare.contains("FETCH_TOKEN"));
    assert!(!prepare.contains("GITHUB_ENV") && !prepare.contains("git config"));
    assert!(prepare.contains("printf 'x-access-token:%s' \"$FETCH_TOKEN\" | base64"));
    assert!(prepare.contains("export AUTH_HEADER"));
    let fetches: Vec<_> = prepare
        .lines()
        .filter(|line| line.split_whitespace().any(|word| word == "fetch"))
        .collect();
    assert_eq!(
        fetches.len(),
        2,
        "authenticate the base and fallback fetches"
    );
    assert_eq!(
        text.split_whitespace()
            .filter(|&word| word == "fetch")
            .count(),
        fetches.len()
    );
    for fetch in fetches {
        assert!(fetch.contains("--config-env=") && fetch.contains(".extraheader=AUTH_HEADER"));
    }
    assert!(!prepare.contains("bash ") && !prepare.contains("cargo "));
    assert!(
        compare.contains(
            "bash \"$RUNNER_TEMP/frozen-decision-oracle.sh\" \"$BASE_SHA\" \"$HEAD_SHA\""
        )
    );
}

#[test]
fn release_uses_the_reference_renderer_exercised_by_workflow_ci() {
    let release = job(&workflow("release.yml"), "release-please");
    let checks = job(&workflow("check.yml"), "workflows");
    assert!(release.contains("\n    permissions:\n      actions: read\n      contents: read\n      issues: read\n    outputs:"));
    let prepare = "sh .github/release-please/prepare.sh release-please-action";
    let [release_revision, ci_revision] = [
        (release, "node release-please-action/dist/index.js"),
        (
            checks,
            "node tests/ci_workflows/release-references.cjs release-please-action",
        ),
    ]
    .map(|(job, invoke)| {
        let (setup, prepared) = job
            .split_once(prepare)
            .expect("prepare the pinned generator");
        let checkout = steps(setup)
            .into_iter()
            .find(|step| step.contains("repository: googleapis/release-please-action"))
            .expect("check out the generator before patching it");
        assert!(checkout.contains("uses: actions/checkout@"));
        assert!(checkout.contains("path: release-please-action"));
        assert!(checkout.contains("persist-credentials: false"));
        let revision = checkout
            .lines()
            .find_map(|line| line.trim().strip_prefix("ref: "))
            .and_then(|value| value.split_whitespace().next())
            .expect("pin the generator revision");
        assert!(revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(
            prepared.contains(invoke),
            "use the prepared generator in {job}"
        );
        revision.to_owned()
    });
    assert_eq!(release_revision, ci_revision);
}

const HOSTED_PUBLISH: [&str; 15] = [
    ".github/workflows/next.yml",
    ".github/workflows/release.yml",
    ".github/workflows/npm-publish.yml",
    ".github/workflows/release-build.yml",
    "tools/release-smoke",
    "packaging/npm/stage.js",
    "packaging/npm/install.js",
    "packaging/npm/test/package.test.js",
    "packaging/npm/bin/langspan.js",
    "release-please-config.json",
    "scripts/install.sh",
    "scripts/homebrew-formula.sh",
    "scripts/green-sha.sh",
    ".github/workflows/latest-train.yml",
    ".github/latest-train/gates.sh",
];

const HOSTED_GATE: [&str; 23] = [
    "tests/critical_flows",
    "tools/gate-checks",
    "scripts/gate-checks.sh",
    "scripts/content-blocklist.txt",
    "scripts/ratchets/file-ceilings.tsv",
    ".github/workflows/decision-oracle.yml",
    "scripts/frozen-decision-oracle.sh",
    ".langspan/decision-approvals.json",
    ".langspan/decision-approvals/swarm.golden",
    ".claude/settings.json",
    ".claude/hooks",
    "scripts/check.sh",
    "scripts/test-foreign-home.sh",
    ".config/nextest.toml",
    "scripts/demo-two-developers.sh",
    "scripts/ci-changes.sh",
    "scripts/install-ci-tools.sh",
    ".github/workflows/typescript-client.yml",
    ".github/workflows/macos-postmerge.yml",
    "scripts/ci-shard-results.sh",
    ".github/workflows/test-integrity.yml",
    "scripts/verify-promotion.sh",
    "scripts/land-gate.sh",
];

const HOSTED_WRITE_TOKEN: [&str; 3] = [
    ".github/workflows/incident-guard.yml",
    ".github/workflows/ratchet-tighten.yml",
    ".github/workflows/prune-landed-branches.yml",
];

fn hosted_policy() -> Vec<String> {
    let policy: serde_json::Value =
        serde_json::from_str(&read(".langspan/promotion.json")).unwrap();
    policy["hosted_policy"]
        .as_array()
        .expect("hosted_policy is a list")
        .iter()
        .map(|path| path.as_str().expect("each hosted path is a string").into())
        .collect()
}

fn repository_paths_run_by(name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in workflow(name).lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        for word in line.split(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c))) {
            let word = word.trim_end_matches('.');
            let parts: Vec<&str> = word.split('/').collect();
            for at in 0..parts.len() {
                match &parts[at..] {
                    [".github", "latest-train", file, ..] => {
                        found.push(format!(".github/latest-train/{file}"));
                    }
                    ["scripts", file, ..] => found.push(format!("scripts/{file}")),
                    ["tools", tool, ..] => found.push(format!("tools/{tool}")),
                    ["packaging", "npm", file] => found.push(format!("packaging/npm/{file}")),
                    ["packaging", file] if file.contains('.') => {
                        found.push(format!("packaging/{file}"));
                    }
                    _ => {}
                }
            }
        }
    }
    found
}

#[test]
fn hosted_policy_holds_every_publishing_workflow_and_each_file_it_runs() {
    let hosted = hosted_policy();
    let writes_fixtures_without_a_write_token =
        ["scripts/release-fixtures.sh", "scripts/golden-stores.sh"];
    let licence_notice_inputs_that_run_nothing = ["packaging/about.toml", "packaging/about.hbs"];
    for name in [
        "next.yml",
        "release.yml",
        "npm-publish.yml",
        "release-build.yml",
        "latest-train.yml",
    ] {
        let file = format!(".github/workflows/{name}");
        assert!(hosted.contains(&file), "hosted_policy lacks {file}");
        let run = repository_paths_run_by(name);
        assert!(!run.is_empty(), "{name} names no repository file");
        for path in run {
            assert!(
                hosted.contains(&path)
                    || writes_fixtures_without_a_write_token.contains(&path.as_str())
                    || licence_notice_inputs_that_run_nothing.contains(&path.as_str()),
                "{name} runs {path}, which is not hosted policy: a change to it would publish without the owner's review"
            );
        }
    }
    for path in HOSTED_PUBLISH {
        assert!(
            hosted.iter().any(|p| p == path),
            "hosted_policy lacks {path}"
        );
    }
    let npm = workflow("npm-publish.yml");
    assert!(
        npm.contains(
            "working-directory: packaging/npm\n        run: node --test test/package.test.js"
        ),
        "npm-publish.yml runs the package's test, which is why it is hosted policy"
    );
    assert!(
        read("release-please-config.json").contains("\"path\": \"packaging/npm/package.json\"")
            && !hosted
                .iter()
                .any(|p| p == "packaging/npm" || p == "packaging"),
        "release-please bumps packaging/npm/package.json in every release pull request, and next.yml pauses @next when a hosted path changes, so list files there, never the directory"
    );
}

fn files_stage_js_copies_into_the_npm_package() -> Vec<String> {
    let stage = read("packaging/npm/stage.js");
    let lines: Vec<&str> = stage.lines().collect();
    let mut copied = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let Some(list) = line
            .trim()
            .strip_prefix("for (const file of [")
            .and_then(|rest| rest.strip_suffix("]) {"))
        else {
            continue;
        };
        let from = lines[at + 1];
        assert!(from.contains("fs.copyFileSync(path.join(__dirname, "));
        let prefix = if from.contains("__dirname, '..', '..', file)") {
            ""
        } else {
            assert!(from.contains("__dirname, file)"), "{from}");
            "packaging/npm/"
        };
        for name in list.split(", ") {
            copied.push(format!("{prefix}{}", name.trim_matches('\'')));
        }
    }
    assert_eq!(
        stage.matches("copyFileSync").count(),
        2,
        "stage.js copies files in a way this test does not read"
    );
    assert_eq!(
        stage.matches("writeFileSync").count(),
        2,
        "stage.js writes a file this test does not know: it writes package.json and SHA256SUMS"
    );
    copied
}

#[test]
fn hosted_policy_holds_every_file_stage_js_copies_into_the_npm_package() {
    let hosted = hosted_policy();
    let text_that_nothing_executes = ["packaging/npm/README.md", "LICENSE", "NOTICE"];
    let copied = files_stage_js_copies_into_the_npm_package();
    assert!(copied.len() >= 5, "{copied:?}");
    for path in copied {
        assert!(root().join(&path).is_file(), "stage.js copies {path}");
        assert!(
            hosted.contains(&path) || text_that_nothing_executes.contains(&path.as_str()),
            "stage.js copies {path} into the published package, and it is not hosted policy"
        );
    }
    let manifest: serde_json::Value =
        serde_json::from_str(&read("packaging/npm/package.json")).unwrap();
    for (name, script) in manifest["bin"].as_object().expect("bin is a map") {
        let path = format!("packaging/npm/{}", script.as_str().unwrap());
        assert!(hosted.contains(&path), "the package's bin {name} is {path}");
    }
}

#[test]
fn hosted_policy_is_the_publishing_and_gate_sets_as_literal_paths_that_exist() {
    let paths = hosted_policy();
    let mut expected = BTreeSet::new();
    let repeated_constants: Vec<_> = HOSTED_PUBLISH
        .into_iter()
        .chain(HOSTED_GATE)
        .chain(HOSTED_WRITE_TOKEN)
        .filter(|path| !expected.insert(*path))
        .collect();
    let mut listed = BTreeSet::new();
    let repeated_policy: Vec<_> = paths
        .iter()
        .map(String::as_str)
        .filter(|path| !listed.insert(*path))
        .collect();
    assert!(
        listed == expected && repeated_constants.is_empty() && repeated_policy.is_empty(),
        "Missing from HOSTED_PUBLISH/HOSTED_GATE/HOSTED_WRITE_TOKEN in tests/ci_workflows.rs: {:?}\n\
         Missing from .langspan/promotion.json hosted_policy: {:?}\n\
         Duplicate paths in hosted_policy: {repeated_policy:?}; in the constants: {repeated_constants:?}\n\
         Edit the owner-reviewed .langspan/promotion.json hosted_policy and the matching constant in tests/ci_workflows.rs (the reviewed second copy) together.",
        listed.difference(&expected).collect::<Vec<_>>(),
        expected.difference(&listed).collect::<Vec<_>>(),
    );
    for implied in [".langspan/promotion.json", ".github/workflows/check.yml"] {
        assert!(
            !paths.iter().any(|p| p == implied),
            "{implied}: every reader adds it itself, so listing it says nothing"
        );
    }
    assert!(workflow("next.yml").contains(
        r#"git --literal-pathspecs diff --name-only "$base" "$target" -- \
            .langspan/promotion.json ".github/workflows/$workflow" "${paths[@]}")"#
    ));
    for path in paths.iter().map(String::as_str) {
        assert!(
            !path.contains(['*', '?', '[']) && !path.ends_with('/'),
            "{path}: next.yml and promotion admission compare hosted paths with --literal-pathspecs, so name a file or directory, not a glob"
        );
        assert!(
            root().join(path).exists(),
            "{path} is hosted policy but missing, so every merge group and promotion would be refused"
        );
    }
}

fn workflow_write_scopes(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                return None;
            }
            let line = line.split_once(" #").map_or(line, |(code, _)| code);
            let (key, value) = line.trim_start_matches("- ").split_once(':')?;
            match (key.trim(), value.trim().trim_matches(['\'', '"'])) {
                ("uses", action) if action.starts_with("actions/create-github-app-token@") => {
                    Some("app-token".into())
                }
                ("permissions", "write-all") => Some("write-all".into()),
                (scope, "write") => Some(match scope.strip_prefix("permission-") {
                    Some(input) => format!("app-token {input}"),
                    None => scope.to_owned(),
                }),
                _ => None,
            }
        })
        .collect()
}

#[test]
fn every_workflow_holding_a_write_token_is_hosted_policy_or_a_named_exception() {
    const REPORT: &str = "Only the nightly or flake report job writes issues. It checks out nothing and runs no repository code.";
    const COMPILED: &str = "gh aw compile builds this workflow from the adjacent .md. The agent has read-only repository scopes and sends writes through gh-aw safe-output jobs.";
    const EXCEPTIONS: [(&str, &[&str], &str); 11] = [
        ("bench.yml", &["issues"], REPORT),
        ("coverage.yml", &["issues"], REPORT),
        ("dst-nightly.yml", &["issues"], REPORT),
        ("fuzz.yml", &["issues"], REPORT),
        ("load.yml", &["issues"], REPORT),
        (
            "codeql.yml",
            &["security-events"],
            "Only uploads code scanning results.",
        ),
        (
            "scorecard.yml",
            &["security-events", "id-token"],
            "The pinned Scorecard action publishes to the Scorecard API and produces SARIF for upload. Publishing requires a workflow free of other writes and publishes no project artifacts.",
        ),
        (
            "rerun-failed.yml",
            &["actions"],
            "Reruns failed jobs of a check.yml run. It checks out nothing and runs no repository code.",
        ),
        (
            "cla.yml",
            &["contents", "statuses"],
            "Writes only the cla-signatures branch and the CLA status. It runs gate-checks cla built from hosted policy tools/gate-checks on the base branch and never runs pull request code.",
        ),
        (
            "ci-doctor.lock.yml",
            &["copilot-requests", "issues", "pull-requests"],
            COMPILED,
        ),
        (
            "agentic-wiki-writer.lock.yml",
            &["contents", "copilot-requests", "issues", "pull-requests"],
            COMPILED,
        ),
    ];
    let policy: serde_json::Value =
        serde_json::from_str(&read(".langspan/promotion.json")).unwrap();
    let gate = policy
        .get("workflow")
        .and_then(|name| name.as_str())
        .expect("promotion.json names its workflow");
    let mut hosted = hosted_policy();
    hosted.push(format!(".github/workflows/{gate}"));
    let mut workflows = BTreeMap::new();
    for entry in fs::read_dir(root().join(".github/workflows")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if (name.ends_with(".yml") || name.ends_with(".yaml")) && entry.path().is_file() {
            let scopes = workflow_write_scopes(&workflow(&name));
            workflows.insert(name, scopes);
        }
    }

    let mut violations = Vec::new();
    for writer in ["next.yml", "ratchet-tighten.yml"] {
        if workflows.get(writer).is_none_or(BTreeSet::is_empty) {
            violations.push(format!(
                "The workflow scan must detect write scopes in {writer}"
            ));
        }
    }
    for (name, allowed, reason) in EXCEPTIONS {
        if hosted.contains(&format!(".github/workflows/{name}")) {
            violations.push(format!("{name} is hosted policy. Remove its exception."));
        }
        let Some(scopes) = workflows.remove(name) else {
            violations.push(format!("{name} is missing. Remove its exception."));
            continue;
        };
        if scopes.is_empty() {
            violations.push(format!(
                "{name} holds no write scope. Remove its exception."
            ));
        }
        let extra: Vec<_> = scopes
            .iter()
            .map(String::as_str)
            .filter(|scope| !allowed.contains(scope))
            .collect();
        if !extra.is_empty() {
            violations.push(format!("{name} exceeds its exception ({reason}) with {}. Make it hosted policy or justify the extra scopes.", extra.join(", ")));
        }
    }
    for (name, scopes) in workflows {
        let path = format!(".github/workflows/{name}");
        if !scopes.is_empty() && !hosted.contains(&path) {
            let scopes = scopes.into_iter().collect::<Vec<_>>().join(", ");
            violations.push(format!("{name} holds a write token ({scopes}) but is not hosted policy: add {path} to hosted_policy in .langspan/promotion.json and to HOSTED_WRITE_TOKEN (or the matching constant) in tests/ci_workflows.rs, or, if its writes cannot change code, releases or refs, name it with a reason in this test's exception table"));
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

fn assert_actions_pinned_by_commit_or_local(name: &str) {
    for line in workflow(name).lines() {
        let Some(action) = line.trim().trim_start_matches("- ").strip_prefix("uses: ") else {
            continue;
        };
        if action.starts_with("./.github/workflows/") {
            continue;
        }
        let revision = action
            .split_whitespace()
            .next()
            .and_then(|a| a.split_once('@'))
            .map(|(_, r)| r)
            .unwrap_or_else(|| panic!("{name}: {action} names no revision"));
        assert!(
            revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit()),
            "{name}: {action} is not pinned by commit"
        );
    }
}

#[test]
fn next_publishes_only_from_its_publish_job_which_no_newer_run_cancels() {
    let text = workflow("next.yml");
    assert_actions_pinned_by_commit_or_local("next.yml");
    assert_actions_pinned_by_commit_or_local("release-build.yml");
    assert!(
        text.contains("\npermissions: {}\n"),
        "no default token scope"
    );
    let evaluate = job(&text, "evaluate");
    assert!(evaluate.contains("group: next-evaluate\n      cancel-in-progress: true\n"));
    assert_eq!(text.matches("cancel-in-progress: true").count(), 1);
    for id in [
        "build",
        "pack",
        "smoke",
        "notes",
        "publish",
        "policy-notice",
    ] {
        let body = job(&text, id);
        assert!(
            body.contains("cancel-in-progress: false"),
            "{id} must never cancel a running job: {body}"
        );
    }
    for id in ["evaluate", "pack", "smoke", "notes"] {
        let body = job(&text, id);
        assert!(!body.contains(": write"), "{id} must only read: {body}");
    }
    assert!(evaluate.contains("name: nextcut_${{ steps.gates.outputs.target }}"));
    let pack = job(&text, "pack");
    assert!(pack.contains("pattern: \"*-*-*\""), "{pack}");
    let mark = evaluate
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("name: nextcut_"))
        .expect("the mark's name")
        .replace("${{ steps.gates.outputs.target }}", &"0".repeat(40));
    assert!(
        !mark.contains('-'),
        "pack's \"*-*-*\" would take the mark nextcut_{mark} into the release"
    );
    assert!(next_gates_script().contains("startswith(\"nextcut_\")"));
    assert!(
        !text.contains("\n  kick:\n") && !text.contains("gh workflow run next.yml"),
        "evaluate runs in place on main; nothing dispatches another run"
    );
    for gate in [
        "github.repository == 'Langspan/LangSpan.dev'",
        "github.event_name == 'workflow_dispatch'",
        "github.event_name == 'schedule'",
        "github.event.workflow_run.conclusion == 'success'",
        "contains(fromJSON('[\"push\", \"schedule\", \"workflow_dispatch\"]'), github.event.workflow_run.event)",
        "github.event.workflow_run.head_repository.full_name == github.repository",
    ] {
        assert!(evaluate.contains(gate), "evaluate lacks {gate}");
    }
    assert!(text.contains("\n    types: [completed]\n    branches: [main]\n"));
    assert!(evaluate.contains("          ref: main\n"));
    assert!(next_gates_script().contains("[ \"$REF\" != refs/heads/main ]"));
    assert!(next_gates_script().contains("green=$(bash scripts/green-sha.sh \"$candidate\")"));
    let build = job(&text, "build");
    assert!(
        build.contains("uses: ./.github/workflows/release-build.yml")
            && build.contains("stamp: true"),
        "@next builds with the release's own build: {build}"
    );
    let publish = job(&text, "publish");
    assert!(publish.contains("group: next-publish"), "{publish}");
    assert!(
        publish.contains("cancel-in-progress: false")
            && !publish.contains("cancel-in-progress: true"),
        "a publish in progress always finishes: {publish}"
    );
    let writes: Vec<&str> = publish
        .lines()
        .map(str::trim)
        .filter(|line| line.contains(": write"))
        .collect();
    assert_eq!(
        writes,
        [
            "id-token: write # npm trusted publishing and provenance",
            "permission-contents: write # the pre-release, its files and its tag"
        ]
    );
    assert!(
        publish.contains("!(github.event_name == 'workflow_dispatch' && inputs.dry_run)"),
        "a dry run never reaches publish: {publish}"
    );
    for gate in [
        "github.ref == 'refs/heads/main'",
        "needs.smoke.result == 'success'",
        "needs.evaluate.outputs.eligible == 'true'",
    ] {
        assert!(publish.contains(gate), "publish lacks {gate}");
    }
    assert!(
        publish.contains("--provenance --access public --tag next"),
        "{publish}"
    );
    assert!(publish.contains("--prerelease --latest=false"), "{publish}");
    assert!(
        !text.contains("--tag latest") && !text.contains("--latest ") && !text.contains("git push"),
        "@next never moves latest and never pushes to main"
    );
    let notice = job(&text, "policy-notice");
    assert!(notice.contains("issues: write") && !notice.contains("contents: write"));
    let dispatch = &text[text.find("  workflow_dispatch:").expect("a manual run")..];
    assert!(dispatch.contains("dry_run:\n") && dispatch.contains("default: true"));
    assert!(
        !publish.contains("actions/checkout"),
        "publish runs nothing from a checkout"
    );
}

#[test]
fn next_creates_the_pre_release_and_its_tag_as_the_release_app() {
    let text = workflow("next.yml");
    let publish = job(&text, "publish");
    assert!(
        publish.contains("\n    environment: next\n    permissions:\n      id-token: write # npm trusted publishing and provenance\n    concurrency:"),
        "the job's own token holds no repository permission: {publish}"
    );
    assert!(
        !publish.to_lowercase().contains("github.token")
            && !publish.contains("GITHUB_TOKEN")
            && !publish.contains("persist-credentials"),
        "publish never uses the workflow's token: {publish}"
    );
    let steps = steps(&publish);
    let mints: Vec<&String> = steps
        .iter()
        .filter(|step| step.contains("create-github-app-token"))
        .collect();
    let [mint] = mints.as_slice() else {
        panic!("publish mints exactly one app token: {publish}");
    };
    let with: Vec<&str> = mint
        .split_once("\n        with:\n")
        .expect("the token's inputs")
        .1
        .lines()
        .map(|line| line.split(" # ").next().expect("a line").trim())
        .collect();
    assert_eq!(
        with,
        [
            "app-id: ${{ secrets.RELEASE_APP_ID }}",
            "private-key: ${{ secrets.RELEASE_APP_PRIVATE_KEY }}",
            "owner: Langspan",
            "repositories: LangSpan.dev",
            "permission-contents: write",
        ],
        "a token for this repository's contents and nothing else"
    );
    assert!(
        mint.starts_with("- id: app-token\n")
            && mint.contains("\n        if: steps.current.outputs.publish == 'true'\n"),
        "{mint}"
    );
    let pin = |text: &str| -> Vec<String> {
        text.lines()
            .filter_map(|line| {
                line.trim()
                    .strip_prefix("uses: actions/create-github-app-token@")
            })
            .map(str::to_owned)
            .collect()
    };
    let release_pins = pin(&workflow("release.yml"));
    assert!(!release_pins.is_empty());
    for line in pin(&publish).iter().chain(&release_pins) {
        assert_eq!(line, &release_pins[0], "one pin of the app-token action");
    }
    assert_eq!(pin(&publish).len(), 1);

    let token = "GH_TOKEN: ${{ steps.app-token.outputs.token }}";
    let position = |needle: &str| {
        steps
            .iter()
            .position(|step| step.contains(needle))
            .unwrap_or_else(|| panic!("no step with {needle}"))
    };
    let (minted, released, published) = (
        position("create-github-app-token"),
        position("gh release create"),
        position("npm publish "),
    );
    assert!(
        position("id: current") < minted && minted < released && released < published,
        "the token is minted once the cut is known to be current, and the tag exists before npm names its version"
    );
    for (index, step) in steps.iter().enumerate() {
        assert_eq!(
            step.contains("steps.app-token.outputs"),
            index == released,
            "only the release step holds the app token: {step}"
        );
    }
    assert!(steps[released].contains(&format!("\n        env:\n          {token}\n")));
    for file in ["GITHUB_ENV", "GITHUB_OUTPUT", "GITHUB_STATE", "GITHUB_PATH"] {
        assert!(
            !steps[released].contains(file),
            "issue #1412: writing ${file} would hand the app token to every later step, npm publish among them: {}",
            steps[released]
        );
    }
    assert!(
        steps[released].contains("gh release create \"v$VERSION\" next/* --target \"$TARGET_SHA\" --prerelease --latest=false"),
        "{}",
        steps[released]
    );
    assert_eq!(
        text.matches("secrets.").count(),
        2,
        "no other job reads a secret"
    );
    assert_eq!(text.matches("create-github-app-token").count(), 1);

    let model = read("docs/security/threat-model.md");
    let setup = model[model
        .find("`.github/workflows/next.yml` publishes")
        .expect("the next.yml section")..]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for said in [
        "`RELEASE_APP_ID` and `RELEASE_APP_PRIVATE_KEY`",
        "secrets of the `next` environment",
        "`release tags` ruleset",
    ] {
        assert!(setup.contains(said), "the threat model lacks: {said}");
    }
}

fn npm_operands(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in text.lines().filter(|line| !line.trim().starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        for (at, pair) in words.windows(2).enumerate() {
            if pair[0] != "npm" || !["publish", "install", "i", "pack"].contains(&pair[1]) {
                continue;
            }
            if let Some(operand) = words[at + 2..]
                .iter()
                .map(|word| word.trim_matches(|c| c == '"' || c == '\''))
                .find(|word| !word.starts_with('-'))
            {
                found.push((operand.to_owned(), line.trim().to_owned()));
            }
        }
    }
    found
}

#[test]
fn npm_is_handed_local_tarballs_and_directories_by_unambiguous_paths() {
    let publish = steps(&job(&workflow("next.yml"), "publish"));
    let npm = publish
        .iter()
        .find(|step| step.contains("npm publish "))
        .expect("the npm publish step");
    assert_eq!(
        npm_operands(npm)
            .into_iter()
            .map(|(operand, _)| operand)
            .collect::<Vec<_>>(),
        ["./next/langspan-$VERSION.tgz"],
        "npm reads `next/langspan-….tgz` as the GitHub repository next/langspan-….tgz and runs git ls-remote, as run 48687021745 did: {npm}"
    );
    let mut checked = 0;
    for name in ["next.yml", "npm-publish.yml", "release.yml"] {
        for (operand, line) in npm_operands(&workflow(name)) {
            checked += 1;
            assert!(
                !operand.contains('/')
                    || operand.starts_with("./")
                    || operand.starts_with('/')
                    || operand.starts_with("$RUNNER_TEMP/"),
                "{name}: npm would read {operand} as GitHub shorthand: {line}"
            );
        }
    }
    assert!(checked >= 4, "the scan found the npm commands");
}

#[test]
fn release_and_next_share_one_uncached_build() {
    let release = workflow("release.yml");
    let build = job(&release, "build");
    assert!(
        build.contains("uses: ./.github/workflows/release-build.yml")
            && build.contains("stamp: ${{ needs.release-please.outputs.stamp == 'true' }}"),
        "{build}"
    );
    assert!(
        !release.contains("cargo build"),
        "release.yml builds only through release-build.yml"
    );
    let shared = workflow("release-build.yml");
    for cache in ["actions/cache", "rust-cache", "sccache"] {
        assert!(!shared.contains(cache), "release-build.yml uses {cache}");
    }
    assert!(shared.contains("cargo build --release --locked --target \"$TARGET\" --bin langspan"));
    assert!(shared.contains("[ \"$got\" = \"langspan ${TAG#v}\" ]"));
}

#[test]
fn release_smoke_is_linted_tested_and_audited() {
    let text = workflow("check.yml");
    let lint = job(&text, "linux-lint");
    for command in [
        "cargo fmt --manifest-path tools/release-smoke/Cargo.toml --all -- --check",
        "cargo clippy --manifest-path tools/release-smoke/Cargo.toml --all-targets --locked -- -D warnings",
        "cargo test --manifest-path tools/release-smoke/Cargo.toml --locked",
    ] {
        assert!(lint.contains(command), "linux-lint lacks {command}");
    }
    let e2e = job(&text, "release-smoke");
    assert!(e2e.contains("platform: [Linux, macOS]"), "{e2e}");
    assert!(e2e.contains("cargo build --release --locked --bin langspan"));
    assert!(e2e.contains("LANGSPAN_SMOKE_BINARY: ${{ github.workspace }}/target/release/langspan"));
    assert!(e2e.contains("--manifest-path tools/release-smoke/Cargo.toml -- --ignored"));
    assert!(
        read("scripts/check.sh").contains("--file tools/release-smoke/Cargo.lock"),
        "check.sh audits release-smoke's lockfile"
    );
}

fn next_gates_script() -> String {
    next_step_script("      - id: gates\n")
}

fn next_step_script(header: &str) -> String {
    step_script("next.yml", header)
}

fn step_script(name: &str, header: &str) -> String {
    let text = workflow(name);
    let step = &text[text
        .find(header)
        .unwrap_or_else(|| panic!("no step {header:?}"))..];
    let start = step.find("        run: |\n").expect("its run block") + "        run: |\n".len();
    step[start..]
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.get(10..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

struct NextRepo {
    repo: Repo,
    bin: PathBuf,
}

const NEXT_VERSION: &str = "0.56.1-next.20261201000000.abcdef0";

const FAKE_NPM: &str = r#"#!/bin/sh
case "$*" in
  *dist-tags.latest*)
    if [ -n "${STUB_LATEST_FAIL:-}" ]; then echo "npm error code E503" >&2; exit 1; fi
    printf '%s\n' "${STUB_LATEST-0.56.0}" ;;
  *) printf '%s\n' "$STUB_NEXT" ;;
esac
"#;

const FAKE_GH_APPLYING_THE_WORKFLOWS_JQ: &str = r##"#!/bin/sh
what=$1
path=$2
filter=.
while [ $# -gt 0 ]; do
  if [ "$1" = --jq ]; then filter=$2; fi
  shift
done
if [ -n "${STUB_FAIL:-}" ]; then
  case "$what $path" in *"$STUB_FAIL"*) echo "gh: HTTP 502 for $what $path" >&2; exit 1 ;; esac
fi
runs='{"workflow_runs":[]}'
marks='{"artifacts":[{"name":"nextcut_0123456789abcdef0123456789abcdef01234567"}]}'
macos='{"path":".github/workflows/macos-postmerge.yml","head_repository":{"full_name":"o/r"},"head_branch":"main","event":"schedule","status":"completed","conclusion":"success"}'
reviewers='{"protection_rules":[{"type":"required_reviewers"}]}'
branches='{"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}'
named='{"branch_policies":[{"name":"main","type":"branch"}]}'
case "$what $path" in
  "issue "*) json=${STUB_ISSUES:-[]} ;;
  *"/actions/workflows/next.yml/runs"*) json=${STUB_NEXT_RUNS:-$runs} ;;
  *"/actions/workflows/windows.yml/runs"*) json="{\"total_count\": ${STUB_WINDOWS:-1}}" ;;
  *"/actions/workflows/"*) json='{"total_count": 1}' ;;
  *"artifacts?name=macos-postmerge-"*) json='{"artifacts":[{"expired":false,"workflow_run":{"id":42}}]}' ;;
  *"/actions/runs/42") json=${STUB_MACOS_RUN:-$macos} ;;
  *"/actions/runs/77/artifacts"*) json=${STUB_RUN_MARKS:-$marks} ;;
  *"/environments/next-policy-review") json=${STUB_REVIEW_ENV:-$reviewers} ;;
  *"/environments/next/deployment-branch-policies"*) json=${STUB_NEXT_BRANCHES:-$named} ;;
  *"/environments/next") json=${STUB_NEXT_ENV:-$branches} ;;
  *) echo "unexpected gh $what $path" >&2; exit 1 ;;
esac
printf '%s\n' "$json" | jq -r "$filter"
"##;

impl NextRepo {
    fn new() -> NextRepo {
        NextRepo::with_next(NEXT_VERSION)
    }

    fn with_next(version: &str) -> NextRepo {
        let repo = Repo::new();
        let policy =
            r#"{"workflow":"check.yml","hosted_policy":["scripts/check.sh","tools/gate-checks"]}"#;
        for (path, text) in [
            (".langspan/promotion.json", policy),
            (
                "scripts/green-sha.sh",
                read("scripts/green-sha.sh").as_str(),
            ),
            (
                "Cargo.toml",
                "[workspace]\n\n[package]\nname = \"langspan\"\nversion = \"0.56.0\"\n",
            ),
        ] {
            let file = repo.0.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        support::git(&repo.0, &["add", "."]);
        support::git(
            &repo.0,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-qm",
                "base",
            ],
        );
        support::git(&repo.0, &["tag", &format!("v{version}")]);
        let bin = repo.0.with_extension("bin");
        fs::create_dir_all(&bin).unwrap();
        for (name, script) in [("npm", FAKE_NPM), ("gh", FAKE_GH_APPLYING_THE_WORKFLOWS_JQ)] {
            support::write_prewarmed_executable(bin.join(name), script);
        }
        NextRepo { repo, bin }
    }

    fn head(&self) -> String {
        support::git(&self.repo.0, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }

    fn gates(&self, env: &[(&str, &str)]) -> Vec<(String, String)> {
        let (out, values) = self.run_gates(env);
        assert!(out.status.success(), "the gates step failed: {out:?}");
        values
    }

    fn run_gates(&self, env: &[(&str, &str)]) -> (std::process::Output, Vec<(String, String)>) {
        let output = self.repo.0.with_extension("github-output");
        let summary = self.repo.0.with_extension("summary");
        let _ = fs::remove_file(&output);
        let _ = fs::remove_file(self.bin.join("nextcut"));
        let mut command = Command::new("bash");
        command
            .arg("-c")
            .arg(next_gates_script())
            .current_dir(&self.repo.0)
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()))
            .env("GITHUB_OUTPUT", &output)
            .env("GITHUB_STEP_SUMMARY", &summary)
            .env("GITHUB_RUN_ID", "1")
            .env("RUNNER_TEMP", &self.bin)
            .env("GH_REPO", "o/r")
            .env("STUB_NEXT", NEXT_VERSION)
            .env("DRY_RUN", "false")
            .env("DRY_RUN_PREVIOUS", "")
            .env("REVIEWED", "")
            .env("REF", "refs/heads/main")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        for (key, value) in env {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        let _ = fs::remove_file(&summary);
        let written = fs::read_to_string(&output).unwrap_or_default();
        let mut values: Vec<(String, String)> = Vec::new();
        let mut lines = written.lines();
        while let Some(line) = lines.next() {
            if let Some((key, delimiter)) = line.split_once("<<") {
                let body: Vec<&str> = lines.by_ref().take_while(|l| *l != delimiter).collect();
                values.push((key.to_owned(), body.join("\n")));
            } else if let Some((key, value)) = line.split_once('=') {
                values.push((key.to_owned(), value.to_owned()));
            }
        }
        (out, values)
    }
}

impl Drop for NextRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.bin);
    }
}

fn last<'a>(values: &'a [(String, String)], key: &str) -> &'a str {
    values
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map_or("", |(_, v)| v.as_str())
}

fn commit_as(main: &NextRepo, path: &str) -> String {
    let file = main.repo.0.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, format!("{path} changed")).unwrap();
    support::git(&main.repo.0, &["add", "."]);
    support::git(
        &main.repo.0,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            path,
        ],
    );
    main.head()
}

#[test]
fn next_cuts_a_green_main_commit_after_the_last_next_with_a_higher_version() {
    let main = NextRepo::new();
    let target = commit_as(&main, "src/lib.rs");
    let values = main.gates(&[]);
    assert_eq!(last(&values, "eligible"), "true", "{values:?}");
    assert_eq!(last(&values, "paused"), "false");
    assert_eq!(last(&values, "target"), target);
    let version = last(&values, "version");
    let short = &target[..7];
    let short = if short.bytes().all(|b| b.is_ascii_digit()) {
        format!("g{short}")
    } else {
        short.to_owned()
    };
    let (stamp, sha) = version
        .strip_prefix("0.56.1-next.")
        .and_then(|rest| rest.split_once('.'))
        .unwrap_or_else(|| panic!("{version}"));
    assert!(
        stamp.len() == 14 && stamp.bytes().all(|b| b.is_ascii_digit()) && stamp > "20261201000000"
    );
    assert_eq!(sha, short);
    let mark = fs::read_to_string(main.bin.join("nextcut")).expect("the cut is marked");
    assert_eq!(mark.trim(), target);
}

#[test]
fn next_refuses_a_macos_marker_from_a_branch_or_event_other_than_mains_schedule_or_dispatch() {
    let main = NextRepo::new();
    commit_as(&main, "src/lib.rs");
    let run = |branch: &str, event: &str| {
        format!(
            r#"{{"path":".github/workflows/macos-postmerge.yml","head_repository":{{"full_name":"o/r"}},"head_branch":"{branch}","event":"{event}","status":"completed","conclusion":"success"}}"#
        )
    };
    for (branch, event) in [
        ("feature/x", "workflow_dispatch"),
        ("main", "push"),
        ("main", "pull_request"),
        ("trunk", "workflow_dispatch"),
    ] {
        let values = main.gates(&[("STUB_MACOS_RUN", &run(branch, event))]);
        assert_eq!(last(&values, "eligible"), "false", "{branch} {event}");
        assert!(last(&values, "reason").contains("macOS"), "{values:?}");
    }
    for (branch, event) in [("main", "workflow_dispatch"), ("main", "schedule")] {
        let values = main.gates(&[("STUB_MACOS_RUN", &run(branch, event))]);
        assert_eq!(last(&values, "eligible"), "true", "{branch} {event}");
    }
}

#[test]
fn next_fails_closed_when_an_api_call_fails() {
    let main = NextRepo::new();
    commit_as(&main, "src/lib.rs");
    let evaluating = next_run(77, "in_progress", "o/r");
    let unmarked = r#"{"artifacts":[]}"#;
    let passing = main.gates(&[
        ("STUB_NEXT_RUNS", &evaluating),
        ("STUB_RUN_MARKS", unmarked),
    ]);
    assert_eq!(last(&passing, "eligible"), "true", "{passing:?}");
    for failing in [
        "issue list",
        "actions/workflows/next.yml/runs",
        "actions/runs/77/artifacts",
        "actions/workflows/check.yml",
        "actions/workflows/windows.yml",
        "artifacts?name=macos-postmerge-",
        "actions/runs/42",
        "environments/next",
        "environments/next/deployment-branch-policies",
    ] {
        let (out, values) = main.run_gates(&[
            ("STUB_FAIL", failing),
            ("STUB_NEXT_RUNS", &evaluating),
            ("STUB_RUN_MARKS", unmarked),
        ]);
        assert!(!out.status.success(), "{failing}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("HTTP 502"),
            "{failing}: {out:?}"
        );
        assert_ne!(last(&values, "eligible"), "true", "{failing}");
        assert!(!main.bin.join("nextcut").exists(), "{failing}");
    }
}

fn next_run(id: u32, status: &str, repository: &str) -> String {
    next_run_on(id, status, repository, "main")
}

fn next_run_on(id: u32, status: &str, repository: &str, branch: &str) -> String {
    format!(
        r#"{{"workflow_runs":[{{"id":{id},"status":"{status}","path":".github/workflows/next.yml","head_branch":"{branch}","head_repository":{{"full_name":"{repository}"}}}}]}}"#
    )
}

#[test]
fn next_publishes_only_from_a_run_of_main() {
    let main = NextRepo::new();
    commit_as(&main, "src/lib.rs");
    for other in [
        "refs/heads/trunk",
        "refs/heads/feature/x",
        "refs/tags/v0.56.0",
    ] {
        let (out, values) = main.run_gates(&[("REF", other)]);
        assert!(!out.status.success(), "{other}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("only a run of main's next.yml publishes"),
            "{other}: {out:?}"
        );
        assert_ne!(last(&values, "eligible"), "true");
        let values = main.gates(&[("REF", other), ("DRY_RUN", "true")]);
        assert_eq!(
            last(&values, "eligible"),
            "true",
            "a dry run on {other}: {values:?}"
        );
    }
}

#[test]
fn next_pack_attaches_exactly_the_four_archives() {
    let script = next_step_script("      - name: Check the downloaded files\n");
    let dir = support::scratch_dir("ls-next-pack");
    let next = dir.join("next");
    fs::create_dir_all(&next).unwrap();
    let version = "0.56.1-next.20261210120000.abcdef0";
    for target in [
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "aarch64-unknown-linux-gnu",
        "x86_64-unknown-linux-gnu",
    ] {
        fs::write(
            next.join(format!("langspan-v{version}-{target}.tar.gz")),
            target,
        )
        .unwrap();
    }
    let check = || {
        Command::new("bash")
            .arg("-c")
            .arg(&script)
            .current_dir(&dir)
            .env("VERSION", version)
            .output()
            .unwrap()
    };
    let out = check();
    assert!(out.status.success(), "{out:?}");
    fs::write(next.join("nextcut"), "a mark").unwrap();
    let out = check();
    assert!(
        !out.status.success(),
        "a stray file would be released: {out:?}"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("nextcut"));
    fs::remove_file(next.join("nextcut")).unwrap();
    fs::remove_file(next.join(format!("langspan-v{version}-x86_64-apple-darwin.tar.gz"))).unwrap();
    let out = check();
    assert!(!out.status.success(), "a missing archive: {out:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn next_refuses_a_version_not_above_the_last_next() {
    let main = NextRepo::with_next("0.56.1-next.29991231235959.abcdef0");
    commit_as(&main, "src/lib.rs");
    let (out, values) = main.run_gates(&[("STUB_NEXT", "0.56.1-next.29991231235959.abcdef0")]);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("would not be above the last @next"),
        "{out:?}"
    );
    assert_ne!(last(&values, "eligible"), "true");
    let main = NextRepo::with_next("0.57.0-next.20261201000000.abcdef0");
    commit_as(&main, "src/lib.rs");
    let (out, _) = main.run_gates(&[("STUB_NEXT", "0.57.0-next.20261201000000.abcdef0")]);
    assert!(
        !out.status.success(),
        "a lower X.Y.Z is refused too: {out:?}"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("would not be above the last @next"),
        "{out:?}"
    );
}

#[test]
fn next_cuts_one_target_at_a_time() {
    let main = NextRepo::new();
    commit_as(&main, "src/lib.rs");
    let cutting = next_run(77, "in_progress", "o/r");
    let values = main.gates(&[("STUB_NEXT_RUNS", &cutting)]);
    assert_eq!(
        last(&values, "eligible"),
        "false",
        "a mark on any target holds this run"
    );
    assert!(
        last(&values, "reason").contains("run 77 is cutting"),
        "{values:?}"
    );
    for (runs, marks) in [
        (next_run(77, "in_progress", "o/r"), r#"{"artifacts":[]}"#),
        (
            next_run(77, "in_progress", "o/r"),
            r#"{"artifacts":[{"name":"next-smoke-linux"}]}"#,
        ),
        (
            next_run(77, "completed", "o/r"),
            r#"{"artifacts":[{"name":"nextcut_x"}]}"#,
        ),
        (
            next_run(77, "in_progress", "fork/r"),
            r#"{"artifacts":[{"name":"nextcut_x"}]}"#,
        ),
        (
            next_run_on(77, "in_progress", "o/r", "feature/x"),
            r#"{"artifacts":[{"name":"nextcut_x"}]}"#,
        ),
        (
            next_run_on(77, "in_progress", "o/r", "trunk"),
            r#"{"artifacts":[{"name":"nextcut_x"}]}"#,
        ),
        (
            next_run(1, "in_progress", "o/r"),
            r#"{"artifacts":[{"name":"nextcut_x"}]}"#,
        ),
        (
            next_run(77, "in_progress", "o/r").replace("next.yml", "other.yml"),
            r#"{"artifacts":[{"name":"nextcut_x"}]}"#,
        ),
    ] {
        let values = main.gates(&[("STUB_NEXT_RUNS", &runs), ("STUB_RUN_MARKS", marks)]);
        assert_eq!(
            last(&values, "eligible"),
            "true",
            "{runs} {marks}: {values:?}"
        );
    }
}

#[test]
fn next_refuses_approvals_whose_environments_do_not_protect() {
    let main = NextRepo::new();
    commit_as(&main, "tools/gate-checks/src/main.rs");
    let reviewed = main.head();
    let (out, _) = main.run_gates(&[
        ("REVIEWED", &reviewed),
        ("STUB_REVIEW_ENV", r#"{"protection_rules":[]}"#),
    ]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("required reviewers"));
    let (out, _) = main.run_gates(&[
        ("REVIEWED", &reviewed),
        ("STUB_FAIL", "environments/next-policy-review"),
    ]);
    assert!(!out.status.success(), "a missing environment: {out:?}");
    let unprotected = r#"{"deployment_branch_policy":null}"#;
    let (out, _) = main.run_gates(&[("REVIEWED", &reviewed), ("STUB_NEXT_ENV", unprotected)]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("deployment branch policy"));
    let values = main.gates(&[
        ("REVIEWED", &reviewed),
        ("STUB_NEXT_ENV", unprotected),
        ("DRY_RUN", "true"),
    ]);
    assert_eq!(last(&values, "eligible"), "true", "{values:?}");
    for (wide, said) in [
        (
            r#"{"branch_policies":[{"name":"*","type":"branch"}]}"#,
            "branch *",
        ),
        (
            r#"{"branch_policies":[{"name":"main","type":"branch"},{"name":"trunk","type":"branch"}]}"#,
            "branch main, branch trunk",
        ),
        (
            r#"{"branch_policies":[{"name":"trunk","type":"branch"}]}"#,
            "branch trunk",
        ),
        (
            r#"{"branch_policies":[{"name":"main","type":"tag"}]}"#,
            "tag main",
        ),
        (r#"{"branch_policies":[]}"#, "empty"),
    ] {
        let (out, _) = main.run_gates(&[("REVIEWED", &reviewed), ("STUB_NEXT_BRANCHES", wide)]);
        assert!(!out.status.success(), "{wide}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains(&format!("the branch main alone (it is: {said})")),
            "{wide}: {out:?}"
        );
    }
    let protected = r#"{"deployment_branch_policy":{"protected_branches":true,"custom_branch_policies":false}}"#;
    let (out, _) = main.run_gates(&[("REVIEWED", &reviewed), ("STUB_NEXT_ENV", protected)]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("(it is: protected branches)"),
        "protected branches would let main publish too: {out:?}"
    );
}

#[test]
fn npm_publish_deploys_only_through_its_environment() {
    let publish = job(&workflow("npm-publish.yml"), "publish");
    assert!(
        publish.contains("\n    environment: npm-release\n"),
        "{publish}"
    );
    assert!(publish.contains("id-token: write"), "{publish}");
}

#[test]
fn npm_publish_skips_the_release_event_of_a_pre_release() {
    let publish = job(&workflow("npm-publish.yml"), "publish");
    assert!(
        publish.contains("\n    if: github.repository == 'Langspan/LangSpan.dev' && !(github.event_name == 'release' && github.event.release.prerelease)\n"),
        "every @next pre-release would start a publish the npm-release environment refuses: {publish}"
    );
}

#[test]
fn release_publishes_latest_only_when_the_release_parent_is_green_on_every_platform() {
    let text = workflow("release.yml");
    let publish = job(&text, "publish");
    assert!(
        publish.contains(
            "\n    needs: [release-please, platforms-green, build, sbom, sbom-attestation]\n"
        ),
        "{publish}"
    );
    let green = job(&text, "platforms-green");
    for part in [
        "needs.release-please.outputs.release_created == 'true'",
        "fetch-depth: 2",
        "PROVED: ${{ needs.release-please.outputs.proved }}",
        "parent=${PROVED:-$(git rev-parse --verify HEAD^1)}",
        "green=$(bash scripts/green-sha.sh \"$parent\")",
        "gh workflow run macos-postmerge.yml --ref main -f sha=\"$parent\"",
        "[ \"$green\" = true ] ||",
    ] {
        assert!(
            green.contains(part),
            "platforms-green lacks {part}: {green}"
        );
    }
    let poll = green
        .split_once("\n          for poll in $(seq 0 60); do\n")
        .and_then(|(_, rest)| rest.split_once("\n          done\n"))
        .map(|(body, _)| body)
        .unwrap_or_else(|| panic!("platforms-green has no poll loop: {green}"));
    for part in [
        "green=$(bash scripts/green-sha.sh \"$parent\")",
        "for workflow in check.yml windows.yml; do",
        "runs?event=push&branch=main&head_sha=$parent&per_page=1",
        "select(.status == \"completed\" and .conclusion == \"cancelled\")",
        "gh run rerun \"$cancelled\"",
        "actions/artifacts?name=macos-postmerge-$parent",
        "select(.display_title == \\\"macOS post-merge $parent\\\" and .conclusion != \\\"cancelled\\\")",
        "if [ \"$tested\" -eq 0 ] && [ \"$live\" -eq 0 ]; then",
        "gh workflow run macos-postmerge.yml --ref main -f sha=\"$parent\"",
    ] {
        assert!(
            poll.contains(part),
            "each poll of platforms-green must re-dispatch macOS and rerun a cancelled push run; it lacks {part}: {poll}"
        );
    }
    assert!(
        workflow("macos-postmerge.yml").contains(
            "\nrun-name: macOS post-merge${{ inputs.sha && format(' {0}', inputs.sha) || '' }}\n"
        ),
        "platforms-green finds the parent's macOS run by its title"
    );
    let writes: Vec<&str> = green
        .lines()
        .map(str::trim)
        .filter(|line| line.contains(": write"))
        .collect();
    assert_eq!(
        writes,
        [
            "actions: write # read the check runs, rerun a cancelled one and dispatch macos-postmerge.yml"
        ]
    );
}

fn next_with_versions(
    cargo: &str,
    env: &[(&str, &str)],
) -> (std::process::Output, Vec<(String, String)>) {
    let main = NextRepo::new();
    fs::write(
        main.repo.0.join("Cargo.toml"),
        format!("[workspace]\n\n[package]\nname = \"langspan\"\nversion = \"{cargo}\"\n"),
    )
    .unwrap();
    commit_as(&main, "src/lib.rs");
    let found = main.run_gates(env);
    assert!(
        !main.bin.join("nextcut").exists() || last(&found.1, "eligible") == "true",
        "only an eligible run marks a cut"
    );
    found
}

#[test]
fn next_takes_the_patch_after_the_higher_of_npm_latest_and_cargo_toml() {
    for (cargo, latest, core) in [
        ("0.57.2", "0.57.2", "0.57.3"),
        ("0.57.1", "0.57.2", "0.57.3"),
        ("0.58.0", "0.57.2", "0.58.1"),
    ] {
        let (out, values) = next_with_versions(cargo, &[("STUB_LATEST", latest)]);
        assert!(out.status.success(), "{cargo} {latest}: {out:?}");
        assert_eq!(last(&values, "eligible"), "true", "{values:?}");
        let version = last(&values, "version");
        assert!(
            version.starts_with(&format!("{core}-next.")),
            "Cargo.toml {cargo} and npm latest {latest} give {version}, not {core}"
        );
    }
}

#[test]
fn next_refuses_when_npm_latest_is_unreadable_or_not_a_release() {
    for env in [
        vec![("STUB_LATEST", "")],
        vec![("STUB_LATEST", "0.57.2-rc.1")],
        vec![("STUB_LATEST", "v0.57.2")],
        vec![("STUB_LATEST", "0.57.2"), ("STUB_LATEST_FAIL", "1")],
    ] {
        let (out, values) = next_with_versions("0.57.2", &env);
        assert!(!out.status.success(), "{env:?}: {out:?}");
        assert_ne!(last(&values, "eligible"), "true", "{env:?}");
        assert_eq!(last(&values, "version"), "", "{env:?}");
    }
    let (out, _) = next_with_versions("0.57.2", &[("STUB_LATEST", "0.57.2-rc.1")]);
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("npm's latest tag must name an X.Y.Z release"),
        "{out:?}"
    );
}

#[test]
fn next_pauses_when_a_hosted_policy_path_changed_since_the_last_next() {
    let main = NextRepo::new();
    let before = main.head();
    commit_as(&main, "tools/gate-checks/src/main.rs");
    let reviewed = main.head();
    let target = commit_as(&main, "src/lib.rs");
    let values = main.gates(&[]);
    assert_eq!(last(&values, "eligible"), "false", "{values:?}");
    assert_eq!(last(&values, "paused"), "true");
    assert_eq!(last(&values, "changed"), "tools/gate-checks/src/main.rs");
    assert_eq!(last(&values, "policy_base"), before);
    assert_eq!(
        last(&values, "version"),
        "",
        "a paused run picks no version"
    );
    for path in [".langspan/promotion.json", ".github/workflows/check.yml"] {
        let other = NextRepo::new();
        commit_as(&other, path);
        let values = other.gates(&[]);
        assert_eq!(last(&values, "changed"), path, "{values:?}");
    }
    let values = main.gates(&[("REVIEWED", &reviewed)]);
    assert_eq!(last(&values, "eligible"), "true", "{values:?}");
    assert_eq!(last(&values, "reviewed"), reviewed);
    assert_eq!(last(&values, "target"), target);
}

#[test]
fn next_waits_for_every_platform_a_clear_main_and_a_first_review() {
    let main = NextRepo::new();
    commit_as(&main, "src/lib.rs");
    let values = main.gates(&[("STUB_WINDOWS", "0")]);
    assert_eq!(last(&values, "eligible"), "false");
    assert!(last(&values, "reason").contains("Windows"), "{values:?}");
    let values = main.gates(&[(
        "STUB_ISSUES",
        r#"[{"url":"https://example.invalid/issues/1"}]"#,
    )]);
    assert_eq!(last(&values, "eligible"), "false");
    assert!(last(&values, "reason").contains("main-red"), "{values:?}");
    let base = main.head();
    let values = main.gates(&[("DRY_RUN", "true"), ("DRY_RUN_PREVIOUS", &base)]);
    assert!(
        last(&values, "reason").contains("no commit after the last @next"),
        "{values:?}"
    );
    let values = main.gates(&[("STUB_NEXT", "")]);
    assert_eq!(
        last(&values, "eligible"),
        "false",
        "with no @next yet, nothing bounds the policy diff until the owner reviews"
    );
    assert_eq!(last(&values, "paused"), "true", "{values:?}");
}

#[test]
fn content_refuses_one_way_paths_on_land_pushes() {
    let text = workflow("content.yml");
    assert!(text.contains("push:\n    branches: [main, \"land/**\"]"));
    let steps = steps(&job(&text, "content"));
    let header = "- name: Refuse ONE-WAY paths on land pushes";
    assert!(steps[0].contains("actions/checkout@") && steps[0].contains("fetch-depth: 0"));
    assert!(steps[1].starts_with(header), "missing guard after checkout");
    assert!(steps[1].contains(
        "if: github.event_name == 'push' && startsWith(github.ref, 'refs/heads/land/')\n"
    ));
    let script = step_script("content.yml", header);
    assert!(script.contains("origin/main...HEAD"));
    let hosted = script
        .split_once("hosted_policy=(\n")
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0
        .split_whitespace()
        .collect::<BTreeSet<_>>();
    assert_eq!(hosted, hosted_policy().iter().map(String::as_str).collect());

    let repo = Repo::new();
    let run = || {
        Command::new("bash")
            .args(["-c", &script])
            .current_dir(&repo.0)
            .output()
            .unwrap()
    };
    let base = repo.commit("tools/gate-checks/original");
    assert_eq!(run().status.code(), Some(1), "missing origin/main");
    git_ok(&repo.0, &["update-ref", "refs/remotes/origin/main", &base]);
    repo.commit("tools/gate-checks-extra/ordinary");
    assert!(run().status.success());
    git_ok(&repo.0, &["mv", "tools/gate-checks/original", "moved"]);
    for path in [
        ".github/new",
        ".langspan/promotion.json",
        ".claude/settings.json",
        "crates/langspan-core/src/authority.rs",
        "scripts/check.sh",
    ] {
        repo.commit(path);
    }
    repo.commit("ordinary");
    let out = run();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            ".claude/settings.json",
            ".github/new",
            ".langspan/promotion.json",
            "crates/langspan-core/src/authority.rs",
            "scripts/check.sh",
            "tools/gate-checks/original",
        ]
    );
}

#[test]
fn the_content_check_holds_each_pull_request_to_one_conventional_squash_commit() {
    let text = workflow("content.yml");
    let step = steps(&job(&text, "content"))
        .into_iter()
        .find(|step| {
            step.contains("- name: Check the pull request title is a Conventional Commit\n")
        })
        .expect("Content checks the pull request title");
    for line in [
        "if: github.event_name == 'pull_request' || github.event_name == 'merge_group'\n",
        "PR_TITLE: ${{ github.event.pull_request.title }}\n",
        "BASE_SHA: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha }}\n",
        "HEAD_SHA: ${{ github.event.merge_group.head_sha }}\n",
        "bash scripts/gate-checks.sh pr-title --queue --base \"$BASE_SHA\" --head \"$HEAD_SHA\"\n",
        "bash scripts/gate-checks.sh pr-title --title-env PR_TITLE --base \"$BASE_SHA\"\n",
    ] {
        assert!(step.contains(line), "the title step lacks {line}:\n{step}");
    }
    let run = step.split("run: |").nth(1).unwrap();
    assert!(
        !run.contains("${{"),
        "the title reaches the shell only through the environment: {run}"
    );
    let on = text.split("\non:\n").nth(1).unwrap();
    assert!(
        on.contains("types: [opened, edited, reopened, synchronize]"),
        "a retitled pull request must re-run Content"
    );
    let config = read("release-please-config.json");
    let types = read("tools/gate-checks/src/cmd/pr_title.rs");
    for section in ["\"feat\"", "\"fix\"", "\"perf\"", "\"revert\"", "\"build\""] {
        let kind = section.trim_matches('"');
        assert!(
            config.contains(&format!("\"type\": {section}")),
            "{section}"
        );
        assert!(types.contains(kind), "pr-title does not accept {kind}");
    }
}

#[test]
fn required_check_workflows_run_on_merge_queue_commits() {
    for name in ["check.yml", "content.yml", "test-integrity.yml"] {
        let text = workflow(name);
        let on = text
            .split("\non:\n")
            .nth(1)
            .and_then(|rest| rest.split("\npermissions:").next())
            .unwrap_or_else(|| panic!("{name} has no top-level `on:` block"));
        assert!(
            on.lines().any(|line| line.trim_end() == "  merge_group:"),
            "{name} does not run on merge_group, so a merge queue would wait for its checks"
        );
    }
}

#[test]
fn no_workflow_or_github_setting_names_the_trunk_hold_or_runs_for_trunk() {
    let mut files = vec![
        root().join(".github/desired-settings.json"),
        root().join(".github/main-merge-queue.proposed.json"),
    ];
    for entry in fs::read_dir(root().join(".github/workflows")).unwrap() {
        files.push(entry.unwrap().path());
    }
    assert!(!root().join("scripts/trunk-hold.py").exists());
    for path in files {
        let text = fs::read_to_string(&path).unwrap();
        let name = path.display();
        for retired in ["Trunk hold", "trunk-hold", "wip-limit"] {
            assert!(!text.contains(retired), "{name} names {retired}");
        }
        assert!(!text.contains("refs/heads/trunk"), "{name} runs for trunk");
        assert!(
            !text
                .lines()
                .any(|line| line.trim_start().starts_with("branches:") && line.contains("trunk")),
            "{name} triggers on trunk"
        );
    }
}

#[test]
fn no_source_or_landing_fixture_requires_the_trunk_hold() {
    let mut dirs = vec![
        root().join("src"),
        root().join("tests/fixtures"),
        root().join("tests/land_gate"),
    ];
    let mut read_files = 0;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if let Ok(text) = fs::read_to_string(&path) {
                read_files += 1;
                assert!(
                    !text.contains("Trunk hold"),
                    "{} names Trunk hold",
                    path.display()
                );
            }
        }
    }
    assert!(read_files > 100, "{read_files}");
}

/// Windows and the TypeScript client are signal only: they must not join the
/// merge queue or the main ruleset, so a release pull request never waits on them.
#[test]
fn windows_and_typescript_never_gate_merge_or_promote() {
    for name in ["windows.yml", "typescript-client.yml"] {
        let text = workflow(name);
        let on = text
            .split("\non:\n")
            .nth(1)
            .and_then(|rest| rest.split("\npermissions:").next())
            .unwrap_or_else(|| panic!("{name} has no top-level `on:` block"));
        assert!(
            !on.contains("merge_group"),
            "{name} must not run on merge_group"
        );
    }
    let desired = read(".github/desired-settings.json");
    for context in [
        "Windows",
        "langspan-windows on Windows",
        "TypeScript client",
        "TypeScript client tests",
    ] {
        assert!(
            !desired.contains(&format!("\"context\": \"{context}\"")),
            "desired-settings.json must not require {context}"
        );
    }
}

/// The TypeScript client builds its coordinator beside npm, and never waits
/// on check.yml's Rust jobs.
#[test]
fn typescript_client_overlaps_cargo_with_npm_and_stays_off_check_yml() {
    let text = workflow("typescript-client.yml");
    assert!(!text.contains("needs:"), "{text}");
    assert!(
        text.contains("cargo build --locked --bin langspan &"),
        "cargo must run in the background beside npm"
    );
    assert!(
        text.contains("npm ci --ignore-scripts --no-audit --no-fund"),
        "npm ci must still run"
    );
    assert!(
        text.contains("npx --no-install tsc -p ."),
        "tsc must still run"
    );
    assert!(
        !text.contains("\n      - name: Build the coordinator\n"),
        "the old serial cargo-only step must be gone"
    );
}

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(self.0.with_extension("github-output"));
    }
}

impl Repo {
    fn new() -> Repo {
        let dir = support::scratch_dir("ls-ci-workflows");
        fs::create_dir_all(&dir).unwrap();
        let repo = Repo(dir);
        support::git(&repo.0, &["init", "-q"]);
        repo
    }

    /// Commits `path` and returns the new commit.
    fn commit(&self, path: &str) -> String {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, path).unwrap();
        support::git(&self.0, &["add", "."]);
        support::git(&self.0, &["commit", "-qm", path]);
        support::git(&self.0, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }

    /// Runs scripts/ci-changes.sh for `event` and returns (code, dry_runs).
    fn decide(&self, event: &str, base: &str, head: &str) -> (String, String) {
        let output = self.0.with_extension("github-output");
        let _ = fs::remove_file(&output);
        support::gate_checks();
        let out = Command::new("bash")
            .arg(root().join("scripts/ci-changes.sh"))
            .current_dir(&self.0)
            .env("LANGSPAN_GATE_CHECKS_CACHE", support::gate_checks_cache())
            .env("EVENT", event)
            .env("BEFORE", base)
            .env("BASE_SHA", base)
            .env("HEAD_SHA", head)
            .env("GITHUB_OUTPUT", &output)
            .env("GITHUB_STEP_SUMMARY", self.0.join(".git/summary"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "the step failed: {out:?}");
        let written = fs::read_to_string(&output).unwrap();
        let value = |key: &str| {
            written
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{key}=")))
                .unwrap_or_else(|| panic!("no {key} in {written:?}"))
                .to_owned()
        };
        (value("code"), value("dry_runs"))
    }
}

fn decided(code: &str, dry_runs: &str) -> (String, String) {
    (code.to_owned(), dry_runs.to_owned())
}

fn changes_value(written: &str, key: &str) -> String {
    written
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
        .unwrap_or_else(|| panic!("no {key} in {written:?}"))
        .to_owned()
}

fn pull_request_output(repo: &Repo) -> String {
    let _ = repo.decide("pull_request", "", "");
    fs::read_to_string(repo.0.with_extension("github-output")).unwrap()
}

fn assert_pr_lane(repo: &Repo, branch: &str, one_way: bool, fast: bool) {
    let output = repo.0.with_extension("github-output");
    fs::write(&output, "").unwrap();
    let result = Command::new("bash")
        .arg(root().join("scripts/ci-changes.sh"))
        .arg("--lane-only")
        .current_dir(&repo.0)
        .env("EVENT", "pull_request")
        .env("REVERT_BRANCH", branch)
        .env("GITHUB_OUTPUT", &output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let written = fs::read_to_string(output).unwrap();
    assert_eq!(changes_value(&written, "one_way"), one_way.to_string());
    assert_eq!(changes_value(&written, "fast"), fast.to_string());
    let workflow = workflow("check.yml");
    assert!(job(&workflow, "lane").contains("bash scripts/ci-changes.sh --lane-only"));
    assert!(job(&workflow, "linux").contains("FAST_LANE: ${{ needs.lane.outputs.fast }}"));
}

fn lane_repo(policy: &str) -> Repo {
    let repo = Repo::new();
    fs::create_dir(repo.0.join(".langspan")).unwrap();
    fs::write(repo.0.join(".langspan/promotion.json"), policy).unwrap();
    repo
}

#[test]
fn pr_lane_workflows_and_hosted_policy_get_the_full_suite() {
    for path in [".github/workflows/x.yml", "tools/gate-checks/new.md"] {
        let repo = lane_repo(r#"{"hosted_policy":["tools/gate-checks"]}"#);
        repo.commit("README.md");
        repo.commit(path);
        assert_pr_lane(&repo, "feature", true, false);
    }
}

#[test]
fn pr_lane_covers_every_static_one_way_path_in_content() {
    let guard = step_script("content.yml", "- name: Refuse ONE-WAY paths on land pushes");
    let (_, paths) = guard.split_once("one_way=(\n").unwrap();
    let (paths, _) = paths
        .trim_start()
        .strip_prefix("\"${hosted_policy[@]}\"")
        .unwrap()
        .split_once(')')
        .unwrap();
    let repo = lane_repo(r#"{"hosted_policy":[]}"#);
    repo.commit("README.md");
    for path in paths.split_whitespace() {
        let changed = if root().join(path).is_dir() {
            format!("{path}/probe.md")
        } else {
            path.to_owned()
        };
        repo.commit(&changed);
        assert_pr_lane(&repo, "feature", true, false);
    }
}

#[test]
fn pr_lane_uses_base_policy_even_when_the_pr_removes_a_path() {
    for commit_policy_change in [true, false] {
        let repo = lane_repo(r#"{"hosted_policy":["release.sh"]}"#);
        let policy = repo.0.join(".langspan/promotion.json");
        fs::write(repo.0.join("release.sh"), "original").unwrap();
        repo.commit("README.md");
        let shrunk = r#"{"hosted_policy":[]}"#;
        if commit_policy_change {
            fs::write(&policy, shrunk).unwrap();
        }
        repo.commit("release.sh");
        // A changed promotion.json itself forces the full lane. Also isolate
        // the protected path in the diff with the shrunk policy on disk.
        fs::write(&policy, shrunk).unwrap();
        assert_pr_lane(&repo, "feature", true, false);
    }
}

#[test]
fn pr_lane_missing_or_invalid_base_policy_gets_the_full_suite() {
    for repo in [Repo::new(), lane_repo("{"), lane_repo("{}")] {
        repo.commit("README.md");
        repo.commit("docs/change.md");
        assert_pr_lane(&repo, "feature", true, false);
    }
}

#[test]
fn pr_lane_docs_only_stays_fast() {
    let repo = lane_repo(r#"{"hosted_policy":[]}"#);
    repo.commit("README.md");
    repo.commit("docs/change.md");
    assert_pr_lane(&repo, "feature", false, true);
}

#[test]
fn docs_only_pr_still_selects_the_critical_flows() {
    let repo = lane_repo(r#"{"hosted_policy":[]}"#);
    let base = repo.commit("README.md");
    let head = repo.commit("docs/change.md");
    assert_eq!(repo.decide("pull_request", &base, &head).0, "false");
    let output = fs::read_to_string(repo.0.with_extension("github-output")).unwrap();
    assert_eq!(
        changes_value(&output, "critical_flows"),
        "tests/critical_flows/run.sh"
    );
}

#[test]
fn land_push_cannot_change_the_critical_flows() {
    let repo = Repo::new();
    let base = repo.commit("README.md");
    git_ok(&repo.0, &["update-ref", "refs/remotes/origin/main", &base]);
    repo.commit("tests/critical_flows/session.rs");
    let guard = step_script("content.yml", "- name: Refuse ONE-WAY paths on land pushes");
    let output = Command::new("bash")
        .args(["-c", &guard])
        .current_dir(&repo.0)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "tests/critical_flows/session.rs"
    );
}

#[test]
fn pr_lane_exact_revert_stays_fast() {
    let repo = lane_repo(r#"{"hosted_policy":["scripts/check.sh"]}"#);
    repo.commit("README.md");
    let target = repo.commit("scripts/check.sh");
    let base = repo.commit("later.md");
    let branch = format!("land/revert-{}", &target[..8]);
    support::git(&repo.0, &["checkout", "-qb", &branch]);
    support::git(&repo.0, &["revert", "--no-edit", &target]);
    support::git(&repo.0, &["checkout", "--detach", &base]);
    support::git(&repo.0, &["merge", "--no-ff", "--no-edit", &branch]);
    assert_pr_lane(&repo, &branch, true, true);
    support::git(&repo.0, &["tag", "1786-replay", &target]);
    assert_pr_lane(&repo, "revert/1786-replay", true, false);
    assert_pr_lane(&repo, &format!("revert/{}", &target[..7]), true, false);
    assert_pr_lane(&repo, &format!("revert/{}", &target[..9]), true, false);
    assert_pr_lane(&repo, &format!("revert/{}", &target[..8]), true, true);
    assert_pr_lane(&repo, &format!("revert/{}-r2", &target[..8]), true, true);
    support::git(&repo.0, &["checkout", &branch]);
    repo.commit("extra.md");
    support::git(&repo.0, &["checkout", "--detach", &base]);
    support::git(&repo.0, &["merge", "--no-ff", "--no-edit", &branch]);
    assert_pr_lane(&repo, &branch, true, false);
}

#[test]
fn pr_lane_fake_revert_gets_the_full_suite() {
    // A land/revert-<sha8> branch name alone must never buy the fast lane:
    // the PR head must be one commit whose tree is exactly `git revert`.
    let cases: [(&str, bool); 4] = [
        // No revert at all, just a ONE-WAY change under the recovery name.
        (".github/workflows/x.yml", false),
        // The revert, plus a workflow change folded into the same commit.
        (".github/workflows/x.yml", true),
        // The revert, but scripts/check.sh comes back with other contents.
        ("scripts/check.sh", true),
        // The revert, plus a harmless docs change: still not the exact revert.
        ("docs/extra.md", true),
    ];
    for (extra, revert) in cases {
        let repo = lane_repo(r#"{"hosted_policy":["scripts/check.sh"]}"#);
        repo.commit("README.md");
        let target = repo.commit("scripts/check.sh");
        let base = repo.commit("later.md");
        let branch = format!("land/revert-{}", &target[..8]);
        support::git(&repo.0, &["checkout", "-qb", &branch]);
        if revert {
            support::git(&repo.0, &["revert", "--no-edit", &target]);
        } else {
            repo.commit(extra);
        }
        let file = repo.0.join(extra);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "not the exact revert").unwrap();
        support::git(&repo.0, &["add", "."]);
        support::git(&repo.0, &["commit", "-q", "--amend", "--no-edit"]);
        let commits = support::git(&repo.0, &["rev-list", "--count", &format!("{base}..HEAD")]);
        assert_eq!(commits.trim(), "1", "{extra}: the PR head is one commit");
        support::git(&repo.0, &["checkout", "--detach", &base]);
        support::git(&repo.0, &["merge", "--no-ff", "--no-edit", &branch]);
        assert_pr_lane(&repo, &branch, true, false);
        assert_pr_lane(&repo, &format!("revert/{}", &target[..8]), true, false);
    }
}

#[test]
fn land_selection_covers_the_candidate_since_main_on_every_push() {
    let repo = Repo::new();
    let main = repo.commit("README.md");
    support::git(&repo.0, &["update-ref", "refs/remotes/origin/main", &main]);
    let before = repo.commit("src/cli/task_skills.rs");
    let head = repo.commit("docs/notes.md");
    for previous in ["0000000000000000000000000000000000000000", &before] {
        assert_eq!(repo.decide("land", previous, &head).0, "true");
        let output = fs::read_to_string(repo.0.with_extension("github-output")).unwrap();
        assert_eq!(changes_value(&output, "select_mode"), "selected");
        assert!(changes_value(&output, "select_filter").contains("binary_id(langspan::setup)"));
    }
}

#[test]
fn a_merge_group_decides_from_its_base_not_only_head_parent() {
    let repo = Repo::new();
    let base = repo.commit("src/lib.rs");
    repo.commit("benchmarks/coordination/driver.py");
    let head = repo.commit("docs/notes.md");
    assert_eq!(
        repo.decide("merge_group", &base, &head),
        decided("true", "run")
    );
}

#[test]
fn even_a_markdown_only_merge_group_runs_the_full_suite() {
    let repo = Repo::new();
    let base = repo.commit("src/lib.rs");
    repo.commit("docs/a.md");
    let head = repo.commit("README.md");
    assert_eq!(
        repo.decide("merge_group", &base, &head),
        decided("true", "skip")
    );
    let head = repo.commit("src/cli.rs");
    assert_eq!(
        repo.decide("merge_group", &base, &head),
        decided("true", "skip")
    );
}

/// The agent instructions, the engineering knowledge and the skills are
/// Markdown that tests read (tests/engineering_knowledge.rs,
/// tests/readme_and_agent_docs.rs), so a change to them alone still checks.
#[test]
fn a_change_to_agent_instructions_or_skills_still_checks() {
    for path in [
        "AGENTS.md",
        "CLAUDE.md",
        "docs/engineering.md",
        "docs/engineering-standard.md",
        "docs/engineering/catalog.md",
        ".agents/skills/test-integrity/SKILL.md",
    ] {
        let repo = Repo::new();
        let base = repo.commit("src/lib.rs");
        let head = repo.commit(path);
        assert_eq!(
            repo.decide("merge_group", &base, &head),
            decided("true", "skip"),
            "{path}"
        );
    }
}

#[test]
fn a_merge_group_without_a_base_runs_everything() {
    let repo = Repo::new();
    repo.commit("src/lib.rs");
    let head = repo.commit("docs/a.md");
    assert_eq!(
        repo.decide("merge_group", "", &head),
        decided("true", "run")
    );
}

#[test]
fn a_pull_request_still_decides_from_head_parent() {
    let repo = Repo::new();
    repo.commit("benchmarks/coordination/driver.py");
    let head = repo.commit("src/cli.rs");
    assert_eq!(
        repo.decide("pull_request", "", &head),
        decided("true", "skip")
    );
    let head = repo.commit("docs/a.md");
    assert_eq!(
        repo.decide("pull_request", "", &head),
        decided("false", "skip")
    );
}

#[test]
fn a_diff_touching_task_skills_selects_the_setup_binary() {
    for path in [
        "src/cli/task_skills.rs",
        "src/cli/task_skills/wcp.md",
        "src/skill.md",
        "src/cli/skill.rs",
        "src/cli/setup/plan.rs",
    ] {
        let repo = Repo::new();
        repo.commit("README.md");
        repo.commit(path);
        let written = pull_request_output(&repo);
        let filter = changes_value(&written, "select_filter");
        let targets = changes_value(&written, "select_targets");
        assert_eq!(changes_value(&written, "code"), "true", "{path}: {written}");
        assert_eq!(
            changes_value(&written, "select_mode"),
            "selected",
            "{path}: {written}"
        );
        assert!(
            filter.contains("binary_id(langspan::setup)"),
            "{path}: {filter}"
        );
        assert!(filter.contains("kind(lib)"), "{path}: {filter}");
        assert!(filter.contains("slow_"), "{path}: {filter}");
        assert!(targets.contains("--test setup"), "{path}: {targets}");
    }
    let repo = Repo::new();
    repo.commit("README.md");
    fs::create_dir_all(repo.0.join("src")).unwrap();
    fs::write(repo.0.join("src/mcp.rs"), "fn mcp() {}\n").unwrap();
    repo.commit("src/cli/task_skills.rs");
    let written = pull_request_output(&repo);
    let filter = changes_value(&written, "select_filter");
    assert_eq!(
        changes_value(&written, "select_mode"),
        "selected",
        "{written}"
    );
    assert!(filter.contains("binary_id(langspan::setup)"), "{filter}");
    assert!(filter.contains("kind(lib)"), "{filter}");
    let repo = Repo::new();
    repo.commit("README.md");
    repo.commit("src/mcp.rs");
    let written = pull_request_output(&repo);
    assert_eq!(changes_value(&written, "select_mode"), "full", "{written}");
    assert!(
        !changes_value(&written, "select_filter").contains("langspan::setup"),
        "{written}"
    );
}

fn ci_fast_default_filter() -> String {
    let fast = profile(&read(".config/nextest.toml"), "ci-fast");
    let marker = "default-filter = \"\"\"\n";
    let start = fast
        .find(marker)
        .expect("ci-fast profile lacks multiline default-filter")
        + marker.len();
    let end = fast[start..]
        .find("\n\"\"\"")
        .expect("ci-fast default-filter lacks closing quotes")
        + start;
    fast[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn check_sh_fast_args(name: &str, env: &[(&str, &str)]) -> Vec<String> {
    let (out, args) = run_fast_check(name, env);
    assert!(out.status.success(), "check.sh fast lane failed: {out:?}");
    args
}

fn run_fast_check(name: &str, env: &[(&str, &str)]) -> (std::process::Output, Vec<String>) {
    let dir = temp_dir(name);
    let policy = dir.join("policy");
    let policy_scripts = policy.join("scripts");
    fs::create_dir_all(&policy_scripts).unwrap();
    let log = dir.join("args.log");
    support::write_executable(
        policy_scripts.join("test-foreign-home.sh"),
        format!(
            r#"#!/bin/sh
printf 'NEXTEST_PROFILE=%s\n' "${{NEXTEST_PROFILE:-}}" > '{}'
for arg in "$@"; do printf '%s\n' "$arg" >> '{}'; done
report="$CARGO_TARGET_DIR/nextest/$NEXTEST_PROFILE"
mkdir -p "$report"
cat > "$report/junit.xml" <<XML
<testsuites>
  <testsuite name="langspan::live_terminal"><testcase name="navigation">${{TERMINAL_SKIP:-}}</testcase></testsuite>
  <testsuite name="langspan-core::report"><testcase name="reports"/></testsuite>
  <testsuite name="langspan::ignored"><testcase name="ignored"><skipped/></testcase></testsuite>
</testsuites>
XML
"#,
            log.display(),
            log.display(),
        ),
    );
    support::write_executable(
        policy_scripts.join("ci-fast-targets.sh"),
        format!(
            "#!/bin/sh\nexec sh '{}'\n",
            root().join("scripts/ci-fast-targets.sh").display(),
        ),
    );
    support::write_executable(
        dir.join("cargo"),
        r#"#!/bin/sh
set -eu
[ "$1 $2" = "nextest list" ]
[ "$NEXTEST_PROFILE" = ci-fast ]
case " $* " in
  *' -E binary_id(=langspan::claude_wake) '*) ;;
  *) [ "$LANGSPAN_CHANGED_BINARIES" != langspan::claude_wake ] ;;
esac
status=mismatch
case " $* " in
  *' --run-ignored only '*)
    status=matches
    result=${IGNORED_LIST_EXIT:-0}
    ;;
esac
echo '{"rust-suites":{
  "langspan::claude_wake":{"testcases":{"wake":{"filter-match":{"status":"'$status'"}}}},
  "langspan::live_terminal":{"testcases":{"navigation":{"filter-match":{"status":"mismatch"}}}},
  "langspan::mixed":{"testcases":{"selected":{"filter-match":{"status":"matches"}}}},
  "langspan::slow_only":{"testcases":{"lane::slow_run":{"ignored":false,"filter-match":{"status":"mismatch"}}}},
  "langspan::empty":{"testcases":{}}
}}'
exit "${result:-0}"
"#,
    );
    let out = Command::new("sh")
        .arg(root().join("scripts/check.sh"))
        .current_dir(root())
        .env(
            "PATH",
            format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
        )
        .env("CARGO_TARGET_DIR", dir.join("no-target"))
        .env("LANGSPAN_GATE_POLICY", &policy)
        .env("LANGSPAN_CHECK_LANE", "fast")
        .env("LANGSPAN_CHECK_PORTABLE", "false")
        .env("LANGSPAN_CHECK_LINT", "false")
        .env_remove("GITHUB_EVENT_NAME")
        .env_remove("EVENT")
        .env_remove("NEXTEST_PROFILE")
        .env_remove("LANGSPAN_SELECT_MODE")
        .env_remove("LANGSPAN_SELECT_TARGETS")
        .env_remove("LANGSPAN_SELECT_FILTER")
        .env_remove("LANGSPAN_CHANGED_BINARIES")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let recorded = fs::read_to_string(&log).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    (out, recorded.lines().map(str::to_owned).collect())
}

#[test]
fn changed_binary_without_an_executed_test_fails_the_fast_lane() {
    for id in ["other::live_terminal", "langspan::ignored"] {
        let ids = format!("langspan::live_terminal {id}");
        let (out, _) = run_fast_check("empty-changed", &[("LANGSPAN_CHANGED_BINARIES", &ids)]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let message = format!("changed test binary {id} selected but 0 tests run");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&message),
            "{out:?}"
        );
    }
}

#[test]
fn changed_owner_run_test_is_reported_as_all_ignored() {
    let repo = Repo::new();
    fs::copy(root().join("Cargo.toml"), repo.0.join("Cargo.toml")).unwrap();
    let path = "tests/live/claude_wake.rs";
    repo.commit(path);
    fs::copy(root().join(path), repo.0.join(path)).unwrap();
    support::git(&repo.0, &["commit", "-qam", "edit live test"]);
    let output = pull_request_output(&repo);
    let value = |key| changes_value(&output, key);
    assert_eq!(value("changed_binaries"), "langspan::claude_wake");
    let summary = repo.0.join("check-summary");
    let (out, _) = run_fast_check(
        "changed-owner-run",
        &[
            ("LANGSPAN_CHANGED_BINARIES", &value("changed_binaries")),
            ("LANGSPAN_SELECT_MODE", &value("select_mode")),
            ("LANGSPAN_SELECT_TARGETS", &value("select_targets")),
            ("LANGSPAN_SELECT_FILTER", &value("select_filter")),
            ("GITHUB_STEP_SUMMARY", summary.to_str().unwrap()),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let message = "selected, all tests ignored: langspan::claude_wake";
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line == message)
    );
    assert_eq!(fs::read_to_string(summary).unwrap().trim(), message);
}

#[test]
fn changed_binary_with_only_slow_tests_is_reported_as_all_slow() {
    let dir = temp_dir("all-slow-summary");
    let summary = dir.join("check-summary");
    let (out, _) = run_fast_check(
        "changed-all-slow",
        &[
            (
                "LANGSPAN_CHANGED_BINARIES",
                "langspan::live_terminal langspan::slow_only",
            ),
            ("GITHUB_STEP_SUMMARY", summary.to_str().unwrap()),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let message = "selected, all tests slow: langspan::slow_only";
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line == message),
        "{out:?}"
    );
    assert_eq!(fs::read_to_string(&summary).unwrap().trim(), message);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn filtered_empty_and_failed_ignored_listings_fail_the_fast_lane() {
    for (id, list_exit) in [
        ("langspan::live_terminal", "0"),
        ("langspan::empty", "0"),
        ("langspan::mixed", "0"),
        ("langspan::claude_wake", "1"),
    ] {
        let (out, _) = run_fast_check(
            "missing-changed",
            &[
                ("LANGSPAN_CHANGED_BINARIES", id),
                ("TERMINAL_SKIP", "<skipped/>"),
                ("IGNORED_LIST_EXIT", list_exit),
            ],
        );
        assert!(!out.status.success(), "{id}: {out:?}");
    }
}

#[test]
fn unmapped_changed_test_file_appears_in_the_selection_summary() {
    let repo = Repo::new();
    repo.commit("Cargo.toml");
    let path = "tests/live/unmapped.rs";
    repo.commit(path);
    let output = pull_request_output(&repo);
    assert_eq!(changes_value(&output, "changed_binaries"), "");
    let summary = fs::read_to_string(repo.0.join(".git/summary")).unwrap();
    assert!(
        summary.contains(&format!("Unmapped changed test file: `{path}`")),
        "{summary}"
    );
}

#[test]
fn changed_live_terminal_runs_even_outside_the_fast_profile() {
    let repo = Repo::new();
    repo.commit("tests/live_terminal.rs");
    fs::write(
        repo.0.join("tests/live_terminal.rs"),
        "#[test] fn added_on_this_branch() {}\n",
    )
    .unwrap();
    support::git(&repo.0, &["commit", "-qam", "add a terminal test"]);
    assert!(!ci_fast_default_filter().contains("live_terminal"));
    let output = pull_request_output(&repo);
    let value = |key| changes_value(&output, key);
    let args = check_sh_fast_args(
        "check-fast-changed-test",
        &[
            ("LANGSPAN_SELECT_MODE", &value("select_mode")),
            ("LANGSPAN_SELECT_TARGETS", &value("select_targets")),
            ("LANGSPAN_SELECT_FILTER", &value("select_filter")),
            ("LANGSPAN_CHANGED_BINARIES", &value("changed_binaries")),
        ],
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--test", "live_terminal"])
    );
    assert!(args.iter().any(|arg| arg == "--ignore-default-filter"));
    let filters: Vec<_> = args
        .windows(2)
        .filter(|p| p[0] == "-E")
        .map(|p| p[1].as_str())
        .collect();
    assert!(
        filters
            .iter()
            .any(|f| f.contains("default()") && f.contains("ratchets"))
    );
    assert!(filters.contains(&"binary_id(=langspan::live_terminal) - test(/(^|::)slow_/)"));
    assert!(
        workflow("check.yml")
            .contains("LANGSPAN_CHANGED_BINARIES: ${{ steps.changes.outputs.changed_binaries }}")
    );
}

#[test]
fn land_keeps_changed_test_owners_when_a_mixed_diff_uses_the_fast_defaults() {
    let repo = Repo::new();
    let base = repo.commit("tests/live_terminal.rs");
    support::git(&repo.0, &["update-ref", "refs/remotes/origin/main", &base]);
    repo.commit("tests/live_terminal/keys.rs");
    repo.commit("crates/langspan-core/tests/report.rs");
    let head = repo.commit("src/lib.rs");
    repo.decide("land", &base, &head);
    let output = fs::read_to_string(repo.0.with_extension("github-output")).unwrap();
    assert_eq!(changes_value(&output, "select_mode"), "full");
    let ids = changes_value(&output, "changed_binaries");
    assert_eq!(ids, "langspan-core::report langspan::live_terminal");
    let args = check_sh_fast_args("check-fast-mixed", &[("LANGSPAN_CHANGED_BINARIES", &ids)]);
    for expected in [
        ["--ignore-default-filter", "-E"],
        ["-E", "default()"],
        ["--test", "report"],
        [
            "-E",
            "binary_id(=langspan-core::report) - test(/(^|::)slow_/)",
        ],
        ["--test", "live_terminal"],
        [
            "-E",
            "binary_id(=langspan::live_terminal) - test(/(^|::)slow_/)",
        ],
    ] {
        assert!(args.windows(2).any(|p| p == expected), "{expected:?}");
    }
}

#[test]
fn changed_binary_filter_keeps_slow_tests_for_the_full_lane() {
    let slow = "- test(/(^|::)slow_/)";
    assert!(ci_fast_default_filter().ends_with(slow));
    let ids = "langspan-core::report langspan::live_terminal";
    let args = check_sh_fast_args("check-fast-slow", &[("LANGSPAN_CHANGED_BINARIES", ids)]);
    for id in ids.split(' ') {
        let expected = format!("binary_id(={id}) {slow}");
        assert!(
            args.windows(2).any(|p| p[0] == "-E" && p[1] == expected),
            "{expected} not in {args:?}"
        );
    }
}

#[test]
fn a_task_skills_diff_runs_check_sh_with_widened_ci_fast_filter_and_setup() {
    let default_filter = ci_fast_default_filter();
    assert!(
        !default_filter.contains("binary_id(langspan::setup)"),
        "{default_filter}"
    );
    assert!(
        read("tests/setup.rs").contains("fn setup_verbose_shows_each_file_once_in_full("),
        "tests/setup.rs no longer defines setup_verbose_shows_each_file_once_in_full"
    );

    let repo = Repo::new();
    repo.commit("README.md");
    repo.commit("src/cli/task_skills.rs");
    let pull_request = [("GITHUB_EVENT_NAME", "pull_request")];
    let fast_targets = fast_targets_for(&pull_request, &repo);
    assert!(!fast_targets.iter().any(|arg| arg == "setup"));
    let written = pull_request_output(&repo);
    let mode = changes_value(&written, "select_mode");
    let targets = changes_value(&written, "select_targets");
    let filter = changes_value(&written, "select_filter");
    assert_eq!(mode, "selected", "{written}");

    let expected_targets: Vec<String> = fast_targets
        .iter()
        .cloned()
        .chain(["--test".to_owned(), "setup".to_owned()])
        .collect();
    let actual_targets: Vec<String> = targets.split_whitespace().map(str::to_owned).collect();
    assert_eq!(actual_targets, expected_targets);

    let expected_filter =
        default_filter.replacen(") - test(", " | binary_id(langspan::setup)) - test(", 1);
    let normalized_filter = filter.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(normalized_filter, expected_filter);
    assert!(normalized_filter.contains("- test(/(^|::)slow_/)"));

    let widened = check_sh_fast_args(
        "check-fast-setup",
        &[
            ("LANGSPAN_SELECT_MODE", &mode),
            ("LANGSPAN_SELECT_TARGETS", &targets),
            ("LANGSPAN_SELECT_FILTER", &filter),
        ],
    );
    let mut expected_widened = vec!["NEXTEST_PROFILE=ci-fast".to_owned()];
    expected_widened.extend(expected_targets);
    expected_widened.extend([
        "--ignore-default-filter".to_owned(),
        "-E".to_owned(),
        filter.clone(),
    ]);
    assert_eq!(widened, expected_widened);

    let narrow = check_sh_fast_args(
        "check-fast-narrow",
        &[
            ("LANGSPAN_SELECT_MODE", "selected"),
            ("LANGSPAN_SELECT_TARGETS", "--test claims"),
            ("LANGSPAN_SELECT_FILTER", "binary_id(langspan::claims)"),
        ],
    );
    assert_eq!(
        narrow,
        vec![
            "NEXTEST_PROFILE=ci-fast",
            "--test",
            "claims",
            "-E",
            "binary_id(langspan::claims)",
        ]
    );

    let tui = tui_pr_repo();
    let git_dir = tui.0.join(".git");
    let full = check_sh_fast_args(
        "check-fast-full",
        &[
            ("LANGSPAN_SELECT_MODE", "full"),
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("EVENT", ""),
            ("GIT_DIR", git_dir.to_str().unwrap()),
        ],
    );
    let mut expected_full = vec!["NEXTEST_PROFILE=ci-fast".to_owned()];
    expected_full.extend(fast_targets_for(&pull_request, &tui));
    assert_eq!(full, expected_full);
}

fn tui_pr_repo() -> Repo {
    let repo = Repo::new();
    repo.commit("README.md");
    repo.commit("src/tui/x.rs");
    repo
}

fn fast_targets_for(env: &[(&str, &str)], repo: &Repo) -> Vec<String> {
    let out = Command::new("sh")
        .arg("scripts/ci-fast-targets.sh")
        .current_dir(root())
        .env("GIT_DIR", repo.0.join(".git"))
        .env_remove("GITHUB_EVENT_NAME")
        .env_remove("EVENT")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_tui_pull_request_widens_the_fast_lane_to_the_live_tui_tests_and_a_docs_one_does_not() {
    let names = ["daemon", "live_terminal", "swarm_launch", "tui_matrix"];
    let default_filter = ci_fast_default_filter();
    let docs = Repo::new();
    docs.commit("README.md");
    docs.commit("docs/only.md");
    let pull_request = [("GITHUB_EVENT_NAME", "pull_request")];
    let plain = fast_targets_for(&pull_request, &docs);
    for name in names {
        assert!(!plain.iter().any(|arg| arg == name), "{name}: {plain:?}");
        assert!(!default_filter.contains(&format!("langspan::{name})")));
    }
    assert!(!plain.iter().any(|arg| arg == "-E"), "{plain:?}");

    let fragment = "binary_id(langspan::daemon)&test(/semantic::live::/)|binary_id(langspan::live_terminal)|binary_id(langspan::swarm_launch)&test(/(^|::)menu::/)|binary_id(langspan::tui_matrix)";
    let widened_filter =
        default_filter
            .replace(' ', "")
            .replacen(")-test(", &format!("|{fragment})-test("), 1);
    assert!(widened_filter.contains(fragment), "{widened_filter}");
    let mut widened = plain.clone();
    widened.extend(
        [
            "--test",
            "daemon",
            "--test",
            "live_terminal",
            "--test",
            "swarm_launch",
            "--test",
            "tui_matrix",
            "--ignore-default-filter",
            "-E",
        ]
        .map(str::to_owned),
    );
    widened.push(widened_filter);

    for path in [
        "src/tui/x.rs",
        "src/tui.rs",
        "src/dashboard.rs",
        "src/person/watch.rs",
    ] {
        let repo = Repo::new();
        repo.commit("README.md");
        repo.commit(path);
        assert_eq!(fast_targets_for(&pull_request, &repo), widened, "{path}");
        assert_eq!(fast_targets_for(&[], &repo), plain, "{path}, local run");
        assert_eq!(
            fast_targets_for(&[("GITHUB_EVENT_NAME", "merge_group")], &repo),
            plain,
            "{path}, merge group"
        );
        assert_eq!(
            fast_targets_for(
                &[
                    ("GITHUB_EVENT_NAME", "pull_request"),
                    ("EVENT", "pull_request")
                ],
                &repo
            ),
            plain,
            "{path}, under ci-changes.sh's setup lane"
        );
    }
    let other = Repo::new();
    other.commit("README.md");
    other.commit("src/mcp.rs");
    assert_eq!(fast_targets_for(&pull_request, &other), plain);

    let tui = Repo::new();
    tui.commit("README.md");
    tui.commit("src/tui/x.rs");
    let git_dir = tui.0.join(".git");
    let through_check = check_sh_fast_args(
        "check-fast-tui",
        &[
            ("LANGSPAN_SELECT_MODE", "full"),
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("EVENT", ""),
            ("GIT_DIR", git_dir.to_str().unwrap()),
        ],
    );
    let mut expected = vec!["NEXTEST_PROFILE=ci-fast".to_owned()];
    expected.extend(widened);
    assert_eq!(through_check, expected);
}

#[test]
fn a_launch_path_pull_request_selects_the_setup_and_tui_matrix_binaries() {
    let pull_request = [("GITHUB_EVENT_NAME", "pull_request")];
    for path in ["src/tui/launch.rs", "src/cli/setup/front.rs"] {
        let repo = Repo::new();
        repo.commit("README.md");
        repo.commit(path);
        let args = fast_targets_for(&pull_request, &repo);
        for name in ["setup", "tui_matrix"] {
            let tests = args
                .windows(2)
                .filter(|pair| pair[0] == "--test" && pair[1] == name)
                .count();
            assert_eq!(tests, 1, "{path} must build {name} once: {args:?}");
        }
        let filter = args
            .iter()
            .position(|arg| arg == "-E")
            .and_then(|at| args.get(at + 1))
            .unwrap_or_else(|| panic!("{path}: no -E filter in {args:?}"));
        for id in [
            "binary_id(langspan::setup)",
            "binary_id(langspan::tui_matrix)",
        ] {
            assert!(filter.contains(id), "{path}: {id} missing from {filter}");
        }
        assert!(filter.contains(")-test(/(^|::)slow_/)"), "{path}: {filter}");
        assert!(
            !fast_targets_for(&[], &repo)
                .iter()
                .any(|arg| arg == "setup"),
            "{path}, local run"
        );
    }
}

#[test]
fn docs_only_pushes_and_promotion_snapshots_run_the_full_suite() {
    let repo = Repo::new();
    let base = repo.commit("src/lib.rs");
    let head = repo.commit("docs/a.md");
    for event in ["push", "promotion"] {
        assert_eq!(repo.decide(event, &base, &head).0, "true");
    }
    let ci = workflow("check.yml");
    for id in ["linux", "linux-lint", "macos"] {
        let event = if id == "linux" {
            "EVENT: &check-event ${{ (github.event_name == 'push' && env.FAST_LANE == 'true') && 'land' || (github.event_name == 'pull_request' && env.FAST_LANE != 'true') && 'promotion' || github.event_name }}"
        } else {
            "EVENT: *check-event"
        };
        assert!(job(&ci, id).contains(event));
    }
}

#[test]
fn code_split_into_new_core_daemon_or_hook_modules_runs_the_dry_runs() {
    for path in [
        "crates/langspan-core/src/new_module.rs",
        "crates/langspan-core/src/briefing/mod.rs",
        "src/daemon.rs",
        "src/daemon/serve.rs",
        "src/hook.rs",
        "src/hook/redact.rs",
        "src/text.rs",
        "src/text/redact.rs",
        "src/briefing.rs",
        "src/briefing/render.rs",
        ".github/workflows/bench.yml",
    ] {
        let repo = Repo::new();
        repo.commit("README.md");
        let head = repo.commit(path);
        assert_eq!(
            repo.decide("pull_request", "", &head),
            decided("true", "run"),
            "{path}"
        );
    }
    for path in [
        "src/daemonize.rs",
        "src/hooks.rs",
        "src/texts.rs",
        "src/briefings.rs",
        "crates/langspan-graph/src/lib.rs",
    ] {
        let repo = Repo::new();
        repo.commit("README.md");
        let head = repo.commit(path);
        assert_eq!(
            repo.decide("pull_request", "", &head),
            decided("true", "skip"),
            "{path}"
        );
    }
}

#[test]
fn linux_and_macos_start_together() {
    let text = workflow("check.yml");
    assert!(!job(&text, "lane").contains("\n    needs:"));
    for id in ["linux", "linux-lint", "macos"] {
        assert_eq!(
            job(&text, id).lines().find(|l| l.starts_with("    needs:")),
            Some("    needs: lane"),
            "{id} must start alongside the other builds once the lane is known"
        );
    }
}

#[test]
fn the_full_lane_builds_once_per_platform_and_tests_the_archive_in_every_shard() {
    let text = workflow("check.yml");
    for (build, tests, runner, platform) in [
        (
            "linux",
            "linux-tests",
            "vars.LINUX_RUNNER || 'ubuntu-24.04'",
            "linux",
        ),
        (
            "macos",
            "macos-tests",
            "vars.MACOS_RUNNER || 'macos-26'",
            "macos",
        ),
    ] {
        let built = job(&text, build);
        let shards = job(&text, tests);
        assert!(
            built.contains(&format!(
                "          name: tests-{platform}\n          path: |\n            ${{{{ runner.temp }}}}/tests.tar.zst\n            ${{{{ runner.temp }}}}/cargo-nextest\n          if-no-files-found: error\n"
            )),
            "{build} keeps no test archive"
        );
        assert!(built.contains("LANGSPAN_TEST_ARCHIVE: ${{ runner.temp }}/tests.tar.zst\n"));
        assert!(built.contains("      code: ${{ steps.changes.outputs.code }}\n"));
        for line in [
            format!("\n    needs: [{build}]\n"),
            format!(
                "\n    if: needs.{build}.outputs.code == 'true' && needs.{build}.outputs.fast != 'true'\n"
            ),
            format!("\n    runs-on: ${{{{ {runner} }}}}\n"),
            "\n      fail-fast: false\n".into(),
            format!("          name: tests-{platform}\n"),
            "          LANGSPAN_CHECK_LANE: shard\n".into(),
            "          LANGSPAN_TEST_ARCHIVE: ${{ runner.temp }}/tests.tar.zst\n".into(),
            "          LANGSPAN_TEST_PARTITION: time:${{ matrix.shard }}/${{ strategy.job-total }}\n"
                .into(),
            "          LANGSPAN_BENCH_DRY_RUNS: skip\n".into(),
            format!("          name: junit-{platform}-${{{{ matrix.shard }}}}\n"),
        ] {
            assert!(shards.contains(&line), "{tests} lacks {line}");
        }
        let matrix = shards
            .split("\n        shard: [")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .unwrap_or_else(|| panic!("{tests} has no shard matrix"));
        let numbers: Vec<usize> = matrix.split(", ").map(|n| n.parse().unwrap()).collect();
        assert_eq!(numbers, (1..=numbers.len()).collect::<Vec<_>>(), "{matrix}");
        assert_eq!(
            numbers.len(),
            6,
            "{tests} should use six time shards, got {matrix}"
        );
        assert!(
            !shards.contains("actions/cache/save"),
            "{tests} saves a cache"
        );
        for restore in shards.split("uses: actions/cache").skip(1) {
            assert!(
                restore.starts_with("/restore@") && restore.contains(GATE_CHECKS_CACHE_KEY),
                "{tests} uses the build cache: {restore}"
            );
        }
    }
}

/// The benchmark dry runs take 92 to 132 s each, so the required checks
/// never run them: every job of check.yml skips them, and bench.yml runs
/// them instead.
#[test]
fn check_yml_never_runs_the_benchmark_dry_runs() {
    let text = workflow("check.yml");
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("LANGSPAN_BENCH_DRY_RUNS:"))
        .collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    for line in lines {
        assert_eq!(line.trim(), "LANGSPAN_BENCH_DRY_RUNS: skip");
    }
    assert!(
        !text.contains("outputs.dry_runs"),
        "check.yml reads dry_runs"
    );
}

/// bench.yml runs the dry runs for a pull request or push to main that
/// touches what they drive (scripts/ci-changes.sh decides), every night and
/// on demand, on Linux and macOS, and never in the merge queue.
#[test]
fn bench_yml_runs_the_dry_runs_off_the_merge_queue() {
    let text = workflow("bench.yml");
    let on = text
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\npermissions:").next())
        .expect("bench.yml has a top-level `on:` block");
    for event in [
        "  pull_request:",
        "  push:",
        "  schedule:",
        "  workflow_dispatch:",
    ] {
        assert!(on.lines().any(|l| l == event), "bench.yml lacks {event}");
    }
    assert!(on.contains("    branches: [main]\n"), "{on}");
    assert!(!on.contains("merge_group"), "the merge queue waits on it");
    assert!(text.contains("\npermissions: {}\n"));
    let runs = job(&text, "dry-runs");
    for line in [
        "        run: bash scripts/ci-changes.sh\n",
        "      contents: read\n",
        "        platform: [linux, macos]\n",
        "github.event_name == 'schedule' || github.event_name == 'workflow_dispatch' || steps.changes.outputs.dry_runs == 'run'",
        "cargo nextest run --locked --profile ci --test benchmark_harness -E 'test(/^dry_run_/)'",
    ] {
        assert!(runs.contains(line), "dry-runs lacks {line}");
    }
    assert!(!runs.contains("LANGSPAN_BENCH_DRY_RUNS"), "{runs}");
    assert!(
        !runs.contains("actions/cache/save"),
        "only main's check.yml saves"
    );
    let report = job(&text, "nightly-report");
    assert!(report.contains("\n    needs: [dry-runs]\n"), "{report}");
    assert!(report.contains("github.event_name == 'schedule' && failure()"));
    assert!(report.contains("      issues: write\n"));
    assert!(
        !report.contains("actions/checkout"),
        "the issue writer runs repository code"
    );
}

#[test]
fn the_required_checks_wait_for_the_build_and_every_shard_whatever_they_ended_with() {
    let text = workflow("check.yml");
    for (id, name, build, lint, tests) in [
        (
            "linux-result",
            "Linux",
            "linux",
            Some("linux-lint"),
            "linux-tests",
        ),
        ("macos-result", "macOS", "macos", None, "macos-tests"),
    ] {
        let result = job(&text, id);
        let needs = match lint {
            Some(lint) => {
                let line = format!("          LINT: ${{{{ needs.{lint}.result }}}}\n");
                assert!(result.contains(&line), "{id} lacks {line}");
                format!("{build}, {lint}, {tests}")
            }
            None => {
                assert!(!result.contains("LINT:"), "{result}");
                format!("{build}, {tests}")
            }
        };
        for line in [
            format!("\n    name: {name}\n"),
            format!("\n    needs: [{needs}]\n"),
            // Not `!cancelled()`: a skipped required check counts as passed.
            match id {
                "macos-result" => "\n    if: always() && github.event_name != 'merge_group' && github.event_name != 'push'\n".into(),
                _ => "\n    if: always()\n".into(),
            },
            format!("          BUILD: ${{{{ needs.{build}.result }}}}\n"),
            format!("          TESTS: ${{{{ needs.{tests}.result }}}}\n"),
            format!("          CODE: ${{{{ needs.{build}.outputs.code }}}}\n"),
            "        run: bash scripts/ci-shard-results.sh \"$RUNNER_TEMP/junit\"".into(),
        ] {
            assert!(result.contains(&line), "{id} lacks {line}");
        }
        assert_eq!(
            text.matches(&format!("\n    name: {name}\n")).count(),
            1,
            "another job is named {name}"
        );
    }
    for id in ["flaky-report", "nightly-report"] {
        assert!(job(&text, id).contains("\n    needs: [linux-result, macos-result]\n"));
    }
}

fn gate_checks_cache() -> PathBuf {
    support::gate_checks();
    support::gate_checks_cache()
}

/// Runs scripts/ci-shard-results.sh over `dir` with the given results;
/// returns (success, GITHUB_OUTPUT, stderr).
fn shard_results(dir: &Path, env: &[(&str, &str)]) -> (bool, String, String) {
    let output = dir.join("output");
    let _ = fs::remove_file(&output);
    let out = Command::new("bash")
        .arg(root().join("scripts/ci-shard-results.sh"))
        .arg(dir.join("junit"))
        .env("LANGSPAN_GATE_CHECKS_CACHE", gate_checks_cache())
        .env("GITHUB_OUTPUT", &output)
        .env_remove("GITHUB_STEP_SUMMARY")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let written = fs::read_to_string(&output).unwrap_or_default();
    (
        out.status.success(),
        written,
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// The value of output `name` in a GITHUB_OUTPUT file.
fn output_value(written: &str, name: &str) -> String {
    let mut lines = written.lines();
    let delimiter = lines
        .find_map(|l| l.strip_prefix(&format!("{name}<<")))
        .unwrap_or_else(|| panic!("no {name} in {written:?}"));
    lines
        .take_while(|l| *l != delimiter)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_platform_check_passes_only_when_its_build_and_every_shard_passed() {
    let dir = temp_dir("shard-results");
    let ok = |event: &str, code: &str, build: &str, tests: &str| {
        let env = [
            ("EVENT", event),
            ("CODE", code),
            ("BUILD", build),
            ("TESTS", tests),
        ];
        shard_results(&dir, &env).0
    };
    assert!(ok("merge_group", "true", "success", "success"));
    assert!(ok("pull_request", "true", "success", "skipped"));
    assert!(ok("land", "true", "success", "skipped"));
    assert!(!ok("land", "true", "failure", "skipped"));
    assert!(ok("merge_group", "false", "success", "skipped"));
    for tests in ["failure", "cancelled"] {
        assert!(!ok("merge_group", "true", "success", tests), "{tests}");
        assert!(!ok("pull_request", "true", "success", tests), "{tests}");
    }
    assert!(!ok("merge_group", "true", "success", "skipped"));
    assert!(!ok("push", "true", "success", "skipped"));
    for build in ["failure", "cancelled", "skipped", ""] {
        assert!(!ok("merge_group", "true", build, "skipped"), "{build}");
        assert!(!ok("pull_request", "true", build, "skipped"), "{build}");
    }

    let with_lint = |event: &str, code: &str, tests: &str, lint: &str| {
        let env = [
            ("EVENT", event),
            ("CODE", code),
            ("BUILD", "success"),
            ("LINT", lint),
            ("TESTS", tests),
        ];
        shard_results(&dir, &env)
    };
    assert!(with_lint("pull_request", "true", "skipped", "success").0);
    assert!(with_lint("merge_group", "true", "success", "success").0);
    assert!(with_lint("merge_group", "false", "skipped", "success").0);
    for lint in ["failure", "cancelled", "skipped", ""] {
        for (event, tests) in [("pull_request", "skipped"), ("merge_group", "success")] {
            let (passed, _, stderr) = with_lint(event, "true", tests, lint);
            assert!(!passed, "{event} with lint '{lint}'");
            assert!(
                stderr.contains(&format!("the lint job ended with '{lint}'")),
                "{stderr}"
            );
        }
    }

    for shard in [1, 2] {
        let to = dir.join(format!("junit/junit-macos-{shard}"));
        fs::create_dir_all(&to).unwrap();
        fs::copy(
            root().join("tests/fixtures/nextest/junit-retries.xml"),
            to.join("junit.xml"),
        )
        .unwrap();
    }
    let env = [
        ("EVENT", "push"),
        ("CODE", "true"),
        ("BUILD", "success"),
        ("TESTS", "failure"),
    ];
    let (passed, written, stderr) = shard_results(&dir, &env);
    let _ = fs::remove_dir_all(&dir);
    assert!(!passed);
    assert!(
        stderr.contains("the test shards ended with 'failure'"),
        "{stderr}"
    );
    assert!(stderr.contains("flaky_sample fails_every_try"), "{stderr}");
    assert_eq!(
        output_value(&written, "failed"),
        "flaky_sample fails_every_try\nflaky_sample fails_every_try"
    );
    assert_eq!(
        output_value(&written, "flaky"),
        "flaky_sample passes_on_its_second_try\nflaky_sample passes_on_its_second_try"
    );
}

const FAKE_GH_PR_HEAD: &str = r#"#!/bin/sh
if [ "$*" = "api repos/acme/shop/pulls/17 --jq .head.sha" ] && [ -n "${FAKE_PR_HEAD:-}" ]; then
  echo "$FAKE_PR_HEAD"
  exit 0
fi
echo "stub gh: unexpected $*" >&2
exit 1
"#;

#[test]
fn a_platform_check_passes_with_a_notice_only_when_a_newer_head_superseded_its_cancelled_run() {
    let dir = temp_dir("shard-superseded");
    fs::create_dir_all(dir.join("bin")).unwrap();
    support::write_executable(dir.join("bin/gh"), FAKE_GH_PR_HEAD);
    let path = format!(
        "{}:{}",
        dir.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let (run_head, newer) = ("a".repeat(40), "b".repeat(40));
    let check = |event: &str, build: &str, lint: &str, tests: &str, pr_head: &str| {
        let env = [
            ("PATH", path.as_str()),
            ("EVENT", event),
            ("CODE", "true"),
            ("BUILD", build),
            ("LINT", lint),
            ("TESTS", tests),
            ("GH_REPO", "acme/shop"),
            ("GH_TOKEN", "dummy"),
            ("PR_NUMBER", "17"),
            ("RUN_HEAD", run_head.as_str()),
            ("FAKE_PR_HEAD", pr_head),
        ];
        let output = Command::new("bash")
            .arg(root().join("scripts/ci-shard-results.sh"))
            .arg(dir.join("junit"))
            .env("LANGSPAN_GATE_CHECKS_CACHE", gate_checks_cache())
            .env_remove("GITHUB_OUTPUT")
            .env_remove("GITHUB_STEP_SUMMARY")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap(),
        )
    };
    for (build, lint, tests) in [
        ("cancelled", "success", "skipped"),
        ("success", "cancelled", "skipped"),
        ("cancelled", "cancelled", "cancelled"),
    ] {
        let (passed, text) = check("pull_request", build, lint, tests, &newer);
        assert!(passed, "{build}/{lint}/{tests}: {text}");
        assert!(
            text.contains(&format!("superseded by {newer}")) && text.contains("nothing to judge"),
            "{text}"
        );
    }
    for (event, build, lint, pr_head) in [
        ("pull_request", "cancelled", "success", run_head.as_str()),
        ("pull_request", "failure", "cancelled", newer.as_str()),
        ("pull_request", "cancelled", "failure", newer.as_str()),
        ("pull_request", "cancelled", "success", ""),
        ("pull_request", "cancelled", "success", "not-a-commit"),
        ("promotion", "cancelled", "success", newer.as_str()),
        ("merge_group", "cancelled", "success", newer.as_str()),
        ("push", "cancelled", "success", newer.as_str()),
    ] {
        let (passed, text) = check(event, build, lint, "skipped", pr_head);
        assert!(
            !passed,
            "{event} {build}/{lint} with head '{pr_head}': {text}"
        );
        assert!(!text.contains("superseded"), "{text}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_required_checks_can_read_whether_a_newer_head_superseded_their_run() {
    let text = workflow("check.yml");
    for id in ["linux-result", "macos-result"] {
        let result = job(&text, id);
        for line in [
            "\n      pull-requests: read\n",
            "          GH_TOKEN: ${{ github.token }}\n",
            "          GH_REPO: ${{ github.repository }}\n",
            "          PR_NUMBER: ${{ github.event.pull_request.number }}\n",
            "          RUN_HEAD: ${{ github.event.pull_request.head.sha }}\n",
        ] {
            assert!(result.contains(line), "{id} lacks {line}");
        }
    }
}

/// The self-hosted runner for a trusted event, GitHub's standard runner
/// for a pull request from a fork (docs/development-process.md#self-hosted-runner).
const TRUSTED_RUNNER: &str = "(github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository) && fromJSON('[\"self-hosted\",\"langspan-trusted\"]') || 'ubuntu-24.04'";

#[test]
fn only_the_linux_dry_runs_use_the_self_hosted_runner_and_never_for_a_fork() {
    let hosted = "\n    runs-on: ${{ vars.LINUX_RUNNER || 'ubuntu-24.04' }}\n";
    // Coverage stays on GitHub's runners until a timing test in
    // tests/report.rs passes on the self-hosted machine (issue #581).
    assert!(job(&workflow("coverage.yml"), "coverage").contains(hosted));
    assert!(job(&workflow("check.yml"), "linux-tests").contains(hosted));
    let bench = job(&workflow("bench.yml"), "dry-runs");
    assert!(bench.contains(&format!(
        "          - platform: linux\n            runner: ${{{{ {TRUSTED_RUNNER} }}}}\n"
    )));
    assert!(bench.contains(
        "          - platform: macos\n            runner: ${{ vars.MACOS_RUNNER || 'macos-26' }}\n"
    ));
    let dir = root().join(".github/workflows");
    let mut seen = Vec::new();
    for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
        let name = entry.expect("workflow entry").file_name();
        let name = name.to_str().expect("UTF-8 workflow name").to_owned();
        if !(name.ends_with(".yml") || name.ends_with(".yaml")) {
            continue;
        }
        let code: String = workflow(&name)
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        let expected = match name.as_str() {
            "bench.yml" => 1,
            _ => 0,
        };
        assert_eq!(code.matches("self-hosted").count(), expected, "{name}");
        assert_eq!(code.matches("langspan-trusted").count(), expected, "{name}");
        assert_eq!(code.matches(TRUSTED_RUNNER).count(), expected, "{name}");
        seen.push(name);
    }
    assert!(seen.iter().any(|name| name == "check.yml"), "{seen:?}");
}

#[test]
fn each_job_takes_its_runner_from_a_repository_variable() {
    let text = workflow("check.yml");
    assert!(
        job(&text, "linux").contains("\n    runs-on: ${{ vars.LINUX_RUNNER || 'ubuntu-24.04' }}\n")
    );
    assert!(job(&text, "macos").contains(
        "\n    runs-on: ${{ needs.lane.outputs.fast == 'true' && 'ubuntu-24.04' || vars.MACOS_RUNNER || 'macos-26' }}\n"
    ));
}

/// The lines of one `[profile.NAME]` section of .config/nextest.toml.
fn profile(config: &str, name: &str) -> String {
    let header = format!("[profile.{name}]");
    config
        .lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_pull_request_runs_the_fast_lane_and_a_queued_commit_every_test() {
    let text = workflow("check.yml");
    for line in [
        "LANGSPAN_CHECK_LANE: ${{ needs.lane.outputs.fast == 'true' && 'fast' || 'build' }}",
        "NEXTEST_PROFILE: ${{ needs.lane.outputs.fast == 'true' && 'ci-fast' || 'ci' }}",
    ] {
        assert!(text.contains(line), "check.yml lacks {line}");
    }
    assert!(
        job(&text, "linux").contains(
            "\n    timeout-minutes: ${{ needs.lane.outputs.fast == 'true' && 15 || github.event_name == 'merge_group' && 15 || 30 }}\n"
        ),
        "the linux job has no time limit by lane"
    );
    let macos = job(&text, "macos");
    assert!(
        macos.contains(
            "\n    timeout-minutes: ${{ needs.lane.outputs.fast == 'true' && 6 || 30 }}\n"
        ),
        "the macos job must not keep an unreachable merge_group timeout branch"
    );
    assert!(!text.contains("macOS is optional in the merge queue"));
    assert!(
        macos.contains(
            "\n    if: github.event_name != 'merge_group' && github.event_name != 'push'\n"
        )
    );
    assert!(macos.contains("the full macOS run happens after merge on main"));
    for step in [
        "uses: actions/checkout@",
        "name: Decide what the change touches",
    ] {
        assert!(
            macos.contains(&format!(
                "- if: ${{{{ env.FAST_LANE != 'true' }}}}\n        {step}"
            )),
            "macOS runs `{step}` on a pull request"
        );
    }
    let config = read(".config/nextest.toml");
    let fast = profile(&config, "ci-fast");
    assert!(fast.contains("inherits = \"ci\""), "{fast}");
    assert!(fast.contains("default-filter = "), "{fast}");
    for name in ["default", "ci"] {
        assert!(
            !profile(&config, name).contains("default-filter"),
            "the {name} profile leaves tests out, so the full lane would too"
        );
    }
}

const NOT_IN_FAST_LANE: &[&str] = &["langspan-models"];

/// The fast lane builds only what the `ci-fast` filter can select: every
/// library and binary, every test target of the two pure crates and each
/// langspan test the filter names. The targets come from `cargo metadata`,
/// which is Cargo's own target discovery, so a test added in a subfolder or
/// by a `[[test]]` entry that the script would miss fails here.
#[test]
fn the_fast_lane_builds_every_test_target_its_filter_selects() {
    let repo = tui_pr_repo();
    for env in [&[][..], &[("GITHUB_EVENT_NAME", "pull_request")][..]] {
        assert_fast_targets_built(&fast_targets_for(env, &repo));
    }
}

fn assert_fast_targets_built(printed: &[String]) {
    let args: Vec<&str> = printed.iter().map(String::as_str).collect();
    assert_eq!(args[..2], ["--lib", "--bins"], "{printed:?}");
    let default_filter = ci_fast_default_filter();
    let (targets, fast) = match &args[2..] {
        [targets @ .., "--ignore-default-filter", "-E", filter] => (targets, *filter),
        targets => (targets, default_filter.as_str()),
    };
    let built: Vec<&str> = targets
        .chunks(2)
        .map(|pair| match pair {
            ["--test", name] => *name,
            _ => panic!("not a --test NAME pair: {pair:?} in {printed:?}"),
        })
        .collect();

    let out = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(fast.matches("package(").count(), 2, "{fast}");
    for term in [
        "rdeps(",
        "all()",
        "kind(test)",
        "package(~",
        "package(/",
        "binary(",
    ] {
        assert!(
            !fast.contains(term),
            "the ci-fast filter has {term}: {fast}"
        );
    }
    assert_eq!(
        fast.matches("binary_id(").count(),
        fast.matches("binary_id(langspan::").count(),
        "the ci-fast filter names another package's binary: {fast}"
    );
    let mut langspan_tests = Vec::new();
    for package in metadata["packages"].as_array().unwrap() {
        let name = package["name"].as_str().unwrap();
        for target in package["targets"].as_array().unwrap() {
            if target["kind"] != serde_json::json!(["test"]) {
                continue;
            }
            let test = target["name"].as_str().unwrap();
            if name == "langspan" {
                langspan_tests.push(test.to_owned());
            } else if NOT_IN_FAST_LANE.contains(&name) {
                assert!(
                    !fast.contains(name),
                    "the ci-fast filter names {name}: build its tests in the fast lane and remove it from NOT_IN_FAST_LANE"
                );
            } else {
                assert!(
                    built.contains(&test),
                    "the fast lane doesn't build {name}'s test {test}, so the ci-fast filter can't run it"
                );
            }
        }
    }

    let named: Vec<&str> = fast
        .split("binary_id(langspan::")
        .skip(1)
        .map(|rest| rest.split(')').next().unwrap())
        .collect();
    assert!(named.contains(&"cli_transcript"), "{fast}");
    for name in named {
        assert!(
            langspan_tests.iter().any(|test| test == name),
            "the ci-fast filter names binary_id(langspan::{name}), which isn't a test target"
        );
        assert!(
            built.contains(&name),
            "the fast lane doesn't build langspan's test {name}"
        );
    }
}

#[test]
fn check_sh_refuses_an_unknown_lane_before_it_runs_anything() {
    let dir = temp_dir("check-lane");
    let out = Command::new("sh")
        .arg(root().join("scripts/check.sh"))
        .current_dir(&dir)
        .env("LANGSPAN_CHECK_LANE", "quick")
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(
            "LANGSPAN_CHECK_LANE is 'quick'; set it to fast, full, build, shard, lint or leftovers",
        ),
        "{stderr}"
    );
}

/// The landing gate's join of its parallel shards and TypeScript client, run
/// as written against children that exit with the given codes. The last code
/// is the TypeScript client's. Returns what the block leaves in `status` and
/// `named_only`.
fn gate_join(codes: &[i32]) -> String {
    let gate = read("scripts/land-gate.sh");
    let start = gate
        .find("\n  status=0\n")
        .expect("the gate's join starts with status=0");
    let end = gate[start..]
        .find("\n  if [ \"$status\" != 0 ] || [ -n \"$named_only\" ]; then")
        .expect("the gate prints the shard logs after its join")
        + start;
    let dir = temp_dir("gate-join");
    let mut script = format!(
        "target={}\nmkdir -p \"$target/land-gate-shards\"\n",
        dir.display()
    );
    script.push_str(": >\"$target/land-gate-shards/typescript.log\"\npids=\n");
    let (ts, shards) = codes.split_last().unwrap();
    for code in shards {
        script.push_str(&format!("(exit {code}) &\npids=\"$pids $!\"\n"));
    }
    script.push_str(&format!("(exit {ts}) &\nts_pid=$!\n"));
    script.push_str(&gate[start..end]);
    script.push_str("\necho \"status=$status named_only=${named_only:-no}\"\n");
    let out = Command::new("sh").arg("-c").arg(&script).output().unwrap();
    let _ = fs::remove_dir_all(&dir);
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout.lines().last().unwrap_or_default().to_owned()
}

#[test]
fn the_landing_gate_fails_when_any_shard_or_the_typescript_client_fails() {
    assert_eq!(gate_join(&[0, 0, 0, 0]), "status=0 named_only=no");
    assert_eq!(gate_join(&[0, 1, 0, 0]), "status=1 named_only=no");
    assert_eq!(gate_join(&[0, 0, 0, 3]), "status=3 named_only=no");
    assert_eq!(gate_join(&[0, 2, 0, 3]), "status=2 named_only=no");
    assert_eq!(gate_join(&[0, 86, 0, 0]), "status=0 named_only=yes");
}

/// Runs check.sh outside the repository with `env`; returns (exit code,
/// stderr). A refusal must come before any check, which would fail there.
fn check_sh_refusal(name: &str, env: &[(&str, &str)]) -> (Option<i32>, String) {
    let dir = temp_dir(name);
    let out = Command::new("sh")
        .arg(root().join("scripts/check.sh"))
        .current_dir(&dir)
        .env_remove("LANGSPAN_TEST_ARCHIVE")
        .env_remove("LANGSPAN_TEST_PARTITION")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

#[test]
fn check_sh_refuses_a_build_or_shard_lane_without_its_archive_or_partition() {
    for lane in ["build", "shard"] {
        let (code, stderr) = check_sh_refusal("check-archive", &[("LANGSPAN_CHECK_LANE", lane)]);
        assert_eq!(code, Some(2), "{stderr}");
        assert!(
            stderr.contains(&format!(
                "the {lane} lane needs LANGSPAN_TEST_ARCHIVE, the nextest archive's path"
            )),
            "{stderr}"
        );
    }
    for partition in ["", "1/4", "count:1/4", "hash:1/4", "time:0/4", "time:1"] {
        let (code, stderr) = check_sh_refusal(
            "check-partition",
            &[
                ("LANGSPAN_CHECK_LANE", "shard"),
                ("LANGSPAN_TEST_ARCHIVE", "/nonexistent/tests.tar.zst"),
                ("LANGSPAN_TEST_PARTITION", partition),
            ],
        );
        assert_eq!(code, Some(2), "{partition}: {stderr}");
        assert!(
            stderr.contains(&format!(
                "LANGSPAN_TEST_PARTITION is '{partition}'; the shard lane needs time:K/N"
            )),
            "{stderr}"
        );
    }
}

#[test]
fn the_shard_stage_refuses_to_run_without_its_shard_and_checks_what_nextest_selects() {
    let dir = temp_dir("foreign-home-shard");
    let out = Command::new("sh")
        .arg(root().join("scripts/test-foreign-home.sh"))
        .current_dir(&dir)
        .env("LANGSPAN_TEST_STAGE", "shard")
        .env("LANGSPAN_TEST_ARCHIVE", "/nonexistent/tests.tar.zst")
        .env_remove("LANGSPAN_TEST_SHARD")
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("the shard stage needs LANGSPAN_TEST_SHARD, the shard as K/N"),
        "{out:?}"
    );
    let script = read("scripts/test-foreign-home.sh");
    for line in [
        "    if [ \"${LANGSPAN_BENCH_DRY_RUNS:-}\" = skip ]; then skip=--skip-dry-runs; fi\n",
        "    if [ \"$selected\" != \"$expected\" ]; then\n",
        "      exit 1\n    fi\n    set -- \"$@\" -E \"$filter\"\n",
    ] {
        assert!(script.contains(line), "test-foreign-home.sh lacks {line}");
    }
}

/// Runs `gate-checks ci-shards` with `args`; returns (success, stdout, stderr).
/// It is a child process because CI runs it as one, from the shell.
fn ci_shards(args: &[&std::ffi::OsStr]) -> (bool, String, String) {
    let out = support::gate_checks_command("ci-shards")
        .args(args)
        .output()
        .expect("run gate-checks ci-shards");
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// `cargo nextest list --message-format json` output for `binaries` of
/// (binary id, [(test, matches)]): the fields `gate-checks ci-shards` reads.
fn nextest_list(binaries: &[(&str, &[(&str, bool)])]) -> String {
    let mut suites = serde_json::Map::new();
    for (binary, tests) in binaries {
        let mut cases = serde_json::Map::new();
        for (test, matches) in *tests {
            let status = if *matches {
                serde_json::json!({"status": "matches"})
            } else {
                serde_json::json!({"status": "mismatch", "reason": "ignored"})
            };
            cases.insert(
                (*test).into(),
                serde_json::json!({"kind": "test", "ignored": !matches, "filter-match": status}),
            );
        }
        suites.insert(
            (*binary).into(),
            serde_json::json!({"binary-id": binary, "testcases": cases}),
        );
    }
    serde_json::json!({"test-count": 0, "rust-suites": suites}).to_string()
}

/// Whether one filterset `gate-checks ci-shards assign` printed selects `test` of
/// `binary`. It reads only the three forms the command writes, joined by
/// ` | `, and `none()` for a shard given nothing, so a form it doesn't know
/// fails here.
fn selects(filter: &str, binary: &str, test: &str) -> bool {
    if filter == "none()" {
        return false;
    }
    let mut terms = Vec::new();
    let (mut depth, mut start) = (0, 0);
    for (i, c) in filter.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '|' if depth == 0 => {
                terms.push(filter[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    terms.push(filter[start..].trim());
    terms.iter().any(|term| {
        let is = |b: &str| b == binary;
        if let Some(rest) = term
            .strip_prefix("(binary_id(=")
            .and_then(|t| t.strip_suffix("))"))
        {
            let (b, inner) = rest.split_once(") & ").unwrap();
            if let Some(t) = inner.strip_prefix("test(=") {
                return is(b) && t == test;
            }
            let others = inner
                .strip_prefix("not (test(=")
                .and_then(|t| t.strip_suffix(')'))
                .unwrap();
            return is(b) && !others.split(") | test(=").any(|t| t == test);
        }
        let b = term
            .strip_prefix("binary_id(=")
            .and_then(|t| t.strip_suffix(')'))
            .unwrap_or_else(|| panic!("unknown filterset form {term}"));
        is(b)
    })
}

#[test]
fn measured_shards_give_every_test_to_exactly_one_shard() {
    let dir = temp_dir("ci-shards-cover");
    let times = dir.join("times.tsv");
    fs::write(
        &times,
        "# fixture\n\
         linux\tlangspan::a\tslow_one\t60.0\t1\n\
         linux\tlangspan::a\tslow_two\t40.0\t1\n\
         linux\tlangspan::a\t*\t9.0\t3\n\
         linux\tlangspan::b\tgone\t30.0\t1\n\
         linux\tlangspan::b\t*\t20.0\t2\n\
         linux\tlangspan::benchmark_harness\tdry_run_x\t50.0\t1\n\
         linux\tlangspan::benchmark_harness\t*\t1.0\t1\n\
         linux\tlangspan\t*\t5.0\t10\n\
         macos\tlangspan::a\tslow_one\t90.0\t1\n",
    )
    .unwrap();
    let binaries: &[(&str, &[(&str, bool)])] = &[
        (
            "langspan",
            &[("m::tests::one", true), ("m::tests::two", true)],
        ),
        (
            "langspan::a",
            &[
                ("slow_one", true),
                ("slow_two", true),
                ("l1", true),
                ("l2", true),
                ("new_test", true),
                ("ignored_one", false),
            ],
        ),
        ("langspan::b", &[("b1", true), ("b2", true)]),
        (
            "langspan::benchmark_harness",
            &[("dry_run_x", true), ("plain", true)],
        ),
        ("langspan::c", &[("c1", true), ("c2", true)]),
        ("langspan::d", &[("only_ignored", false)]),
    ];
    let list = dir.join("list.json");
    fs::write(&list, nextest_list(binaries)).unwrap();
    let running: Vec<(&str, &str)> = binaries
        .iter()
        .flat_map(|(b, tests)| tests.iter().filter(|t| t.1).map(move |t| (*b, t.0)))
        .collect();
    for skip in [false, true] {
        let mut seen = vec![0; running.len()];
        let mut counted = 0;
        for k in 1..=4 {
            let shard = format!("{k}/4");
            let mut args: Vec<&std::ffi::OsStr> = vec![
                "--times".as_ref(),
                times.as_os_str(),
                "assign".as_ref(),
                "--platform".as_ref(),
                "linux".as_ref(),
                "--threads".as_ref(),
                "2".as_ref(),
                "--shard".as_ref(),
                shard.as_ref(),
            ];
            if skip {
                args.push("--skip-dry-runs".as_ref());
            }
            args.push(list.as_os_str());
            let (ok, stdout, stderr) = ci_shards(&args);
            assert!(ok, "{stderr}");
            let (count, filter) = stdout.trim_end().split_once('\n').unwrap();
            let count: usize = count.parse().unwrap();
            let mine = running
                .iter()
                .filter(|(b, t)| selects(filter, b, t))
                .count();
            assert_eq!(count, mine, "shard {k}: {filter}");
            counted += count;
            for (i, (b, t)) in running.iter().enumerate() {
                if selects(filter, b, t) {
                    seen[i] += 1;
                }
            }
        }
        assert_eq!(counted, running.len());
        for (i, n) in seen.iter().enumerate() {
            assert_eq!(*n, 1, "{:?} runs in {n} shards", running[i]);
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn measured_shards_are_the_same_on_every_shard_whatever_the_list_order() {
    let dir = temp_dir("ci-shards-same");
    let times = dir.join("times.tsv");
    fs::write(
        &times,
        "linux\tlangspan::a\tx\t10.0\t1\nlinux\tlangspan::a\ty\t10.0\t1\nlinux\tlangspan::b\t*\t10.0\t2\n",
    )
    .unwrap();
    let forward: &[(&str, &[(&str, bool)])] = &[
        ("langspan::a", &[("x", true), ("y", true)]),
        ("langspan::b", &[("p", true), ("q", true)]),
    ];
    let backward: &[(&str, &[(&str, bool)])] = &[
        ("langspan::b", &[("q", true), ("p", true)]),
        ("langspan::a", &[("y", true), ("x", true)]),
    ];
    let mut outputs = Vec::new();
    for (name, binaries) in [("f", forward), ("f", forward), ("b", backward)] {
        let list = dir.join(format!("{name}.json"));
        fs::write(&list, nextest_list(binaries)).unwrap();
        let shards: Vec<String> = (1..=2)
            .map(|k| {
                let shard = format!("{k}/2");
                let (ok, stdout, stderr) = ci_shards(&[
                    "--times".as_ref(),
                    times.as_os_str(),
                    "assign".as_ref(),
                    "--platform".as_ref(),
                    "linux".as_ref(),
                    "--threads".as_ref(),
                    "1".as_ref(),
                    "--shard".as_ref(),
                    shard.as_ref(),
                    list.as_os_str(),
                ]);
                assert!(ok, "{stderr}");
                stdout
            })
            .collect();
        outputs.push(shards);
    }
    let mut times_rows = String::from("linux\tlangspan::a\tslow\t40.0\t1\n");
    let mut binaries: Vec<(String, Vec<(&str, bool)>)> =
        vec![("langspan::a".into(), vec![("slow", true)])];
    for b in 0..20 {
        times_rows.push_str(&format!("linux\tlangspan::b{b}\t*\t10.0\t1\n"));
        binaries.push((format!("langspan::b{b}"), vec![("t", true)]));
    }
    fs::write(&times, times_rows).unwrap();
    let list = dir.join("threads.json");
    let borrowed: Vec<(&str, &[(&str, bool)])> = binaries
        .iter()
        .map(|(b, t)| (b.as_str(), t.as_slice()))
        .collect();
    fs::write(&list, nextest_list(&borrowed)).unwrap();
    let first = |threads: Option<&str>| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "--times".as_ref(),
            times.as_os_str(),
            "assign".as_ref(),
            "--platform".as_ref(),
            "linux".as_ref(),
            "--shard".as_ref(),
            "1/2".as_ref(),
        ];
        if let Some(threads) = threads {
            args.push("--threads".as_ref());
            args.push(threads.as_ref());
        }
        args.push(list.as_os_str());
        let (ok, stdout, stderr) = ci_shards(&args);
        assert!(ok, "{stderr}");
        stdout
    };
    let standard = first(Some("4"));
    assert_ne!(standard, first(Some("3")));
    assert_ne!(standard, first(Some("8")));
    assert_eq!(first(None), standard);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0], outputs[2]);
    assert_eq!(
        outputs[0],
        [
            "3\n(binary_id(=langspan::a) & test(=x)) | binary_id(=langspan::b)\n",
            "1\n(binary_id(=langspan::a) & test(=y))\n",
        ]
    );
}

#[test]
fn measured_shards_refuse_a_bad_shard_or_a_name_a_filterset_cannot_hold() {
    let dir = temp_dir("ci-shards-refuse");
    let list = dir.join("list.json");
    fs::write(&list, nextest_list(&[("langspan::a", &[("x", true)])])).unwrap();
    let times = dir.join("none.tsv");
    for shard in ["0/4", "5/4", "1", "a/4"] {
        let (ok, _, stderr) = ci_shards(&[
            "--times".as_ref(),
            times.as_os_str(),
            "assign".as_ref(),
            "--platform".as_ref(),
            "linux".as_ref(),
            "--shard".as_ref(),
            shard.as_ref(),
            list.as_os_str(),
        ]);
        assert!(!ok, "{shard}");
        assert!(
            stderr.contains(&format!(
                "--shard is '{shard}'; expected K/N with 1 <= K <= N"
            )),
            "{stderr}"
        );
    }
    fs::write(&list, nextest_list(&[("langspan::a", &[("x(y)", true)])])).unwrap();
    let (ok, _, stderr) = ci_shards(&[
        "--times".as_ref(),
        times.as_os_str(),
        "assign".as_ref(),
        "--platform".as_ref(),
        "linux".as_ref(),
        "--shard".as_ref(),
        "1/4".as_ref(),
        list.as_os_str(),
    ]);
    let _ = fs::remove_dir_all(&dir);
    assert!(!ok);
    assert!(
        stderr.contains("the test name 'x(y)' has a character a nextest filterset can't hold"),
        "{stderr}"
    );
}

#[test]
fn measured_times_are_recorded_from_a_runs_junit_reports() {
    let dir = temp_dir("ci-shards-record");
    let times = dir.join("times.tsv");
    fs::write(
        &times,
        "macos\tlangspan::a\t*\t3.0\t2\nlinux\tlangspan::old\t*\t9.0\t9\n",
    )
    .unwrap();
    let junit = |name: &str, body: &str| {
        let path = dir.join(name);
        fs::write(
            &path,
            format!("<?xml version=\"1.0\"?><testsuites name=\"nextest-run\">{body}</testsuites>"),
        )
        .unwrap();
        path
    };
    let one = junit(
        "1.xml",
        "<testsuite name=\"langspan::a\"><testcase name=\"slow\" time=\"12.34\"/>\
         <testcase name=\"quick\" time=\"0.5\"/><testcase name=\"quicker\" time=\"0.3\"/></testsuite>",
    );
    let two = junit(
        "2.xml",
        "<testsuite name=\"langspan\"><testcase name=\"m::tests::t\" time=\"1.999\"/></testsuite>\
         <testsuite name=\"langspan::a\"><testcase name=\"edge\" time=\"2.0\"/></testsuite>",
    );
    let again = junit(
        "3.xml",
        "<testsuite name=\"langspan::a\"><testcase name=\"slow\" time=\"7.66\"/>\
         <testcase name=\"quick\" time=\"1.5\"/></testsuite>\
         <testsuite name=\"langspan\"><testcase name=\"m::tests::t\" time=\"2.001\"/></testsuite>",
    );
    let record = |reports: &[&std::path::Path]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "--times".as_ref(),
            times.as_os_str(),
            "record".as_ref(),
            "--platform".as_ref(),
            "linux".as_ref(),
        ];
        args.extend(reports.iter().map(|r| r.as_os_str()));
        let (ok, _, stderr) = ci_shards(&args);
        assert!(ok, "{stderr}");
        let text = fs::read_to_string(&times).unwrap();
        assert!(
            text.starts_with("# Measured test time per CI platform"),
            "{text}"
        );
        text.lines()
            .filter(|l| !l.starts_with('#'))
            .map(String::from)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        record(&[&one, &two]),
        [
            "linux\tlangspan\t*\t2.0\t1",
            "linux\tlangspan::a\t*\t0.8\t2",
            "linux\tlangspan::a\tedge\t2.0\t1",
            "linux\tlangspan::a\tslow\t12.3\t1",
            "macos\tlangspan::a\t*\t3.0\t2",
        ]
    );
    let rows = record(&[&one, &two, &again]);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        rows,
        [
            "linux\tlangspan\tm::tests::t\t2.0\t1",
            "linux\tlangspan::a\t*\t1.3\t2",
            "linux\tlangspan::a\tedge\t2.0\t1",
            "linux\tlangspan::a\tslow\t10.0\t1",
            "macos\tlangspan::a\t*\t3.0\t2",
        ]
    );
}

#[test]
fn measured_shards_balance_the_recorded_times_on_both_platforms() {
    for (platform, threads) in [("linux", "4"), ("macos", "3")] {
        for (shards, skip) in [("4", false), ("4", true), ("6", true)] {
            let mut args: Vec<&std::ffi::OsStr> = vec![
                "balance".as_ref(),
                "--platform".as_ref(),
                platform.as_ref(),
                "--threads".as_ref(),
                threads.as_ref(),
                "--shards".as_ref(),
                shards.as_ref(),
            ];
            if skip {
                args.push("--skip-dry-runs".as_ref());
            }
            let (ok, stdout, stderr) = ci_shards(&args);
            assert!(ok, "{stderr}");
            let seconds: Vec<f64> = stdout
                .lines()
                .map(|l| l.split('\t').nth(1).unwrap().parse().unwrap())
                .collect();
            let n: usize = shards.parse().unwrap();
            assert_eq!(seconds.len(), n, "{stdout}");
            let mean = seconds.iter().sum::<f64>() / n as f64;
            let slowest = seconds.iter().copied().fold(0.0, f64::max);
            assert!(
                slowest <= mean * 1.2,
                "{platform}, shards {shards}, dry runs skipped {skip}: the slowest shard takes {slowest} s against a mean of {mean} s\n{stdout}"
            );
        }
    }
}

#[test]
fn pull_requests_read_the_build_cache_and_only_trusted_pushes_write_it() {
    let text = workflow("check.yml");
    assert!(
        !text.contains("Swatinem/rust-cache"),
        "the build cache has one owner"
    );
    for (id, built) in [
        ("linux", ""),
        (
            "linux-lint",
            " 'debug/build/langspan-core/*/out/liblangspan_core-*.rmeta'",
        ),
        ("macos", ""),
    ] {
        let job = job(&text, id);
        let restore = job
            .split("uses: actions/cache/restore@")
            .skip(1)
            .find(|restore| !restore.contains(GATE_CHECKS_CACHE_KEY))
            .unwrap_or_else(|| panic!("{id} restores no build cache"));
        for part in [
            "BUILD_PREFIX: rust-v1-${{ runner.os }}-${{ runner.arch }}-${{ github.job }}-${{ hashFiles('rust-toolchain.toml') }}-\n",
            "BUILD_HASH: ${{ hashFiles('Cargo.lock') }}\n",
            "echo \"build-prefix=$BUILD_PREFIX\"\n",
            "echo \"build=$BUILD_PREFIX$BUILD_HASH\"\n",
        ] {
            assert!(job.contains(part), "{id}'s cache keys lack {part}");
        }
        for part in [
            "key: ${{ steps.keys.outputs.build }}\n",
            "restore-keys: ${{ steps.keys.outputs.build-prefix }}\n",
            "path: ${{ env.CACHE_PATHS }}",
        ] {
            assert!(restore.contains(part), "{id}'s restore lacks {part}");
        }
        assert!(
            job.contains("if: steps.changes.outputs.code == 'true' && !inputs.cold\n        uses: actions/cache/restore@"),
            "{id} restores the build cache on a cold run"
        );
        assert!(job.contains(
            &format!("if: ${{{{ !cancelled() && github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.changes.outputs.code == 'true' && steps.cache.outputs.cache-hit != 'true' }}}}\n        env:\n          LIMIT_MB: ${{{{ env.CACHE_LIMIT_MB }}}}\n        run: bash scripts/ci-cache-prune.sh{built}\n")
        ), "{id} could save a cache off trusted pushes, or not after a failed test");
        let save = job
            .split("uses: actions/cache/save@")
            .nth(1)
            .unwrap_or_else(|| panic!("{id} saves no build cache"));
        assert!(
            job.contains(
                "if: ${{ !cancelled() && steps.size.outputs.save == 'true' }}\n        uses: actions/cache/save@"
            ),
            "{id} saves without the size check"
        );
        assert!(save.contains("key: ${{ steps.keys.outputs.build }}"));
    }
    let release = workflow("release.yml");
    for cache in ["actions/cache", "rust-cache", "sccache"] {
        assert!(!release.contains(cache), "release.yml uses {cache}");
    }
}

#[test]
fn cargo_audit_has_its_own_cache_and_the_build_cache_paths_stay_put() {
    let text = workflow("check.yml");
    // actions/cache versions an entry by its path list: a change here
    // matches no entry main saved, and every pull request builds cold.
    assert!(
        text.contains(
            "  CACHE_PATHS: |\n    ~/.cargo/registry/index\n    ~/.cargo/registry/cache\n    \
             ~/.cargo/git/db\n    target\n    ~/.cache/langspan-ci-tools/cargo-nextest\n  CACHE_LIMIT_MB:"
        ),
        "CACHE_PATHS changed; change it in a pull request of its own"
    );
    let job = job(&text, "linux");
    let restore = job
        .split("- name: Restore cargo-audit\n")
        .nth(1)
        .expect("linux doesn't restore cargo-audit");
    for part in [
        "AUDIT_PREFIX: cargo-audit-v1-${{ runner.os }}-${{ runner.arch }}-${{ github.job }}-\n",
        "AUDIT_HASH: ${{ hashFiles('scripts/install-ci-tools.sh') }}\n",
        "echo \"audit-prefix=$AUDIT_PREFIX\"\n",
        "echo \"audit=$AUDIT_PREFIX$AUDIT_HASH\"\n",
    ] {
        assert!(job.contains(part), "the cargo-audit cache keys lack {part}");
    }
    for part in [
        "path: ~/.cache/langspan-ci-tools/cargo-audit\n",
        "key: ${{ steps.keys.outputs.audit }}\n",
        "restore-keys: ${{ steps.keys.outputs.audit-prefix }}\n",
    ] {
        assert!(
            restore.contains(part),
            "the cargo-audit restore lacks {part}"
        );
    }
    assert!(
        restore.contains("- name: Install the dependency policy"),
        "linux restores cargo-audit after installing it"
    );
    let save = job
        .split("- name: Save cargo-audit\n")
        .nth(1)
        .expect("linux doesn't save cargo-audit");
    assert!(save.starts_with(
        "        if: ${{ !cancelled() && github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.tools.outcome == 'success' && steps.audit-cache.outputs.cache-hit != 'true' }}\n"
    ), "cargo-audit could be saved off trusted pushes, or not after a failed test");
    assert!(save.contains("key: ${{ steps.keys.outputs.audit }}"));
}

#[test]
fn ci_downloads_cargo_nextest_checked_against_a_pinned_digest_for_each_platform() {
    let script = read("scripts/install-ci-tools.sh");
    assert!(
        script.contains(
            "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-$nextest"
        ),
        "the installer doesn't download cargo-nextest's upstream release"
    );
    for platform in ["  Linux-x86_64)\n", "  Darwin-arm64)\n"] {
        let block = script
            .split(platform)
            .nth(1)
            .and_then(|rest| rest.split(";;").next())
            .unwrap_or_else(|| panic!("the installer has no {platform:?} case"));
        let sha = block
            .split("nextest_sha=")
            .nth(1)
            .and_then(|rest| rest.lines().next())
            .unwrap_or_else(|| panic!("{platform:?} pins no nextest_sha"));
        assert!(
            sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "{platform:?} nextest_sha {sha:?} isn't a SHA-256"
        );
    }
    assert!(script.contains("\"$nextest_sha\""));
    assert!(
        !script.contains("build cargo-nextest"),
        "the installer still compiles cargo-nextest"
    );
}

#[test]
fn ci_has_one_compile_cache_and_takes_debug_info_from_cargo_toml() {
    for path in [
        ".github/workflows/check.yml",
        ".github/workflows/macos-postmerge.yml",
        ".github/workflows/bench.yml",
        "scripts/install-ci-tools.sh",
    ] {
        let text = read(path);
        for word in ["sccache", "SCCACHE", "RUSTC_WRAPPER"] {
            assert!(!text.contains(word), "{path} still names {word}");
        }
    }
    let mut workflows = 0;
    for entry in fs::read_dir(root().join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|ext| ext == "yml" || ext == "yaml")
        {
            workflows += 1;
            assert!(
                !fs::read_to_string(&path)
                    .unwrap()
                    .contains("CARGO_PROFILE_DEV_DEBUG"),
                "{} sets debug info in the environment",
                path.display()
            );
        }
    }
    assert!(workflows > 10, "found only {workflows} workflows");
    let manifest = read("Cargo.toml");
    let dev = manifest
        .split("\n[profile.dev]\n")
        .nth(1)
        .map(|rest| rest.split("\n[").next().unwrap_or(rest))
        .expect("Cargo.toml has no [profile.dev]; check.yml relies on it for line-tables-only debug info");
    assert!(
        dev.lines()
            .any(|line| line.trim() == "debug = \"line-tables-only\""),
        "Cargo.toml [profile.dev] must set debug = \"line-tables-only\": {dev}"
    );
}

#[test]
fn dev_builds_optimize_the_bundled_sqlite() {
    let manifest = read("Cargo.toml");
    let section = manifest
        .split("\n[profile.dev.package.libsqlite3-sys]\n")
        .nth(1)
        .map(|rest| rest.split("\n[").next().unwrap_or(rest))
        .expect("Cargo.toml has no [profile.dev.package.libsqlite3-sys]: unoptimized SQLite ran graph's doctor test past nextest's 180 s limit on CI (#1565)");
    assert!(
        section.lines().any(|line| line.trim() == "opt-level = 3"),
        "Cargo.toml must build the bundled SQLite with opt-level = 3 in dev and test builds: {section}"
    );
}

#[test]
fn check_yml_wires_test_selection_into_the_pull_request_lane_only() {
    let text = workflow("check.yml");
    let linux = job(&text, "linux");
    for part in [
        "LANGSPAN_SELECT_MODE: ${{ steps.changes.outputs.select_mode }}\n",
        "LANGSPAN_SELECT_TARGETS: ${{ steps.changes.outputs.select_targets }}\n",
        "LANGSPAN_SELECT_FILTER: ${{ steps.changes.outputs.select_filter }}\n",
    ] {
        assert!(linux.contains(part), "linux lacks {part}");
    }
    assert!(
        !job(&text, "linux-tests").contains("LANGSPAN_SELECT"),
        "the full lane's shards must never narrow"
    );
    let check = read("scripts/check.sh");
    assert!(
        check.contains(
            "if [ \"$lane\" = fast ] && [ \"${LANGSPAN_SELECT_MODE:-full}\" = selected ]"
        )
    );
    assert!(!read("scripts/test-foreign-home.sh").contains("LANGSPAN_SELECT"));
}

/// The steps of a job, each from its `- ` line to the next.
fn steps(job: &str) -> Vec<String> {
    job.split("\n      - ")
        .skip(1)
        .map(|step| format!("- {step}"))
        .collect()
}

#[test]
fn shard_archive_downloads_have_a_bounded_retry() {
    let text = workflow("check.yml");
    for os in ["linux", "macos"] {
        let steps = steps(&job(&text, &format!("{os}-tests")));
        let downloads: Vec<_> = steps
            .iter()
            .filter(|step| step.contains("uses: actions/download-artifact@"))
            .collect();
        let [first, retry] = downloads.as_slice() else {
            panic!(
                "{os} shards need two download attempts, found {}",
                downloads.len()
            );
        };
        for attempt in [first, retry] {
            let timeout = attempt.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("timeout-minutes: ")?
                    .parse::<u8>()
                    .ok()
            });
            assert!(matches!(timeout, Some(1..=10)), "{os}: {attempt}");
            assert!(attempt.contains(&format!("\n          name: tests-{os}\n")));
            assert!(attempt.contains("\n          path: ${{ runner.temp }}"));
        }
        assert!(first.contains("\n        id: download\n"));
        assert!(first.contains("\n        continue-on-error: true\n"));
        assert!(retry.contains("\n        if: steps.download.outcome == 'failure'\n"));
        assert!(!retry.contains("continue-on-error:"));
    }
}

#[test]
fn a_cold_run_on_main_saves_under_keys_the_skipped_restores_did_not_name() {
    // A cold manual run skips both restores, and a skipped step has no
    // outputs, so a save keyed on a restore's `cache-primary-key` gets an
    // empty key and the cache action saves nothing. The keys come from a
    // step of their own that a cold run still runs.
    let text = workflow("check.yml");
    assert!(
        !text.contains("cache-primary-key"),
        "a save reads a key from a restore that a cold run skips"
    );
    for (id, kinds) in [
        ("linux", &["build", "audit"][..]),
        ("linux-lint", &["build"][..]),
        ("macos", &["build"][..]),
    ] {
        let job = job(&text, id);
        let steps = steps(&job);
        let keys = steps
            .iter()
            .position(|step| step.contains("\n        id: keys\n"))
            .unwrap_or_else(|| panic!("{id} names no cache keys"));
        assert!(
            steps[keys].contains("if: steps.changes.outputs.code == 'true'\n"),
            "{id}: {}",
            steps[keys]
        );
        assert!(
            !steps[keys].contains("inputs.cold"),
            "{id}: {}",
            steps[keys]
        );
        for kind in kinds {
            let key = format!("key: ${{{{ steps.keys.outputs.{kind} }}}}");
            let prefix = format!("restore-keys: ${{{{ steps.keys.outputs.{kind}-prefix }}}}");
            let restore = steps
                .iter()
                .position(|step| step.contains("actions/cache/restore@") && step.contains(&key))
                .unwrap_or_else(|| panic!("{id} restores no {kind} cache under the named key"));
            assert!(steps[restore].contains(&prefix), "{id}: {}", steps[restore]);
            assert!(keys < restore, "{id} names the keys after restoring");
            assert!(
                steps
                    .iter()
                    .any(|step| step.contains("actions/cache/save@") && step.contains(&key)),
                "{id} saves no {kind} cache under the named key"
            );
        }
    }
}

#[test]
fn macos_runs_lint_build_and_tests_and_leaves_the_portable_checks_to_linux() {
    let text = workflow("check.yml");
    let macos = job(&text, "macos");
    assert!(
        macos.contains(
            "bash scripts/install-ci-tools.sh \"$HOME/.cache/langspan-ci-tools\" cargo-nextest\n"
        ),
        "macOS installs more than the test runner"
    );
    assert!(!macos.contains("cargo-audit"), "{macos}");
    assert!(macos.contains(
        "\n          LANGSPAN_CHECK_PORTABLE: \"false\"\n        run: sh scripts/check.sh\n"
    ));
    assert!(!job(&text, "linux").contains("LANGSPAN_CHECK_PORTABLE"));
    let check = read("scripts/check.sh");
    let portable: Vec<&str> = check
        .split("if [ \"$portable\" = true ]; then\n")
        .skip(1)
        .map(|block| &block[..block.find("\nfi\n").expect("the block ends")])
        .collect();
    let skipped = portable.join("\n");
    for command in [
        "cargo fmt --all -- --check",
        "cargo deny --locked check",
        "cargo audit --deny warnings",
        "cargo machete",
        "cargo doc --workspace",
    ] {
        assert!(skipped.contains(command), "macOS still runs {command}");
    }
    for command in [
        "cargo clippy",
        "test-foreign-home.sh",
        "demo-two-developers.sh",
    ] {
        assert!(!skipped.contains(command), "macOS skips {command}");
    }
}

#[test]
fn check_sh_refuses_an_unknown_portable_setting_before_it_runs_anything() {
    let dir = temp_dir("check-portable");
    let out = Command::new("sh")
        .arg(root().join("scripts/check.sh"))
        .current_dir(&dir)
        .env("LANGSPAN_CHECK_PORTABLE", "no")
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("LANGSPAN_CHECK_PORTABLE is 'no'; set it to true or false"),
        "{stderr}"
    );
}

#[test]
fn check_sh_refuses_an_unknown_lint_setting_or_a_lint_lane_with_lint_off() {
    let (code, stderr) = check_sh_refusal("check-lint", &[("LANGSPAN_CHECK_LINT", "no")]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("LANGSPAN_CHECK_LINT is 'no'; set it to true or false"),
        "{stderr}"
    );
    let (code, stderr) = check_sh_refusal(
        "check-lint",
        &[
            ("LANGSPAN_CHECK_LANE", "lint"),
            ("LANGSPAN_CHECK_LINT", "false"),
        ],
    );
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("the lint lane runs only lint, which LANGSPAN_CHECK_LINT=false skips"),
        "{stderr}"
    );
}

/// Runs check.sh outside the repository with a `cargo` on PATH that only
/// records its arguments; returns (success, one line per cargo call).
fn check_sh_cargo_calls(name: &str, env: &[(&str, &str)]) -> (bool, Vec<String>) {
    let dir = temp_dir(name);
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let log = dir.join("cargo.log");
    let cargo = bin.join("cargo");
    support::write_executable(
        &cargo,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new("sh")
        .arg(root().join("scripts/check.sh"))
        .current_dir(&dir)
        .env("PATH", path)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("LANGSPAN_CHECK_LINT")
        .env("LANGSPAN_CHECK_PORTABLE", "false")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let calls = fs::read_to_string(&log).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    (
        out.status.success(),
        calls.lines().map(str::to_owned).collect(),
    )
}

#[test]
fn the_lint_lane_runs_both_clippy_passes_and_nothing_else_and_lint_off_skips_them() {
    let clippy = [
        "clippy --workspace --all-targets --locked -- -D warnings",
        "clippy --workspace --lib --bins --locked -- -D warnings -D clippy::unwrap_used \
         -D clippy::expect_used -D clippy::panic -D clippy::unreachable -D clippy::unimplemented",
    ];
    let (passed, calls) =
        check_sh_cargo_calls("check-lint-lane", &[("LANGSPAN_CHECK_LANE", "lint")]);
    assert!(passed, "{calls:?}");
    assert_eq!(calls, clippy);
    let (passed, calls) =
        check_sh_cargo_calls("check-fast-lint", &[("LANGSPAN_CHECK_LANE", "fast")]);
    assert!(!passed);
    assert_eq!(calls, clippy);
    let (passed, calls) = check_sh_cargo_calls(
        "check-fast-no-lint",
        &[
            ("LANGSPAN_CHECK_LANE", "fast"),
            ("LANGSPAN_CHECK_LINT", "false"),
        ],
    );
    assert!(!passed);
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn linux_lints_beside_its_build_and_macos_in_its_build() {
    let text = workflow("check.yml");
    let lint = job(&text, "linux-lint");
    for line in [
        "\n    name: Linux lint\n",
        "\n    runs-on: ${{ vars.LINUX_RUNNER || 'ubuntu-24.04' }}\n",
        "\n    timeout-minutes: ${{ needs.lane.outputs.fast == 'true' && 15 || github.event_name == 'merge_group' && 15 || 30 }}\n",
        "        run: bash scripts/ci-changes.sh\n",
        "      - name: Check lint\n        if: steps.changes.outputs.code == 'true'\n        env:\n          LANGSPAN_CHECK_LANE: lint\n        run: sh scripts/check.sh\n",
    ] {
        assert!(lint.contains(line), "linux-lint lacks {line}");
    }
    assert!(!lint.contains("env.FAST_LANE != 'true'"), "{lint}");
    assert!(job(&text, "linux").contains(
        "\n          LANGSPAN_CHECK_LINT: \"false\"\n        run: sh scripts/check.sh\n"
    ));
    assert!(!job(&text, "macos").contains("LANGSPAN_CHECK_LINT"));
}

const GATE_CHECKS_CACHE_KEY: &str = "key: gate-checks-v1-${{ runner.os }}-${{ runner.arch }}-${{ hashFiles('rust-toolchain.toml', 'tools/gate-checks/Cargo.toml', 'tools/gate-checks/Cargo.lock', 'tools/gate-checks/src/**') }}";

#[test]
fn every_linux_job_that_runs_gate_checks_restores_one_build_that_only_a_main_push_saves() {
    let text = workflow("check.yml");
    for id in [
        "linux",
        "linux-lint",
        "linux-tests",
        "linux-result",
        "main-red",
    ] {
        let all = steps(&job(&text, id));
        let restore = all
            .iter()
            .position(|step| step.contains("- name: Restore the gate-checks build\n"))
            .unwrap_or_else(|| panic!("{id} does not restore the gate-checks build"));
        let step = &all[restore];
        assert!(
            step.contains("uses: actions/cache/restore@"),
            "{id}: {step}"
        );
        assert!(
            step.contains("path: ~/.cache/langspan/gate-checks\n"),
            "{id}: {step}"
        );
        assert!(step.contains(GATE_CHECKS_CACHE_KEY), "{id}: {step}");
        assert!(
            !step.contains("restore-keys"),
            "{id} restores another commit's gate-checks: {step}"
        );
        let first_use = all
            .iter()
            .position(|step| {
                [
                    "run: bash scripts/gate-checks.sh",
                    "run: bash scripts/ci-changes.sh",
                    "run: sh scripts/check.sh",
                    "run: bash scripts/ci-shard-results.sh",
                ]
                .iter()
                .any(|script| step.contains(script))
            })
            .unwrap_or_else(|| panic!("{id} runs no gate-checks"));
        assert!(
            restore < first_use,
            "{id} builds gate-checks before restoring it"
        );
        let saves = all
            .iter()
            .filter(|step| {
                step.contains("actions/cache/save@")
                    && step.contains("~/.cache/langspan/gate-checks")
            })
            .count();
        assert_eq!(saves, usize::from(id == "linux"), "{id}");
    }
    let save = steps(&job(&text, "linux"))
        .into_iter()
        .find(|step| step.contains("- name: Save the gate-checks build\n"))
        .unwrap();
    assert!(save.contains(GATE_CHECKS_CACHE_KEY), "{save}");
    assert!(
        save.contains("github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.changes.outcome == 'success' && steps.gate-checks-cache.outputs.cache-hit != 'true'"),
        "{save}"
    );
    let script = read("scripts/gate-checks.sh");
    for input in [
        "tools/gate-checks/Cargo.toml",
        "tools/gate-checks/Cargo.lock",
        "rust-toolchain.toml",
        "find tools/gate-checks/src -type f -name '*.rs'",
    ] {
        assert!(
            script.contains(input),
            "the cache key and gate-checks.sh's key name different inputs: {input}"
        );
    }
    assert!(script.contains("cache=$HOME/.cache/langspan/gate-checks\n"));
}

#[test]
fn the_suite_shares_one_policy_build_of_gate_checks_on_every_platform() {
    let script = read("scripts/test-foreign-home.sh");
    let block = "if [ \"$stage\" != archive ]; then\n  gate_checks=$(bash \"$policy_scripts/gate-checks.sh\" --binary)\n  LANGSPAN_GATE_CHECKS_CACHE=${gate_checks%/*/*}\n  export LANGSPAN_GATE_CHECKS_CACHE\nfi\n";
    assert!(
        !script.contains("bash scripts/gate-checks.sh --binary"),
        "{script}"
    );
    assert!(script.contains(block), "{script}");
    assert!(
        !script.contains("Darwin ]; then\n  gate_checks="),
        "{script}"
    );
    assert!(script.find(block).unwrap() < script.find("foreign cargo nextest run").unwrap());
    let support = read("tests/support/exec.rs");
    assert!(support.contains("std::env::var_os(\"LANGSPAN_GATE_CHECKS_CACHE\")"));
    assert!(support.contains(".env(\"LANGSPAN_GATE_CHECKS_CACHE\", gate_checks_cache())"));
    for path in [
        "tests/ci_workflows.rs",
        "tests/release_fixtures.rs",
        "tests/support/exec.rs",
    ] {
        let text = read(path);
        let built_apart = text
            .matches("env!(\"CARGO_TARGET_TMPDIR\")).join(\"gate-checks\")")
            .count();
        assert!(
            built_apart <= usize::from(path == "tests/support/exec.rs"),
            "{path} builds gate-checks apart from the shared build"
        );
    }
}

#[test]
fn ci_formats_lints_tests_and_audits_tools_gate_checks_by_its_own_manifest_outside_the_workspace() {
    let text = workflow("check.yml");
    let lint = job(&text, "linux-lint");
    let step = steps(&lint)
        .into_iter()
        .find(|step| step.contains("- name: Check tools/gate-checks\n"))
        .expect("linux-lint has a Check tools/gate-checks step");
    for line in [
        "if: steps.changes.outputs.code == 'true'\n",
        "CARGO_TARGET_DIR: ${{ runner.temp }}/gate-checks\n",
        "cargo fmt --manifest-path tools/gate-checks/Cargo.toml --all -- --check\n",
        "cargo clippy --manifest-path tools/gate-checks/Cargo.toml --all-targets --locked -- -D warnings\n",
        "NEXTEST_PROFILE: default\n",
        "NEXTEST_RETRIES: \"0\"\n",
        "cargo nextest run --manifest-path tools/gate-checks/Cargo.toml --locked\n",
    ] {
        assert!(
            step.contains(line),
            "the gate-checks step lacks {line}:\n{step}"
        );
    }
    assert!(
        !step.contains("cargo test --manifest-path tools/gate-checks"),
        "cargo test runs the gate-checks test binaries one after another:\n{step}"
    );
    let installs = steps(&lint)
        .into_iter()
        .position(|step| {
            step.contains("bash scripts/install-ci-tools.sh \"$HOME/.cache/langspan-ci-tools\" cargo-nextest\n")
        })
        .expect("linux-lint installs cargo-nextest");
    let runs = steps(&lint)
        .into_iter()
        .position(|step| step.contains("- name: Check tools/gate-checks\n"))
        .unwrap();
    assert!(installs < runs, "{lint}");
    let check = read("scripts/check.sh");
    let portable = check
        .split("if [ \"$portable\" = true ]; then\n")
        .nth(1)
        .expect("check.sh has a portable block");
    let real = portable
        .find("  cargo audit --deny warnings $audit_flags\n")
        .expect("check.sh audits Cargo.lock");
    let tool = portable
        .find("  cargo audit --deny warnings $audit_flags --file tools/gate-checks/Cargo.lock\n")
        .expect("check.sh audits tools/gate-checks/Cargo.lock in its portable block");
    assert!(real < tool && tool < portable.find("\nfi\n").unwrap());
    assert!(
        read("Cargo.toml").contains("exclude = [\"tools/gate-checks\", \"tools/release-smoke\"]"),
        "tools/gate-checks joined the workspace; drop its separate checks"
    );
}

#[test]
fn every_caller_runs_gate_checks_built_by_the_builder_script_and_no_python_check() {
    let blocklist = "--blocklist \"$policy_scripts/content-blocklist.txt\" .";
    for (path, runs) in [
        (
            "scripts/check.sh",
            vec![format!("gate_checks content --committed {blocklist}")],
        ),
        (
            "scripts/land-gate.sh",
            vec![
                format!("step \"content check\" gate_checks content --committed {blocklist}"),
                "run_step \"ratchets\" gate_checks ratchets --check .".to_owned(),
            ],
        ),
        (
            ".github/workflows/content.yml",
            vec!["bash scripts/gate-checks.sh content --committed --text-env PR_TITLE --text-env PR_BODY --blocklist scripts/content-blocklist.txt .".to_owned()],
        ),
        (
            ".github/workflows/ratchet-tighten.yml",
            vec!["bash scripts/gate-checks.sh ratchets --tighten --all".to_owned()],
        ),
    ] {
        let text = read(path);
        let build = if path.starts_with("scripts/") {
            "gate_checks() {\n  bash \"$policy_scripts/gate-checks.sh\" \"$@\"\n}"
        } else {
            "bash scripts/gate-checks.sh "
        };
        assert!(text.contains(build), "{path} does not build gate-checks through scripts/gate-checks.sh");
        assert!(!text.contains("land-tier1"), "{path} still names land-tier1");
        for run in runs {
            assert!(text.contains(&run), "{path} lacks {run}");
        }
        for python in ["ratchets.py", "content-check.py"] {
            assert!(!text.contains(python), "{path} still runs {python}");
        }
    }
    for name in ["content.yml", "ratchet-tighten.yml"] {
        let text = workflow(name);
        let install = text
            .find("rustup toolchain install\n")
            .unwrap_or_else(|| panic!("{name} installs no toolchain"));
        assert!(
            install < text.find("bash scripts/gate-checks.sh ").unwrap(),
            "{name} builds before it installs"
        );
    }
}

#[test]
fn runs_are_grouped_by_event_and_only_the_nightly_run_builds_the_release() {
    let text = workflow("check.yml");
    assert!(text.contains(
        "\nconcurrency:\n  group: check-${{ github.event_name }}-${{ github.event.pull_request.number || (github.event_name == 'push' && github.ref == 'refs/heads/main' && 'push') || github.sha }}\n  cancel-in-progress: *fast-lane\n"
    ));
    assert!(text.contains("\n  LANGSPAN_CHECK_RELEASE: ${{ github.event_name == 'schedule' }}\n"));
    assert!(workflow("release-build.yml").contains("cargo build"));
    let concurrency = text
        .split_once("\nconcurrency:\n")
        .map(|(_, after)| {
            after
                .lines()
                .take_while(|line| line.starts_with("  "))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .expect("check.yml has a top-level concurrency block");
    assert!(
        !concurrency.contains("queue:"),
        "pushes must keep GitHub's one-waiting-run queue so a newer push replaces an older waiting one: {concurrency}"
    );
}

/// Issue #588 waited on a person marking the release's fixtures pull request
/// ready. It opens ready for review, as the release app, whose pull requests
/// run the checks (one opened with `GITHUB_TOKEN` triggers no workflow).
#[test]
fn the_release_fixtures_pull_request_opens_ready_as_the_release_app() {
    let pr = job(&workflow("release.yml"), "release-fixtures-pr");
    let open = steps(&pr)
        .into_iter()
        .find(|step| step.contains("gh pr create"))
        .expect("release-fixtures-pr opens no pull request");
    assert!(
        !open.contains("--draft"),
        "the fixtures pull request opens as a draft"
    );
    assert!(
        !open.contains("mark this ready"),
        "the fixtures pull request body still asks to mark it ready"
    );
    assert!(open.contains("GH_TOKEN: ${{ steps.app-token.outputs.token }}"));
    assert!(
        pr.contains("permissions: {}"),
        "release-fixtures-pr gets a GITHUB_TOKEN scope"
    );
    assert!(pr.contains("permission-pull-requests: write"));
    assert!(
        open.contains("any new \\`NAMED_\\` list (compare it with the previous \\`NAMED_\\` list to see what it adds and drops; say why, with the issue)"),
        "release-fixtures-pr body does not tell reviewers to compare against the previous NAMED_ list"
    );
    assert!(
        !open.contains("its comment says what it adds and drops"),
        "release-fixtures-pr body still references a removed NAMED_ list comment"
    );
}

/// ADR 0058: four releases on 29 November turned main and trunk red until
/// each one's fixtures pull request landed. The release pull request now
/// carries them: a job with no write token builds them from its head, and
/// another pushes them to the release branch as the release app, never by
/// force, touching only the paths the script writes. After publishing, the
/// tag's lists are checked, and the fixtures pull request opens only for a
/// tag without them.
#[test]
fn the_release_pull_request_carries_its_own_fixtures() {
    let release = workflow("release.yml");
    let build = job(&release, "release-pr-fixtures");
    assert!(build.contains("needs: release-please"), "{build}");
    assert!(build.contains("needs.release-please.outputs.prs_created == 'true'"));
    assert!(build.contains("bash scripts/release-fixtures.sh \"$VERSION\""));
    assert!(
        build.contains("\n    permissions:\n      contents: read\n")
            && !build.contains("app-token"),
        "release-pr-fixtures runs the branch's code with a write token"
    );
    let push = job(&release, "release-pr-fixtures-push");
    assert!(push.contains("needs.release-pr-fixtures.outputs.written == 'true'"));
    assert!(push.contains("permissions: {}"), "{push}");
    assert!(push.contains("permission-contents: write"));
    assert!(!push.contains("permission-pull-requests"), "{push}");
    assert!(push.contains("BRANCH: release-please--branches--main--components--langspan"));
    let commit = steps(&push)
        .into_iter()
        .find(|step| step.contains("git push"))
        .expect("release-pr-fixtures-push pushes nothing");
    assert!(commit.contains("\"HEAD:refs/heads/$BRANCH\""), "{commit}");
    assert!(
        !commit.contains("--force") && !commit.contains("+HEAD"),
        "{commit}"
    );
    assert!(
        commit.contains("does not write"),
        "the patch's paths are not checked"
    );
    let read = commit
        .find("before=$(git ls-remote")
        .expect("the release branch is not read before the push");
    assert!(read < commit.find("git push").unwrap(), "{commit}");
    assert!(
        commit.contains("if [ -z \"$before\" ]; then")
            && commit.contains("::error::The release branch is gone"),
        "{commit}"
    );
    assert!(
        commit.contains("if [ \"$before\" != \"$HEAD_SHA\" ]; then"),
        "{commit}"
    );
    assert!(job(&release, "release-fixtures").contains("bash scripts/release-fixtures.sh --check"));
    assert!(
        job(&release, "release-fixtures-pr")
            .contains("needs.release-fixtures.outputs.patch == 'true'")
    );
}

/// Issue #662: release-please leaves its pull request alone for a `test:`
/// commit that changes no release notes, so once the release's fixtures
/// pull request merged, the open release pull request kept a head without
/// them and its checks kept failing. A push that merges a
/// `release-fixtures/` branch updates the release branch with main, as the
/// release app so its checks run (an update made with `GITHUB_TOKEN`
/// starts no workflow).
#[test]
fn a_merged_fixtures_pull_request_updates_the_release_branch() {
    let refresh = job(&workflow("release.yml"), "release-pr-refresh");
    assert!(refresh.contains("needs: release-please"), "{refresh}");
    let detect = steps(&refresh)
        .into_iter()
        .find(|step| step.contains("/commits/$GITHUB_SHA/pulls"))
        .expect("release-pr-refresh doesn't ask which pull request the push merged");
    assert!(detect.contains("^release-fixtures/v"), "{detect}");
    let update = steps(&refresh)
        .into_iter()
        .find(|step| step.contains("gh pr update-branch"))
        .expect("release-pr-refresh doesn't update the release branch");
    assert!(update.contains("GH_TOKEN: ${{ steps.app-token.outputs.token }}"));
    assert!(update.contains("if: steps.merged.outputs.fixtures == 'true'"));
    assert!(update.contains("--head release-please--branches--main--components--langspan"));
    assert!(update.contains("isCrossRepository"), "{update}");
    assert!(refresh.contains("permission-contents: write"));
    assert!(
        refresh.contains("\n    permissions:\n      contents: read #")
            && !refresh.contains("\n      contents: write"),
        "release-pr-refresh's GITHUB_TOKEN may write"
    );
}

/// Runs scripts/ci-cache-prune.sh in `dir`; returns (GITHUB_OUTPUT, stdout).
fn cache_prune(dir: &Path) -> (String, String) {
    let output = dir.join("output");
    let out = Command::new("bash")
        .arg(root().join("scripts/ci-cache-prune.sh"))
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env("GITHUB_OUTPUT", &output)
        .output()
        .unwrap();
    assert!(out.status.success(), "ci-cache-prune.sh failed: {out:?}");
    let written = fs::read_to_string(&output).unwrap_or_default();
    (written, String::from_utf8(out.stdout).unwrap())
}

#[test]
fn the_build_cache_holds_dependencies_and_is_keyed_by_platform_toolchain_and_lockfile() {
    let prune = read("scripts/ci-cache-prune.sh");
    assert!(
        prune.contains("\ncargo clean --locked --workspace\n"),
        "{prune}"
    );
    assert!(!prune.contains("cargo clean --locked -p"), "{prune}");
    let text = workflow("check.yml");
    for id in ["linux", "linux-lint", "macos"] {
        let job = job(&text, id);
        assert!(
            job.contains("BUILD_PREFIX: rust-v1-${{ runner.os }}-${{ runner.arch }}-${{ github.job }}-${{ hashFiles('rust-toolchain.toml') }}-\n")
                && job.contains("BUILD_HASH: ${{ hashFiles('Cargo.lock') }}\n"),
            "{id}'s build cache key changed"
        );
    }
    let prefix = "rust-v1-${{ runner.os }}-${{ runner.arch }}-";
    let toolchain = "-${{ hashFiles('rust-toolchain.toml') }}-";
    let lockfile = "${{ hashFiles('Cargo.lock') }}";
    for (name, keys) in [
        ("check.yml", 4),
        ("macos-postmerge.yml", 1),
        ("bench.yml", 1),
        ("typescript-client.yml", 1),
        ("dst-nightly.yml", 2),
    ] {
        let text = workflow(name);
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|line| {
                line.starts_with("BUILD_HASH: ") || line.starts_with(&format!("key: {prefix}"))
            })
            .collect();
        assert_eq!(lines.len(), keys, "{name}: {lines:?}");
        for line in lines {
            assert!(
                line.ends_with(lockfile) && !line.contains("install-ci-tools"),
                "{name}: the build cache key is OS, arch, job, toolchain and Cargo.lock only: {line}"
            );
            assert!(
                line.starts_with("BUILD_HASH: ") || line.contains(toolchain),
                "{name}: {line}"
            );
        }
    }
}

#[test]
fn main_saves_no_build_cache_from_a_run_that_built_no_tests() {
    let dir = temp_dir("cache-prune");
    fs::create_dir_all(dir.join("target/debug/deps")).unwrap();
    let (output, stdout) = cache_prune(&dir);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(output, "save=false\n", "{stdout}");
    assert!(
        stdout.contains("this run built nothing it caches (target/debug/langspan is missing)"),
        "{stdout}"
    );
}

#[test]
fn main_saves_the_lint_jobs_cache_only_when_it_linted_langspan_core() {
    let workflow = workflow("check.yml");
    let lint = job(&workflow, "linux-lint");
    let glob = lint
        .split("run: bash scripts/ci-cache-prune.sh '")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .expect("linux-lint passes ci-cache-prune.sh no glob");
    let dir = temp_dir("cache-prune-lint");
    let build = dir.join("target/debug/build");
    for crate_dir in ["serde/0123/out", "langspan-core/4567/out"] {
        fs::create_dir_all(build.join(crate_dir)).unwrap();
    }
    fs::write(build.join("serde/0123/out/libserde-0123.rmeta"), "").unwrap();
    let prune = |dir: &Path| {
        let output = dir.join("output");
        let _ = fs::remove_file(&output);
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let cargo = bin.join("cargo");
        support::write_executable(&cargo, "#!/bin/sh\nexit 0\n");
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let out = Command::new("bash")
            .arg(root().join("scripts/ci-cache-prune.sh"))
            .arg(glob)
            .current_dir(dir)
            .env_remove("CARGO_TARGET_DIR")
            .env("PATH", path)
            .env("GITHUB_OUTPUT", &output)
            .env("CACHE_PATHS", dir.join("target").display().to_string())
            .env("LIMIT_MB", "64")
            .output()
            .unwrap();
        assert!(out.status.success(), "ci-cache-prune.sh failed: {out:?}");
        (
            fs::read_to_string(&output).unwrap_or_default(),
            String::from_utf8(out.stdout).unwrap(),
        )
    };
    let (output, stdout) = prune(&dir);
    assert_eq!(output, "save=false\n", "{stdout}");
    assert!(
        stdout.contains(&format!("target/{glob} is missing")),
        "{stdout}"
    );
    fs::write(
        build.join("langspan-core/4567/out/liblangspan_core-4567.rmeta"),
        "",
    )
    .unwrap();
    let (output, stdout) = prune(&dir);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(output, "save=true\n", "{stdout}");
}

/// Runs scripts/ci-cache-size.sh over `paths` with `limit_mb`, and returns
/// (GITHUB_OUTPUT, stdout).
fn cache_size(paths: &str, limit_mb: &str) -> (String, String) {
    let dir = temp_dir("cache-size");
    let output = dir.join("output");
    let out = Command::new("bash")
        .arg(root().join("scripts/ci-cache-size.sh"))
        .env("CACHE_PATHS", paths)
        .env("LIMIT_MB", limit_mb)
        .env("GITHUB_OUTPUT", &output)
        .output()
        .unwrap();
    let written = fs::read_to_string(&output).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    assert!(out.status.success(), "ci-cache-size.sh failed: {out:?}");
    (written, String::from_utf8(out.stdout).unwrap())
}

#[test]
fn the_build_cache_is_saved_only_within_its_size_limit() {
    let dir = temp_dir("cache-tree");
    fs::create_dir_all(dir.join("target/debug")).unwrap();
    fs::write(dir.join("target/debug/big"), vec![7u8; 3 * 1024 * 1024]).unwrap();
    let paths = format!(
        "{}\n{}\n",
        dir.join("target").display(),
        dir.join("missing").display()
    );
    let (output, stdout) = cache_size(&paths, "2");
    assert_eq!(output, "save=false\n", "{stdout}");
    assert!(stdout.contains("over the 2 MB limit"), "{stdout}");
    let (output, stdout) = cache_size(&paths, "64");
    assert_eq!(output, "save=true\n", "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_ci_test_archive_uses_long_distance_matching() {
    let script = read("scripts/test-foreign-home.sh");
    assert!(
        script.contains(
            "cargo nextest archive --workspace --locked --zstd-long --archive-file \"$archive\"\n"
        ),
        "{script}"
    );
    assert_eq!(
        script.matches("cargo nextest archive").count(),
        1,
        "{script}"
    );
}

#[test]
fn the_suite_runs_under_nextest_with_retries_only_off_pull_requests() {
    let script = read("scripts/test-foreign-home.sh");
    assert!(script.contains("cargo nextest run --workspace --locked"));
    assert!(script.contains("cargo test --doc --workspace --locked"));
    assert!(
        workflow("check.yml")
            .contains("NEXTEST_RETRIES: ${{ needs.lane.outputs.fast == 'true' && '0' || '2' }}")
    );
    let config = read(".config/nextest.toml");
    for line in [
        "slow-timeout = { period = \"60s\", terminate-after = 3 }",
        "leak-timeout = { period = \"1s\", result = \"fail\" }",
        "test-threads = \"num-cpus\"",
        "junit.path = \"junit.xml\"",
    ] {
        assert!(
            config.lines().any(|l| l == line),
            "nextest.toml lacks {line}"
        );
    }
    assert!(
        !config.lines().any(|l| l.starts_with("retries")),
        "retries come from NEXTEST_RETRIES by event, not from the profile"
    );
}

/// A new empty directory under the system temporary directory.
fn temp_dir(name: &str) -> PathBuf {
    let label: String = name.chars().take(12).collect();
    support::scratch_dir(&format!("c-{label}"))
}

/// Runs `gate-checks flaky-tests` on `junit` and returns (stdout, summary,
/// GITHUB_OUTPUT).
fn flaky_report(junit: &Path) -> (String, String, String) {
    let dir = temp_dir("flaky-report");
    let summary = dir.join("summary.md");
    let output = dir.join("output");
    let out = support::gate_checks_command("flaky-tests")
        .arg(junit)
        .env("GITHUB_STEP_SUMMARY", &summary)
        .env("GITHUB_OUTPUT", &output)
        .output()
        .expect("run gate-checks flaky-tests");
    let read_or_empty = |p: &Path| fs::read_to_string(p).unwrap_or_default();
    let result = (read_or_empty(&summary), read_or_empty(&output));
    let _ = fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "gate-checks flaky-tests failed: {out:?}"
    );
    (String::from_utf8(out.stdout).unwrap(), result.0, result.1)
}

#[test]
fn the_flaky_report_names_a_test_that_passed_only_on_retry_and_no_other() {
    let (stdout, summary, output) =
        flaky_report(&root().join("tests/fixtures/nextest/junit-retries.xml"));
    assert_eq!(stdout, "flaky_sample passes_on_its_second_try\n");
    assert!(summary.contains("passed only on retry"), "{summary}");
    assert!(summary.contains("`flaky_sample passes_on_its_second_try`"));
    assert!(!summary.contains("fails_every_try"), "{summary}");
    assert!(!summary.contains("always_passes"), "{summary}");
    let mut lines = output.lines();
    let delimiter = lines
        .next()
        .and_then(|l| l.strip_prefix("flaky<<"))
        .unwrap_or_else(|| panic!("no flaky output in {output:?}"));
    assert_eq!(lines.next(), Some("flaky_sample passes_on_its_second_try"));
    assert_eq!(lines.next(), Some(delimiter));
}

#[test]
fn the_flaky_report_says_so_when_no_test_or_no_report_is_there() {
    let dir = temp_dir("flaky-none");
    let junit = dir.join("junit.xml");
    fs::write(
        &junit,
        r#"<testsuites><testsuite name="a"><testcase name="t" classname="a" time="0.1"/></testsuite></testsuites>"#,
    )
    .unwrap();
    let (stdout, summary, output) = flaky_report(&junit);
    assert_eq!(stdout, "");
    assert!(
        summary.contains("No test passed only on retry."),
        "{summary}"
    );
    assert!(output.starts_with("flaky<<"), "{output}");
    assert_eq!(output.lines().count(), 2, "{output}");

    let (stdout, summary, _) = flaky_report(&dir.join("missing.xml"));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(stdout, "");
    assert!(summary.contains("No JUnit report"), "{summary}");
}

/// Runs scripts/ci-failed-tests.sh on `junit`; returns (stdout, GITHUB_OUTPUT).
fn failed_tests(junit: &Path) -> (String, String) {
    let dir = temp_dir("failed-tests");
    let output = dir.join("output");
    let out = Command::new("bash")
        .arg(root().join("scripts/ci-failed-tests.sh"))
        .arg(junit)
        .env("GITHUB_OUTPUT", &output)
        .output()
        .unwrap();
    let written = fs::read_to_string(&output).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    assert!(out.status.success(), "ci-failed-tests.sh failed: {out:?}");
    (String::from_utf8(out.stdout).unwrap(), written)
}

#[test]
fn the_macos_failure_report_names_the_tests_that_failed_every_try_and_no_other() {
    let (stdout, output) = failed_tests(&root().join("tests/fixtures/nextest/junit-retries.xml"));
    assert_eq!(stdout, "flaky_sample fails_every_try\n");
    let mut lines = output.lines();
    let delimiter = lines
        .next()
        .and_then(|l| l.strip_prefix("failed<<"))
        .unwrap_or_else(|| panic!("no failed output in {output:?}"));
    assert_eq!(lines.next(), Some("flaky_sample fails_every_try"));
    assert_eq!(lines.next(), Some(delimiter));

    let (stdout, output) = failed_tests(Path::new("/nonexistent/junit.xml"));
    assert_eq!(stdout, "");
    assert_eq!(output.lines().count(), 2, "{output}");

    let dir = temp_dir("failed-many");
    let cases: String = (0..53)
        .map(|i| format!(r#"<testcase name="t{i}" classname="b"><failure/></testcase>"#))
        .collect();
    let junit = dir.join("junit.xml");
    fs::write(
        &junit,
        format!("<testsuites><testsuite name=\"b\">{cases}</testsuite></testsuites>"),
    )
    .unwrap();
    let (stdout, _) = failed_tests(&junit);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(stdout.lines().count(), 51, "{stdout}");
    assert!(stdout.ends_with("and 3 more; the run's JUnit report lists them all\n"));
}

#[test]
fn a_red_or_green_main_runs_the_main_red_report_for_each_platform_with_issues_write_only() {
    let text = workflow("check.yml");
    let report = job(&text, "main-red");
    for line in [
        "\n    needs: [linux-result, macos-result, trunk-decisions, trunk-typescript, workflows]\n",
        "\n    if: always() && ((github.event_name == 'push' && github.ref == 'refs/heads/main') || (github.event_name == 'workflow_dispatch' && (inputs.main_red_dry_run == 'Linux' || inputs.main_red_dry_run == 'macOS')))\n",
        "\n    permissions:\n      actions: write\n      issues: write\n    concurrency:\n",
        "\n      group: main-red-${{ github.event_name }}-${{ matrix.platform }}\n      cancel-in-progress: false\n",
        "\n        platform: [Linux, macOS]\n",
        "\n          persist-credentials: false\n",
        "\n          RESULT: ${{ github.event_name == 'workflow_dispatch' && 'failure' || (matrix.platform == 'macOS' && needs.macos-result.result) || ((needs.trunk-decisions.result == 'failure' || needs.trunk-typescript.result == 'failure' || needs.workflows.result == 'failure') && 'failure') || needs.linux-result.result }}\n",
        "\n          RUN_ID: ${{ inputs.main_red_run || github.run_id }}\n",
        "\n          DRY_RUN: ${{ github.event_name == 'workflow_dispatch' }}\n",
        "\n        run: bash scripts/gate-checks.sh ci-main-red",
    ] {
        assert!(report.contains(line), "main-red lacks {line}");
    }
    assert_eq!(
        report
            .matches(
                "if: github.event_name == 'push' || inputs.main_red_dry_run == matrix.platform"
            )
            .count(),
        4,
        "{report}"
    );
    let permissions = report.split("    permissions:\n").nth(1).unwrap();
    let scopes: Vec<_> = permissions
        .lines()
        .take_while(|l| l.starts_with("      "))
        .collect();
    assert_eq!(
        scopes,
        ["      actions: write", "      issues: write"],
        "{report}"
    );
    let on = text.split("\npermissions:").next().unwrap();
    assert!(on.contains("      main_red_dry_run:\n        description: "));
    assert!(on.contains(
        "        type: choice\n        options: [\"off\", Linux, macOS]\n        default: \"off\"\n"
    ));
    assert!(on.contains("      main_red_run:\n        description: "));

    assert!(!text.contains("\n  macos-report:\n"));
    assert!(!text.contains("\n  trunk-red:\n"));
    let writers: Vec<_> = ["flaky-report", "nightly-report", "main-red"]
        .iter()
        .filter(|id| job(&text, id).contains("issues: write"))
        .collect();
    assert_eq!(writers.len(), 3);
    assert_eq!(text.matches("issues: write").count(), 3, "{text}");
    assert_eq!(
        text.matches("\n      actions: write\n").count(),
        1,
        "{text}"
    );
}

#[test]
fn every_job_that_runs_gate_checks_installs_the_toolchain_first() {
    for (name, jobs) in [
        (
            "check.yml",
            &[
                "linux",
                "linux-tests",
                "linux-result",
                "macos-tests",
                "macos-result",
                "main-red",
            ][..],
        ),
        (
            "macos-postmerge.yml",
            &["macos-tests", "macos-result", "main-red"][..],
        ),
    ] {
        let text = workflow(name);
        for id in jobs {
            let body = job(&text, id);
            let first = [
                "bash scripts/gate-checks.sh ",
                "bash scripts/ci-shard-results.sh ",
            ]
            .iter()
            .filter_map(|call| body.find(call))
            .min()
            .unwrap_or_else(|| panic!("{name} {id} runs no gate-checks"));
            let install = body
                .find("rustup toolchain install\n")
                .unwrap_or_else(|| panic!("{name} {id} installs no toolchain"));
            assert!(
                install < first,
                "{name} {id} runs gate-checks before it installs"
            );
            assert!(
                body.contains("actions/checkout@"),
                "{name} {id} checks out nothing to build"
            );
        }
        for python in ["flaky-tests.py", "slow-tests.py", "ci-main-red.py"] {
            assert!(!text.contains(python), "{name} still runs {python}");
        }
    }
}

#[test]
fn rerun_failed_reruns_a_finished_push_run_on_main_once_and_runs_no_repository_code() {
    let text = workflow("rerun-failed.yml");
    for line in [
        "\non:\n  workflow_dispatch:\n",
        "\npermissions: {}\n",
        "\n    permissions:\n      actions: write\n    concurrency:\n",
        "\n      group: rerun-failed-${{ inputs.run_id }}\n      cancel-in-progress: false\n",
        "\n          RUN_ID: ${{ inputs.run_id }}\n",
        "            '' | *[!0-9]*) ",
        "if [ \"$path $event $branch\" != \".github/workflows/check.yml push main\" ]; then\n",
        "if [ \"$attempt\" != 1 ]; then\n",
        "if [ \"$conclusion\" != failure ]; then\n",
        "timeout 60 gh run rerun \"$RUN_ID\" --failed\n",
        "for _ in $(seq 60); do\n",
        "            sleep 30\n",
    ] {
        assert!(text.contains(line), "rerun-failed.yml lacks {line}");
    }
    assert!(!text.contains("actions/checkout"), "{text}");
    assert!(!text.contains("run: ${{"), "{text}");
    assert_eq!(text.matches("${{ inputs.run_id }}").count(), 2, "{text}");
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &upload_timeout_log()),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
    );
    assert!(
        run.calls
            .contains("\nworkflow run rerun-failed.yml --repo o/r --ref main -f run_id=200\n"),
        "{}",
        run.calls
    );
}

/// What one run of `gate-checks ci-main-red` did against the gh stub.
struct MainRed {
    ok: bool,
    stdout: String,
    stderr: String,
    /// Every gh call, one per line.
    calls: String,
    /// What the issue writes read on stdin.
    body: String,
    summary: String,
    /// The fixtures whose flood the stub wrote to the end.
    finished: String,
}

impl MainRed {
    fn writes(&self) -> Vec<&str> {
        self.calls
            .lines()
            .filter(|c| {
                [
                    "issue create",
                    "issue comment",
                    "issue close",
                    "issue edit",
                    "label create",
                    "workflow run",
                ]
                .iter()
                .any(|w| c.starts_with(w))
            })
            .collect()
    }
}

/// Runs `gate-checks ci-main-red` with tests/fixtures/ci-main-red/gh first on
/// PATH, for run 200 of repository o/r. `files` go into the stub's override
/// directory (the open issues are `issue-list.json`). A process test: what
/// it verifies is the script driving a child gh and what it hands to it.
fn main_red(platform: &str, result: &str, dry_run: bool, files: &[(&str, &str)]) -> MainRed {
    main_red_with(platform, result, dry_run, files, &[])
}

fn main_red_with(
    platform: &str,
    result: &str,
    dry_run: bool,
    files: &[(&str, &str)],
    env: &[(&str, &str)],
) -> MainRed {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("main-red");
    let bin = dir.join("bin");
    let over = dir.join("override");
    fs::create_dir_all(&bin).unwrap();
    for (name, text) in files {
        let path = over.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let fixtures = root().join("tests/fixtures/ci-main-red");
    fs::copy(fixtures.join("gh"), bin.join("gh")).unwrap();
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let log = dir.join("calls");
    let summary = dir.join("summary.md");
    let out = support::gate_checks_command("ci-main-red")
        .env("PATH", path)
        .env("GH_STUB_FIXTURES", &fixtures)
        .env("GH_STUB_OVERRIDE", &over)
        .env("GH_STUB_LOG", &log)
        .env("GITHUB_STEP_SUMMARY", &summary)
        .env("PLATFORM", platform)
        .env("RESULT", result)
        .env("RUN_ID", "200")
        .env("REPO", "o/r")
        .env("SERVER_URL", "https://github.com")
        .env("DRY_RUN", if dry_run { "true" } else { "false" })
        .envs(env.iter().copied())
        .env_remove("GH_TOKEN")
        .output()
        .expect("run gate-checks ci-main-red");
    let read_or_empty = |p: &Path| fs::read_to_string(p).unwrap_or_default();
    let run = MainRed {
        ok: out.status.success(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
        calls: read_or_empty(&log),
        body: read_or_empty(&dir.join("calls.body")),
        summary: read_or_empty(&summary),
        finished: read_or_empty(&dir.join("calls.finished")),
    };
    let _ = fs::remove_dir_all(&dir);
    run
}

const MACOS_TITLE: &str = "main-red: macOS checks failing on main";
const LINUX_TITLE: &str = "main-red: Linux checks failing on main";

fn open_issues(issues: &[(u32, &str)]) -> String {
    let rows: Vec<_> = issues
        .iter()
        .map(|(n, t)| format!(r#"{{"number": {n}, "title": "{t}"}}"#))
        .collect();
    format!("[{}]", rows.join(", "))
}

#[test]
fn a_red_platform_with_no_open_issue_opens_one_labelled_main_red_with_the_whole_report() {
    let run = main_red("macOS", "failure", false, &[]);
    assert!(run.ok, "{}", run.stderr);
    let writes = run.writes();
    assert_eq!(writes.len(), 2, "{}", run.calls);
    assert!(
        writes[0].starts_with("label create main-red --repo o/r "),
        "{writes:?}"
    );
    assert_eq!(
        writes[1],
        format!("issue create --repo o/r --title {MACOS_TITLE} --label main-red --body-file -")
    );
    assert!(run.calls.contains(
        "api repos/o/r/actions/workflows/check.yml/runs?branch=main&event=push&status=completed&per_page=20&created=%3C2026-11-27T10:00:00Z\n"
    ));
    assert!(
        run.calls.contains("--pattern junit-macos-*"),
        "{}",
        run.calls
    );
    let body = &run.body;
    for part in [
        "[`c0ffee0`](https://github.com/o/r/commit/c0ffee0000000000000000000000000000000003)",
        "https://github.com/o/r/actions/runs/200",
        "- [macOS tests 2](https://github.com/o/r/actions/runs/200/job/2): failure\n- [macOS](https://github.com/o/r/actions/runs/200/job/3): failure\n",
        "- `cli_golden every_option_against_every_command`\n",
        "\n~~~~text\n--- macOS tests 2\nFAIL [   2.001s] cli_golden every_option_against_every_command\n",
        "thread 'every_option_against_every_command' panicked at tests/cli_golden.rs:40:5:\n",
        "[run 198](https://github.com/o/r/actions/runs/198)",
        "- #501 `feat: a thing (#501)`\n",
        "- #502 `fix: ping @someone about x (#298) (#502)`\n",
    ] {
        assert!(body.contains(part), "the body lacks {part:?}:\n{body}");
    }
    for absent in [
        "macOSX lookalike",
        "Linux build",
        "help_is_pinned",
        "The body.",
    ] {
        assert!(!body.contains(absent), "the body has {absent:?}:\n{body}");
    }
    assert!(
        body.contains("macOS runs after merge (macos-postmerge.yml), so no landing gate ran it."),
        "{body}"
    );
    assert!(
        body.contains("`langspan land` refuses every landing on main but an exact `git revert`"),
        "{body}"
    );
}

#[test]
fn the_error_lines_are_capped_fenced_and_cleaned_as_log_data() {
    let mut log =
        String::from("2026-11-27T10:01:00.0000000Z \u{1b}[31merror\u{1b}[0m: in colour\n");
    log.push_str(
        &fs::read_to_string(
            root().join("tests/fixtures/ci-main-red/api/repos_o_r_actions_jobs_2_logs"),
        )
        .unwrap(),
    );
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[("api/repos_o_r_actions_jobs_2_logs", &log)],
    );
    assert!(run.ok, "{}", run.stderr);
    let block = run
        .body
        .split("\n~~~~text\n")
        .nth(1)
        .and_then(|rest| rest.split("\n~~~~\n").next())
        .unwrap_or_else(|| panic!("no fenced log block:\n{}", run.body));
    let lines: Vec<_> = block.lines().filter(|l| !l.starts_with("--- ")).collect();
    assert_eq!(lines.len(), 15, "{block}");
    assert_eq!(lines[0], "error: in colour");
    assert!(lines.iter().all(|l| l.chars().count() <= 300), "{block}");
    assert!(lines.iter().any(|l| l.starts_with("error: xxx")), "{block}");
    assert!(!block.contains("~~~"), "{block}");
    assert!(block.contains("repeated failure 9\n") || block.ends_with("repeated failure 9"));
    assert!(!block.contains("repeated failure 10"), "{block}");
    assert!(run.body.contains("More error lines are in the job logs."));
    assert!(
        run.calls
            .contains("api repos/o/r/actions/jobs/2/logs --allow-escape-sequences\n"),
        "{}",
        run.calls
    );
}

#[test]
fn an_older_gh_without_the_escape_flag_still_reads_the_logs() {
    let log = "2026-11-27T10:01:00.0000000Z \u{1b}[31merror\u{1b}[0m: in colour\n";
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[("old-gh", ""), ("api/repos_o_r_actions_jobs_2_logs", log)],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(
        run.body
            .contains("\n~~~~text\n--- macOS tests 2\nerror: in colour\n"),
        "{}",
        run.body
    );
    assert!(!run.body.contains("Could not read the log"), "{}", run.body);
    assert!(
        !run.calls.contains("--allow-escape-sequences"),
        "{}",
        run.calls
    );
    assert_eq!(
        run.calls.matches("api --help\n").count(),
        1,
        "{}",
        run.calls
    );
}

/// The log of a macOS shard whose 453 tests all passed and whose JUnit
/// upload then timed out, as in #564. The lines are that job's recorded log
/// (from its rerun, the only attempt GitHub still serves) and the error line
/// is the one #564 quotes. `^[` in the file stands for the escape byte.
fn upload_timeout_log() -> String {
    fs::read_to_string(root().join("tests/fixtures/ci-main-red/upload-timeout.log"))
        .unwrap()
        .replace("^[", "\u{1b}")
}

/// A JUnit report in which every test passed.
const PASSING_JUNIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="ci" tests="1" failures="0" errors="0">
  <testsuite name="cli_golden" tests="1" failures="0" errors="0">
    <testcase name="help_is_pinned" classname="cli_golden" time="0.1"/>
  </testsuite>
</testsuites>
"#;

/// Run 200 at `attempt`, as GitHub lists it.
fn run_200(attempt: u32) -> String {
    format!(
        r#"{{"id": 200, "run_attempt": {attempt}, "head_sha": "c0ffee0000000000000000000000000000000003", "html_url": "https://github.com/o/r/actions/runs/200", "created_at": "2026-11-27T10:00:00Z"}}"#
    )
}

#[test]
fn a_macos_postmerge_failure_opens_the_issue_from_that_workflow_without_a_rerun() {
    let log = upload_timeout_log();
    let runs = fs::read_to_string(
        root().join("tests/fixtures/ci-main-red/api/repos_o_r_actions_workflows_check_yml_runs"),
    )
    .unwrap();
    let run = main_red_with(
        "macOS",
        "failure",
        false,
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &log),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
            (
                "api/repos_o_r_actions_workflows_macos-postmerge_yml_runs",
                &runs,
            ),
        ],
        &[
            ("WORKFLOW", "macos-postmerge.yml"),
            ("TESTED_SHA", "c0ffee0000000000000000000000000000000003"),
        ],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(
        !run.calls.contains("rerun-failed.yml"),
        "rerun-failed.yml takes only check.yml runs: {}",
        run.calls
    );
    assert!(
        run.calls
            .contains("actions/workflows/macos-postmerge.yml/runs?branch=main&status=completed"),
        "{}",
        run.calls
    );
    assert!(
        run.writes().iter().any(|w| w.starts_with("issue create")),
        "{}",
        run.calls
    );
    assert!(
        run.body
            .contains("macOS runs after merge (macos-postmerge.yml), so no landing gate ran it."),
        "{}",
        run.body
    );
}

#[test]
fn an_infrastructure_failure_with_every_test_passed_reruns_once_instead_of_opening_an_issue() {
    let log = upload_timeout_log();
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &log),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
    );
    assert!(run.ok, "{}", run.stderr);
    assert_eq!(
        run.writes(),
        ["workflow run rerun-failed.yml --repo o/r --ref main -f run_id=200"],
        "{}",
        run.calls
    );
    assert!(
        run.stdout.contains(
            "every test passed and macOS tests 2 failed on GitHub's infrastructure: `##[error]Failed to CreateArtifact: Unable to make request: ETIMEDOUT`"
        ),
        "{}",
        run.stdout
    );

    let run = main_red(
        "macOS",
        "failure",
        true,
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &log),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(run.writes().is_empty(), "{}", run.calls);
    assert!(
        run.stdout
            .starts_with("Dry run: would rerun the failed jobs of run 200 once:"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_rerun_that_fails_again_opens_the_issue_with_the_escaped_logs_error_lines() {
    let log = upload_timeout_log();
    let attempt_2 = run_200(2);
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[
            ("api/repos_o_r_actions_runs_200", &attempt_2),
            ("api/repos_o_r_actions_jobs_2_logs", &log),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
    );
    assert!(run.ok, "{}", run.stderr);
    let writes = run.writes();
    assert_eq!(writes.len(), 2, "{}", run.calls);
    assert!(writes[1].starts_with("issue create "), "{writes:?}");
    for part in [
        "Run: https://github.com/o/r/actions/runs/200 (attempt 2: its failed jobs were rerun)",
        "\n~~~~text\n--- macOS tests 2\n##[error]Failed to CreateArtifact: Unable to make request: ETIMEDOUT\n",
    ] {
        assert!(
            run.body.contains(part),
            "the body lacks {part:?}:\n{}",
            run.body
        );
    }
    assert!(!run.body.contains("Could not read the log"), "{}", run.body);
    assert!(!run.body.contains('\u{1b}'), "{}", run.body);
}

#[test]
fn a_failure_that_is_not_only_infrastructure_opens_the_issue_without_a_rerun() {
    let log = upload_timeout_log();
    let product_error = format!(
        "{log}2026-11-28T02:01:23.4000000Z ##[error]Process completed with exit code 100.\n"
    );
    let failed_test = format!(
        "{log}2026-11-28T02:01:23.4000000Z FAIL [   2.001s] cli_golden every_option_against_every_command\n"
    );
    let cases: [&[(&str, &str)]; 4] = [
        &[("api/repos_o_r_actions_jobs_2_logs", &log)],
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &product_error),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &failed_test),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
        &[
            ("api/repos_o_r_actions_jobs_2_logs.flood-stderr", "10"),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
        ],
    ];
    for (i, files) in cases.iter().enumerate() {
        let run = main_red("macOS", "failure", false, files);
        assert!(run.ok, "case {i}: {}", run.stderr);
        let writes = run.writes();
        assert_eq!(writes.len(), 2, "case {i}: {}", run.calls);
        assert!(
            writes[1].starts_with("issue create "),
            "case {i}: {writes:?}"
        );
    }

    let run = main_red(
        "macOS",
        "failure",
        false,
        &[
            ("api/repos_o_r_actions_jobs_2_logs", &log),
            ("junit-macos-1/junit.xml", PASSING_JUNIT),
            (
                "dispatch-error",
                "HTTP 403: Resource not accessible by integration\n",
            ),
        ],
    );
    assert!(run.ok, "{}", run.stderr);
    let writes = run.writes();
    assert_eq!(writes.len(), 3, "{}", run.calls);
    assert!(writes[0].starts_with("workflow run "), "{writes:?}");
    assert!(
        run.body.contains(
            "Could not request a rerun of the failed jobs: gh workflow run exited 1: HTTP 403: Resource not accessible by integration"
        ),
        "{}",
        run.body
    );
}

#[test]
fn a_red_platform_with_an_open_issue_comments_on_it() {
    let issues = open_issues(&[
        (8, "main-red: macOS checks failing on main, again"),
        (7, MACOS_TITLE),
    ]);
    let run = main_red("macOS", "cancelled", false, &[("issue-list.json", &issues)]);
    assert!(run.ok, "{}", run.stderr);
    assert_eq!(run.writes(), ["issue comment 7 --repo o/r --body-file -"]);
    assert!(run.body.contains("ended with cancelled"), "{}", run.body);
}

#[test]
fn a_green_platform_closes_its_open_issue_with_the_green_runs_link_and_no_other() {
    let issues = open_issues(&[(7, MACOS_TITLE), (9, LINUX_TITLE)]);
    let run = main_red(
        "Linux",
        "success",
        false,
        &[
            ("issue-list.json", &issues),
            (
                "issue-view.json",
                r#"{"body":"Prevented-by: #44","labels":[{"name":"main-red"}]}"#,
            ),
        ],
    );
    assert!(run.ok, "{}", run.stderr);
    let writes = run.writes();
    assert_eq!(writes.len(), 1, "{}", run.calls);
    assert!(
        writes[0].starts_with("issue close 9 --repo o/r --comment "),
        "{writes:?}"
    );
    assert!(writes[0].contains("https://github.com/o/r/actions/runs/200"));
    assert!(writes[0].contains("c0ffee0000000000000000000000000000000003"));

    let issues = open_issues(&[(7, MACOS_TITLE)]);
    let run = main_red("Linux", "success", false, &[("issue-list.json", &issues)]);
    assert!(run.ok, "{}", run.stderr);
    assert!(run.writes().is_empty(), "{}", run.calls);

    let run = main_red("macOS", "skipped", false, &[("issue-list.json", &issues)]);
    assert!(run.ok, "{}", run.stderr);
    assert!(run.writes().is_empty(), "{}", run.calls);
}

#[test]
fn a_dry_run_prints_the_issue_and_writes_nothing() {
    let run = main_red("macOS", "failure", true, &[]);
    assert!(run.ok, "{}", run.stderr);
    assert!(run.writes().is_empty(), "{}", run.calls);
    assert!(
        run.stdout.starts_with(&format!(
            "Dry run: would open \"{MACOS_TITLE}\" labelled main-red with this body:\n"
        )),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("- `cli_golden every_option_against_every_command`")
    );
    assert!(run.summary.contains("would open"), "{}", run.summary);
    assert!(
        run.summary
            .contains("cli_golden every_option_against_every_command")
    );
}

#[test]
fn a_report_says_what_it_could_not_find_rather_than_failing() {
    let runs = r#"{"workflow_runs": [{"id": 200, "head_sha": "c0ffee0000000000000000000000000000000003", "html_url": "https://github.com/o/r/actions/runs/200", "created_at": "2026-11-27T10:00:00Z"}]}"#;
    let run = main_red(
        "Linux",
        "failure",
        false,
        &[("api/repos_o_r_actions_workflows_check_yml_runs", runs)],
    );
    assert!(run.ok, "{}", run.stderr);
    assert_eq!(run.writes().len(), 2, "{}", run.calls);
    for part in [
        "- [Linux build](https://github.com/o/r/actions/runs/200/job/4): failure\n- [Linux](https://github.com/o/r/actions/runs/200/job/5): failure\n",
        "No failed test was recorded",
        "Could not read the log of Linux build",
        "No green Linux run on main among the last 20",
    ] {
        assert!(
            run.body.contains(part),
            "the body lacks {part:?}:\n{}",
            run.body
        );
    }
    assert!(!run.body.contains("macOS runs after merge"), "{}", run.body);

    let run = main_red(
        "macOS",
        "failure",
        true,
        &[(
            "download-error",
            "HTTP 403: Resource not accessible by integration\n",
        )],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(
        run.stdout.contains(
            "Could not download the JUnit reports: gh run download exited 1: HTTP 403: Resource not accessible by integration"
        ),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("No failed test was recorded"));

    let out = support::gate_checks_command("ci-main-red")
        .env("PLATFORM", "macOS")
        .env("RESULT", "failure")
        .env("RUN_ID", "200; rm -rf /")
        .env("REPO", "o/r")
        .env("SERVER_URL", "https://github.com")
        .env("DRY_RUN", "true")
        .env("GH_STUB_LOG", "/nonexistent/calls")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("RUN_ID"), "{stderr}");
}

/// 64 MiB: twice the log cap and four times the cap on other output.
const FLOOD: &str = "67108864";

#[test]
fn a_log_over_its_cap_is_read_to_the_cap_and_its_download_stopped() {
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[("api/repos_o_r_actions_jobs_2_logs.flood", FLOOD)],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(
        run.body
            .contains("\n~~~~text\n--- macOS tests 2\nFAIL [   2.001s] cli_golden"),
        "{}",
        run.body
    );
    assert!(!run.body.contains("Could not read the log"), "{}", run.body);
    assert_eq!(run.finished, "", "the log download ran to its end");
}

#[test]
fn other_gh_output_over_its_cap_is_refused_and_its_call_stopped() {
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[("api/repos_o_r_actions_runs_200_jobs.flood", FLOOD)],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(
        run.body.contains(
            "Could not list the jobs: gh api printed more than 16777216 bytes; stopped it"
        ),
        "{}",
        run.body
    );
    assert_eq!(run.finished, "", "the jobs download ran to its end");
}

#[test]
fn a_flood_on_stderr_is_drained_and_its_first_line_reported() {
    let run = main_red(
        "macOS",
        "failure",
        false,
        &[("api/repos_o_r_actions_jobs_2_logs.flood-stderr", FLOOD)],
    );
    assert!(run.ok, "{}", run.stderr);
    assert!(
        run.body
            .contains("Could not read the log of macOS tests 2: noise line"),
        "{}",
        run.body
    );
}

fn advisory_ignores(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let out = support::gate_checks_command("advisory-ignores")
        .args(args)
        .arg(dir)
        .output()
        .expect("gate-checks runs advisory-ignores");
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// A new directory holding a deny.toml whose advisory ignores are `entries`.
fn deny_toml(entries: &str) -> PathBuf {
    let dir = temp_dir("advisories");
    let text = format!(
        "[advisories]\nyanked = \"deny\"\nignore = [\n{entries}]\n\n[licenses]\nallow = []\n"
    );
    fs::write(dir.join("deny.toml"), text).unwrap();
    dir
}

#[test]
fn cargo_audit_takes_its_ignores_from_deny_toml() {
    let (ok, stdout, stderr) = advisory_ignores(root(), &["--audit-flags"]);
    assert!(ok, "{stderr}");
    let deny = read("deny.toml");
    let mut flags = 0;
    for line in stdout.lines() {
        let id = line
            .strip_prefix("--ignore ")
            .unwrap_or_else(|| panic!("not a cargo-audit flag: {line}"));
        assert!(
            deny.contains(&format!("id = \"{id}\"")),
            "{id} is not in deny.toml"
        );
        flags += 1;
    }
    assert_eq!(flags, deny.matches("{ id = \"RUSTSEC-").count(), "{stdout}");
    let check = read("scripts/check.sh");
    for line in [
        "cargo deny --locked check\n",
        "audit_flags=$(gate_checks advisory-ignores --audit-flags)\n",
        "cargo audit --deny warnings $audit_flags\n",
    ] {
        assert!(check.contains(line), "check.sh lacks {line}");
    }
    assert!(
        !root().join(".cargo/audit.toml").exists(),
        "cargo-audit's ignores come from deny.toml alone"
    );
}

/// The advisory dry run (issue #312): a manual run of check.yml with
/// `advisory_dry_run` audits a lockfile holding a known advisory after the
/// real one, so the `Linux` job fails on it and nightly-report files under
/// a title of its own. Read from the files: what it verifies is the
/// workflow's and check.sh's text; the dispatched run is the evidence
/// (docs/evidence/ci/advisories.md).
#[test]
fn an_advisory_dry_run_fails_linux_on_a_known_advisory_and_reports_apart() {
    let text = workflow("check.yml");
    assert!(
        text.contains(concat!(
            "      advisory_dry_run:\n",
            "        description: Audit a lockfile with a known advisory, so Linux fails and nightly-report runs\n",
            "        type: boolean\n",
            "        default: false\n",
        )),
        "check.yml lacks the advisory_dry_run input"
    );
    let setting = "LANGSPAN_ADVISORY_DRY_RUN: ${{ inputs.advisory_dry_run && '1' || '' }}\n";
    assert_eq!(text.matches("LANGSPAN_ADVISORY_DRY_RUN").count(), 1);
    assert!(job(&text, "linux").contains(&format!("          {setting}")));

    let check = read("scripts/check.sh");
    let real = "  cargo audit --deny warnings $audit_flags\n";
    let dry = concat!(
        "  if [ \"${LANGSPAN_ADVISORY_DRY_RUN:-}\" = 1 ]; then\n",
        "    # shellcheck disable=SC2086 # each flag and id is one word\n",
        "    cargo audit --deny warnings $audit_flags --file tests/fixtures/advisory-dry-run/known-advisory.lock\n",
        "  fi\n",
    );
    let (at_real, at_dry) = (check.find(real), check.find(dry));
    assert!(
        matches!((at_real, at_dry), (Some(r), Some(d)) if r < d),
        "check.sh audits the fixture after the real lockfile"
    );

    // Not named Cargo.lock, so no tool reads it as this repository's.
    let fixture = read("tests/fixtures/advisory-dry-run/known-advisory.lock");
    assert!(
        fixture.contains("name = \"smallvec\"\nversion = \"1.6.0\"\n"),
        "{fixture}"
    );
    assert!(!read("deny.toml").contains("RUSTSEC-2021-0003"));

    let report = job(&text, "nightly-report");
    for line in [
        "    if: (github.event_name == 'schedule' || inputs.advisory_dry_run) && failure()\n",
        "          TITLE: Nightly Rust checks on main failed\n",
        "          DRY_RUN: ${{ inputs.advisory_dry_run == true }}\n",
        "          DRY_RUN_TITLE: Advisory dry run of the nightly report\n",
        "            TITLE=$DRY_RUN_TITLE\n",
        "export TITLE\n",
    ] {
        assert!(report.contains(line), "nightly-report lacks {line}");
    }
    assert!(!report.contains("actions/checkout"));
}

#[test]
fn an_advisory_ignore_needs_a_reason_and_a_review_date_still_ahead() {
    let good = concat!(
        "  { id = \"RUSTSEC-2026-0001\", reason = \"No fix upstream. Review by 2999-01-31.\" },\n",
        "  # A comment between entries.\n",
        "  { id = \"RUSTSEC-2026-0002\", reason = \"Only in a build tool. Review by 2999-06-30.\" },\n",
    );
    let dir = deny_toml(good);
    let (ok, stdout, stderr) = advisory_ignores(&dir, &["--audit-flags"]);
    assert!(ok, "{stderr}");
    assert_eq!(
        stdout,
        "--ignore RUSTSEC-2026-0001\n--ignore RUSTSEC-2026-0002\n"
    );
    let (ok, stdout, stderr) = advisory_ignores(&dir, &[]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("2 advisory ignores in deny.toml"),
        "{stdout}"
    );
    let _ = fs::remove_dir_all(&dir);

    for (entry, expected) in [
        (
            "  { id = \"RUSTSEC-2026-0003\", reason = \"No fix upstream.\" },",
            "RUSTSEC-2026-0003 has no review date",
        ),
        (
            "  { id = \"RUSTSEC-2026-0004\", reason = \"Review by 2001-02-03.\" },",
            "RUSTSEC-2026-0004 was due for review on 2001-02-03",
        ),
        (
            "  { id = \"RUSTSEC-2026-0005\", reason = \"\" },",
            "RUSTSEC-2026-0005 has no reason",
        ),
        (
            "  { id = \"RUSTSEC-2026-0006\" },",
            "can't read this ignore",
        ),
        ("  \"RUSTSEC-2026-0008\",", "can't read this ignore"),
        (
            concat!(
                "  { id = \"RUSTSEC-2026-0007\", reason = \"Review by 2999-01-01.\" },\n",
                "  { id = \"RUSTSEC-2026-0007\", reason = \"Review by 2999-01-01.\" },",
            ),
            "RUSTSEC-2026-0007 is listed twice",
        ),
    ] {
        let dir = deny_toml(&format!("{entry}\n"));
        for args in [&[][..], &["--audit-flags"][..]] {
            let (ok, stdout, stderr) = advisory_ignores(&dir, args);
            assert!(!ok, "{entry} passed: {stdout}");
            assert_eq!(stdout, "", "a failed check prints no flags");
            assert!(stderr.contains(expected), "{entry}: {stderr}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn cargo_audit_may_not_keep_an_ignore_list_of_its_own() {
    let dir = deny_toml("  { id = \"RUSTSEC-2026-0001\", reason = \"Review by 2999-01-31.\" },\n");
    fs::create_dir_all(dir.join(".cargo")).unwrap();
    fs::write(
        dir.join(".cargo/audit.toml"),
        "[advisories]\nignore = [\"RUSTSEC-2026-0009\"]\n",
    )
    .unwrap();
    let (ok, _, stderr) = advisory_ignores(&dir, &[]);
    let _ = fs::remove_dir_all(&dir);
    assert!(!ok);
    assert!(
        stderr.contains(".cargo/audit.toml lists advisories to ignore"),
        "{stderr}"
    );
}

#[test]
fn check_sh_denies_doc_warnings_and_ends_each_lane_with_no_process_left() {
    let check = read("scripts/check.sh");
    assert!(
        check.contains("RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --locked\n"),
        "{check}"
    );
    assert!(check.contains("  leftovers\n  echo \"check.sh: fast lane done"));
    assert!(check.contains(
        "  LANGSPAN_TEST_SHARD=${partition#time:} sh \"$policy_scripts/test-foreign-home.sh\"\n  if [ \"${LANGSPAN_CHECK_SKIP_LEFTOVERS:-}\" != true ]; then\n    leftovers\n  fi\n  exit 0\n"
    ));
    assert!(check.trim_end().ends_with("\nleftovers"), "{check}");
}

fn sweep(dir: &Path, script: &str) -> (bool, String) {
    let check = read("scripts/check.sh");
    let start = check
        .find("\nleftovers() {\n")
        .expect("check.sh defines leftovers");
    let body = &check[start..];
    let function = &body[..body.find("\n}\n").expect("leftovers ends") + 3];
    let out = Command::new("sh")
        .arg("-c")
        .arg(format!("{function}{script}"))
        .current_dir(dir)
        .env("PWD", dir)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8(out.stderr).unwrap())
}

fn leftovers(dir: &Path) -> (bool, String) {
    sweep(dir, "leftovers")
}

fn start_waiting_on_stdin_naming_target_coordinator(
    dir: &Path,
    script: &str,
) -> std::process::Child {
    Command::new("sh")
        .args(["-c", script])
        .arg(dir.join("target/debug/langspan"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn check_sh_fails_while_a_process_a_check_started_outlives_it() {
    let dir = temp_dir("leftovers");
    fs::create_dir_all(dir.join("target/debug")).unwrap();
    assert_eq!(leftovers(&dir), (true, String::new()));

    let mut exited_starter_of_orphan = start_waiting_on_stdin_naming_target_coordinator(
        &dir,
        "exec 3<&0; sh -c 'read line' \"$0\" <&3 3<&- & echo $!",
    );
    let orphan_input_held_open = exited_starter_of_orphan.stdin.take();
    let mut pid = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(exited_starter_of_orphan.stdout.take().unwrap()),
        &mut pid,
    )
    .unwrap();
    exited_starter_of_orphan.wait().unwrap();
    assert!(
        Command::new("kill")
            .args(["-0", pid.trim()])
            .status()
            .unwrap()
            .success(),
        "the fixture's orphan {} exited before the sweep, so the sweep proves nothing",
        pid.trim()
    );
    let (ok, stderr) = leftovers(&dir);
    drop(orphan_input_held_open);
    assert!(!ok, "an orphaned leftover passed: {stderr}");
    assert!(stderr.contains(pid.trim()), "{stderr}");
    assert!(stderr.contains("target/debug/langspan"), "{stderr}");
    assert!(stderr.contains("stop them with kill PID"), "{stderr}");
    assert_eq!(leftovers(&dir), (true, String::new()));

    let (ok, stderr) = sweep(
        &dir,
        "sh -c 'while :; do sleep 1; done' \"$PWD/target/debug/langspan\" >/dev/null 2>&1 &
kid=$!
leftovers; status=$?
kill $kid
echo \"kid $kid\" >&2
exit $status",
    );
    assert!(
        !ok,
        "a leftover the check's own shell started passed: {stderr}"
    );
    let kid = stderr.lines().last().unwrap().trim_start_matches("kid ");
    assert!(stderr.contains(&format!("{kid} sh -c")), "{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_sh_ignores_a_process_it_did_not_start_that_names_the_target_directory() {
    let dir = temp_dir("leftovers-unrelated");
    fs::create_dir_all(dir.join("target/debug")).unwrap();
    let mut peer_shell_running_du_like_command =
        start_waiting_on_stdin_naming_target_coordinator(&dir, "sh -c 'read line' \"$0\" 0<&0; :");
    let (ok, stderr) = leftovers(&dir);
    drop(peer_shell_running_du_like_command.stdin.take());
    let _ = peer_shell_running_du_like_command.wait();
    assert_eq!((ok, stderr.as_str()), (true, ""));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ci_installs_the_runners_the_real_tool_tests_need_and_requires_them() {
    let text = workflow("check.yml");
    assert!(
        text.contains("\n  LANGSPAN_REQUIRE_TOOLS: \"1\"\n"),
        "check.yml lets tests/auto_checks.rs skip a missing runner"
    );
    for id in ["linux-tests", "macos-tests"] {
        let job = job(&text, id);
        for line in [
            "uses: actions/setup-go@",
            "cache: false",
            "python3 -m venv \"$RUNNER_TEMP/pytest\"",
            "-m pip install --disable-pip-version-check pytest==",
            "-m pytest --version",
            "tmux -V",
        ] {
            assert!(job.contains(line), "the {id} job lacks {line}");
        }
    }
    assert!(
        job(&text, "linux-tests").contains("apt-get install -y --no-install-recommends tmux"),
        "linux-tests does not install tmux"
    );
    assert!(
        job(&text, "macos-tests").contains("brew install tmux"),
        "macos-tests does not install tmux"
    );
}

#[test]
fn coverage_runs_nightly_reports_a_drop_and_is_not_a_required_check() {
    let text = workflow("coverage.yml");
    assert!(text.contains("\n  schedule:\n"), "{text}");
    assert!(text.contains("\n  push:\n    branches: [main]\n"), "{text}");
    assert!(
        text.contains("cancel-in-progress: ${{ github.event_name == 'pull_request' }}"),
        "a run on main is never cancelled"
    );
    assert!(
        !text.contains("merge_group"),
        "coverage is no merge-queue gate"
    );
    let coverage = job(&text, "coverage");
    for line in [
        "install-ci-tools.sh \"$HOME/.cache/langspan-ci-tools\" cargo-nextest cargo-llvm-cov",
        "rustup component add llvm-tools",
        "run: bash scripts/coverage.sh target/coverage",
        "cat target/coverage/report.md >> \"$GITHUB_STEP_SUMMARY\"",
    ] {
        assert!(coverage.contains(line), "the coverage job lacks {line}");
    }
    let report = job(&text, "nightly-report");
    assert!(report.contains("if: github.event_name == 'schedule' && failure()"));
    assert!(report.contains("TITLE: Nightly Rust checks on main failed"));
    assert!(
        job(&workflow("check.yml"), "nightly-report")
            .contains("TITLE: Nightly Rust checks on main failed")
    );
    let script = read("scripts/coverage.sh");
    for line in [
        "export LLVM_PROFILE_FILE_NAME='langspan-%c%16m.profraw'",
        "eval \"$(cargo llvm-cov show-env --sh)\"",
        "cargo nextest run --workspace --locked || status=$?",
        "export_lcov production.lcov test\n",
        "export_lcov all.lcov test lib bin proc-macro\n",
        "bash scripts/gate-checks.sh coverage-report --prepare . \"$out\"\n",
    ] {
        assert!(script.contains(line), "coverage.sh lacks {line}");
    }
}

#[test]
fn the_nightly_ledger_reads_only_and_never_gates() {
    let text = workflow("ledger-nightly.yml");
    let on = text
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\npermissions:").next())
        .expect("ledger-nightly.yml has a top-level `on:` block");
    assert_eq!(
        on.lines()
            .filter(|line| !line.starts_with("    "))
            .collect::<Vec<_>>(),
        vec!["  schedule:", "  workflow_dispatch:"],
        "the ledger runs on a schedule or by hand, never as a check"
    );
    assert!(text.contains("\npermissions: {}\n"));
    let ledger = job(&text, "ledger");
    assert!(
        !ledger.contains(": write"),
        "the ledger writes nothing:\n{ledger}"
    );
    for part in [
        "      actions: read\n",
        "      contents: read\n",
        "      issues: read\n",
        "ref: main\n",
        "fetch-depth: 0\n",
        "run: cargo build --locked --bin langspan\n",
        "label:main-red,trunk-red created:>=$since",
        "--json number,state,createdAt,labels",
    ] {
        assert!(ledger.contains(part), "ledger lacks {part}");
    }
    assert!(
        ledger.contains("target/debug/langspan report ledger --since \"$SINCE\" --rev HEAD"),
        "{ledger}"
    );
    assert!(ledger.ends_with("retention-days: 90"), "{ledger}");
}

#[test]
fn nightly_dst_shards_every_simulation_and_checks_the_landing_model() {
    let text = workflow("dst-nightly.yml");
    let on = text
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\npermissions:").next())
        .expect("dst-nightly.yml has a top-level `on:` block");
    assert!(
        on.contains("  schedule:\n    - cron: \"41 4 * * *\"\n"),
        "{on}"
    );
    assert!(on.contains("  workflow_dispatch:\n"), "{on}");
    let paths = on
        .split("  pull_request:\n    paths:\n")
        .nth(1)
        .expect("the pull request trigger is path-filtered");
    for path in [
        "crates/langspan-models/**",
        "src/checks/landing/**",
        "src/checks/landing.rs",
    ] {
        assert!(paths.contains(&format!("      - {path}\n")), "{paths}");
    }
    assert!(
        !on.contains("merge_group") && !on.contains("  push:"),
        "{on}"
    );
    assert!(text.contains("\npermissions: {}\n"));

    let build = job(&text, "build");
    assert!(
        build.contains("if: github.event_name != 'pull_request'\n"),
        "{build}"
    );
    assert!(
        build.contains("cargo nextest archive --locked -p langspan --lib --archive-file"),
        "{build}"
    );
    assert!(
        !build.contains("actions/cache/save@"),
        "only check.yml saves the build cache"
    );

    let sims = job(&text, "sims");
    assert!(sims.contains("needs: [build]\n"), "{sims}");
    assert!(
        sims.contains("        shard: [1, 2, 3, 4, 5, 6]\n"),
        "{sims}"
    );
    for part in [
        "SEEDS: ${{ inputs.seeds || '100000' }}\n",
        "SHARDS: ${{ strategy.job-total }}\n",
        "[[ \"$SEEDS\" =~ ^[1-9][0-9]{0,8}$ ]]",
        "LANGSPAN_DST_SEED_START=$start LANGSPAN_DST_SEEDS=$count \\\n",
        "--profile dst\n",
    ] {
        assert!(sims.contains(part), "sims lacks {part}");
    }
    assert!(
        !sims.contains("NEXTEST_RETRIES"),
        "a failing seed must not retry"
    );

    let models = job(&text, "models");
    assert!(
        models.contains("cargo nextest run --locked -p langspan-models"),
        "{models}"
    );
    assert!(
        models.contains(
            "LANGSPAN_MODEL_LANDERS: ${{ github.event_name == 'pull_request' && '2' || '3' }}\n"
        ),
        "{models}"
    );

    let report = job(&text, "nightly-report");
    assert!(
        report.contains("needs: [build, sims, models]\n"),
        "{report}"
    );
    assert!(
        report.contains("if: github.event_name == 'schedule' && failure()\n"),
        "{report}"
    );
    assert!(!report.contains("actions/checkout"), "{report}");
    assert!(report.contains("      issues: write\n"), "{report}");

    let config = read(".config/nextest.toml");
    let dst = profile(&config, "dst");
    assert!(dst.contains("inherits = \"ci\""), "{dst}");
    assert!(
        dst.contains("default-filter = \"package(=langspan) & kind(lib) & test(/(^|::)(owner_)?sim_tests::/)\""),
        "{dst}"
    );
    for (path, test) in [
        (
            "src/store/sim_tests.rs",
            "fn the_store_refuses_a_pre_floor_or_unfinished_writer_without_writing()",
        ),
        (
            "src/store/sim_tests.rs",
            "fn a_crash_midway_through_store_init_never_loses_or_lowers_anything()",
        ),
        (
            "src/daemon/unix/owner_sim_tests.rs",
            "fn owner_steps_never_block_on_probes_and_stop_for_the_logged_reason()",
        ),
        (
            "src/daemon/liveness_worker/sim_tests.rs",
            "fn slow_probe_never_stalls_owner_and_stale_batch_never_wins()",
        ),
    ] {
        let source = read(path);
        assert!(
            source.contains(test) && source.contains("run_dst_seeds("),
            "{path} lacks {test}"
        );
    }
}

#[test]
fn fuzzing_runs_nightly_only_and_files_one_bug_issue_with_the_crash_artifact() {
    let text = workflow("fuzz.yml");
    assert!(
        text.contains("\non:\n  schedule:\n    - cron: \"17 5 * * *\"\n  workflow_dispatch:\n"),
        "{text}"
    );
    for trigger in ["pull_request", "merge_group", "push:"] {
        assert!(!text.contains(trigger), "fuzz.yml still names {trigger}");
    }
    assert!(
        job(&text, "fuzz").contains(
            "    outputs:\n      artifact-url: ${{ steps.crashes.outputs.artifact-url }}\n"
        )
    );
    let report = job(&text, "nightly-report");
    for line in [
        "if: github.event_name == 'schedule' && failure()",
        "TITLE: Nightly fuzz run on main failed",
        "ARTIFACT_URL: ${{ needs.fuzz.outputs.artifact-url }}",
        "gh issue list --state open --label bug --search \"\\\"$TITLE\\\" in:title\"",
        "gh issue comment \"$number\" --body \"$body\"",
        "gh issue create --title \"$TITLE\" --label bug --body \"$body\"",
    ] {
        assert!(report.contains(line), "nightly-report lacks {line}");
    }
}

/// One measured file: its production lines, how many of them integration
/// tests cover, and how many more only in-file unit tests cover.
struct Measured(&'static str, usize, usize, usize);

/// A checkout under `dir` with a coverage baseline of `baseline` rows, and
/// the two exports scripts/coverage.sh writes, for `files`.
fn coverage_fixture(dir: &Path, files: &[Measured], baseline: &str) -> PathBuf {
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(
        dir.join("scripts/coverage-baseline.tsv"),
        format!("# A comment.\n{baseline}"),
    )
    .unwrap();
    let out = dir.join("target/coverage");
    fs::create_dir_all(&out).unwrap();
    let (mut production, mut all) = (String::new(), String::new());
    for Measured(path, lines, covered, unit_only) in files {
        let source = dir.join(path);
        production += &format!("SF:{}\n", source.display());
        all += &format!("SF:{}\n", source.display());
        for line in 1..=*lines {
            let integration = usize::from(line <= *covered);
            let unit = usize::from(line <= covered + unit_only);
            production += &format!("DA:{line},{integration}\n");
            all += &format!("DA:{line},{}\n", integration.max(unit));
        }
        all += &format!("DA:{},1\n", lines + 1);
        production += &format!("LF:{lines}\nLH:{covered}\nend_of_record\n");
        all += "end_of_record\n";
    }
    let extra = format!(
        "SF:{}\nDA:1,0\nend_of_record\nSF:/rustc/abc/library/core/src/lib.rs\nDA:1,0\nend_of_record\n",
        dir.join("tests/support/mod.rs").display()
    );
    fs::write(out.join("production.lcov"), format!("{production}{extra}")).unwrap();
    fs::write(out.join("all.lcov"), format!("{all}{extra}")).unwrap();
    let (ok, stdout, stderr) = coverage_report(dir, &out, &["--prepare"]);
    assert!(ok, "{stdout}{stderr}");
    out
}

/// Runs `gate-checks coverage-report`; returns (success, stdout, stderr).
fn coverage_report(dir: &Path, out: &Path, args: &[&str]) -> (bool, String, String) {
    let run = support::gate_checks_command("coverage-report")
        .args(args)
        .arg(dir)
        .arg(out)
        .output()
        .expect("run gate-checks coverage-report");
    (
        run.status.success(),
        String::from_utf8(run.stdout).unwrap(),
        String::from_utf8(run.stderr).unwrap(),
    )
}

/// The files `eleven` measures between the first and the eleventh.
const MIDDLE: [&str; 9] = [
    "src/f01.rs",
    "src/f02.rs",
    "src/f03.rs",
    "src/f04.rs",
    "crates/langspan-core/src/f05.rs",
    "src/f06.rs",
    "src/f07.rs",
    "src/f08.rs",
    "src/daemon/f09.rs",
];

/// Eleven files, src/f00.rs the largest; each 95% covered.
fn eleven(first: Measured, eleventh: Measured) -> Vec<Measured> {
    let mut files = vec![first];
    files.extend(MIDDLE.iter().map(|name| Measured(name, 200, 190, 0)));
    files.push(eleventh);
    files
}

/// A 95.0 row for each of `eleven`'s files, src/f00.rs at `first`.
fn rows(first: &str) -> String {
    let mut rows = format!("src/f00.rs\t{first}\n");
    for name in MIDDLE.iter().chain(&["src/f10.rs"]) {
        rows += &format!("{name}\t95.0\n");
    }
    rows
}

#[test]
fn coverage_holds_when_the_total_and_every_row_hold() {
    let dir = temp_dir("coverage-holds");
    let mut files = eleven(
        Measured("src/f00.rs", 400, 372, 8),
        Measured("src/f10.rs", 100, 93, 0),
    );
    files.push(Measured("src/small.rs", 99, 50, 0));
    let out = coverage_fixture(&dir, &files, &rows("95.0"));
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &[]);
    assert!(ok, "{stdout}{stderr}");
    assert!(
        stdout.contains("Production lines covered: 93.1% (2233 of 2399); the floor is 90%."),
        "{stdout}"
    );
    assert!(
        stdout.contains("| File | Lines | Covered | % | Baseline |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `src/f00.rs` | 400 | 380 | 95.0 | 95.0 |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `src/f10.rs` | 100 | 93 | 93.0 | 95.0 |"),
        "{stdout}"
    );
    assert!(
        stdout.contains("| `src/small.rs` | 99 | 50 | 50.5 | none |"),
        "{stdout}"
    );
    assert!(!stdout.contains("tests/support"), "{stdout}");
    assert!(!stdout.contains("/rustc/"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn coverage_fails_under_the_total_floor_or_two_points_under_any_row() {
    let dir = temp_dir("coverage-drops");
    let files = eleven(
        Measured("src/f00.rs", 1000, 929, 0),
        Measured("src/f10.rs", 100, 92, 0),
    );
    let out = coverage_fixture(&dir, &files, &rows("95.0"));
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &[]);
    assert!(!ok, "{stdout}");
    for (file, now) in [("src/f00.rs", "92.9"), ("src/f10.rs", "92.0")] {
        let message = format!(
            "`{file}` covers {now}% of its production lines, more than 2 points under its baseline of 95.0%"
        );
        assert!(stdout.contains(&message), "{stdout}");
        assert!(stderr.contains(&message), "{stderr}");
    }
    let _ = fs::remove_dir_all(&dir);

    let dir = temp_dir("coverage-two-points");
    let files = eleven(
        Measured("src/f00.rs", 1000, 930, 0),
        Measured("src/f10.rs", 100, 93, 0),
    );
    let out = coverage_fixture(&dir, &files, &rows("95.0"));
    let (ok, stdout, _) = coverage_report(&dir, &out, &[]);
    assert!(ok, "{stdout}");
    let _ = fs::remove_dir_all(&dir);

    let dir = temp_dir("coverage-total");
    let files = eleven(
        Measured("src/f00.rs", 4000, 3200, 0),
        Measured("src/f10.rs", 100, 95, 0),
    );
    let out = coverage_fixture(&dir, &files, &rows("80.0"));
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &[]);
    assert!(!ok, "{stdout}");
    let message = "the total, 84.8% of production lines, is under the 90% floor";
    assert!(stderr.contains(message), "{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// Runs the `run:` block of coverage.yml's nightly-report step with bash, as
/// GitHub runs it, against a stand-in gh first on PATH. `open` is what the
/// step's `gh issue list --jq` prints: the open issue's number, or nothing.
/// Returns each gh call, one argument per line inside brackets. A process
/// test: what it verifies is the workflow's own shell driving gh, so the
/// failure path is shown without a coverage drop on main or a GitHub call.
fn nightly_coverage_report(open: &str) -> String {
    let report = job(&workflow("coverage.yml"), "nightly-report");
    let env: Vec<&str> = report
        .lines()
        .skip_while(|line| *line != "        env:")
        .skip(1)
        .take_while(|line| line.starts_with("          "))
        .collect();
    let keys: Vec<&str> = env
        .iter()
        .filter_map(|line| line.trim().split(':').next())
        .collect();
    assert_eq!(
        keys,
        ["GH_TOKEN", "GH_REPO", "TITLE", "RUN_URL", "SHA"],
        "nightly-report's step env changed; set the new value in this test"
    );
    let title = env
        .iter()
        .find_map(|line| line.trim().strip_prefix("TITLE: "))
        .unwrap();
    let script: String = report
        .lines()
        .skip_while(|line| *line != "        run: |")
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| format!("{}\n", line.get(10..).unwrap_or("")))
        .collect();
    assert!(script.contains("gh issue"), "{script}");

    let dir = temp_dir("coverage-nightly-report");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    support::write_executable(
        bin.join("gh"),
        "#!/usr/bin/env bash\nset -euo pipefail\n\
         { echo call; for a in \"$@\"; do printf '[%s]\\n' \"$a\"; done; } >>\"$GH_STUB_LOG\"\n\
         if [ \"$1 $2\" = \"issue list\" ]; then printf '%s' \"$GH_STUB_OPEN\"; fi\n",
    );
    fs::write(dir.join("step.sh"), script).unwrap();
    let log = dir.join("calls");
    let out = Command::new("bash")
        .args(["--noprofile", "--norc", "-eo", "pipefail"])
        .arg(dir.join("step.sh"))
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("GH_STUB_LOG", &log)
        .env("GH_STUB_OPEN", open)
        .env_remove("GH_TOKEN")
        .env("GH_REPO", "o/r")
        .env("TITLE", title)
        .env("RUN_URL", "https://github.com/o/r/actions/runs/200")
        .env("SHA", "abc123")
        .output()
        .expect("bash runs the nightly-report step");
    let calls = fs::read_to_string(&log).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}{calls}",
        String::from_utf8_lossy(&out.stderr)
    );
    calls
}

#[test]
fn a_nightly_coverage_drop_opens_the_nightly_issue_or_comments_on_it() {
    let dir = temp_dir("coverage-nightly-drop");
    let files = eleven(
        Measured("src/f00.rs", 4000, 3200, 0),
        Measured("src/f10.rs", 100, 95, 0),
    );
    let out = coverage_fixture(&dir, &files, &rows("80.0"));
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &[]);
    let _ = fs::remove_dir_all(&dir);
    assert!(!ok, "{stdout}");
    assert!(stderr.contains("is under the 90% floor"), "{stderr}");
    assert!(read("scripts/coverage.sh").ends_with("exit \"$report\"\n"));
    let report = job(&workflow("coverage.yml"), "nightly-report");
    assert!(report.contains("    needs: [coverage]\n"));
    assert!(report.contains("    if: github.event_name == 'schedule' && failure()\n"));

    let title = "Nightly Rust checks on main failed";
    let list = format!(
        "call\n[issue]\n[list]\n[--state]\n[open]\n[--search]\n[\"{title}\" in:title]\n\
         [--json]\n[number,title]\n[--jq]\n[map(select(.title == env.TITLE)) | .[0].number // empty]\n"
    );
    let body = "[The nightly coverage run failed on main at abc123: coverage fell under \
                the floor, or a test failed.\n\nRun: https://github.com/o/r/actions/runs/200\n\n\
                The run summary has the per-file table and names what fell. Fix it the same \
                day; a deliberate drop lowers that file's baseline row in a pull request that \
                says why (docs/development-process.md#coverage).]\n";

    assert_eq!(
        nightly_coverage_report(""),
        format!("{list}call\n[issue]\n[create]\n[--title]\n[{title}]\n[--body]\n{body}")
    );
    assert_eq!(
        nightly_coverage_report("17"),
        format!("{list}call\n[issue]\n[comment]\n[17]\n[--body]\n{body}")
    );
}

#[test]
fn coverage_fails_for_a_row_without_its_file_or_a_large_file_without_a_row() {
    let dir = temp_dir("coverage-moved");
    let mut files = eleven(
        Measured("src/f00.rs", 400, 380, 0),
        Measured("src/f10.rs", 100, 95, 0),
    );
    files.push(Measured("src/f05/part.rs", 100, 95, 0));
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/tests_only.rs"), "#[cfg(test)]\nmod t {}\n").unwrap();
    let baseline = rows("95.0") + "src/f05.rs\t95.0\nsrc/tests_only.rs\t90.0\n";
    let out = coverage_fixture(&dir, &files, &baseline);
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &[]);
    assert!(!ok, "{stdout}");
    for message in [
        "`src/f05.rs` has a baseline row but no longer exists; move its row to the files its lines went to",
        "`src/tests_only.rs` has a baseline row but no production lines measured; remove the row",
        "`src/f05/part.rs` has 100 production lines and no baseline row; add one",
    ] {
        assert!(stdout.contains(message), "{stdout}");
        assert!(stderr.contains(message), "{stderr}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn coverage_fails_for_a_row_whose_record_keeps_no_production_lines() {
    let dir = temp_dir("coverage-emptied");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/tests_only.rs"), "#[cfg(test)]\nmod t {}\n").unwrap();
    let mut files = eleven(
        Measured("src/f00.rs", 400, 380, 0),
        Measured("src/f10.rs", 100, 95, 0),
    );
    files.push(Measured("src/tests_only.rs", 2, 2, 0));
    let baseline = rows("95.0") + "src/tests_only.rs\t90.0\n";
    let out = coverage_fixture(&dir, &files, &baseline);
    let prepared = fs::read_to_string(out.join("production.lcov")).unwrap();
    assert!(
        kept_lines(&prepared, "src/tests_only.rs").is_empty(),
        "{prepared}"
    );
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &[]);
    assert!(!ok, "{stdout}");
    let message =
        "`src/tests_only.rs` has a baseline row but no production lines measured; remove the row";
    assert!(stdout.contains(message), "{stdout}");
    assert!(stderr.contains(message), "{stderr}");
    assert!(!stdout.contains("| `src/tests_only.rs` |"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);

    let dir = temp_dir("coverage-all-emptied");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/tests_only.rs"), "#[cfg(test)]\nmod t {}\n").unwrap();
    let files = [Measured("src/tests_only.rs", 2, 2, 0)];
    let out = coverage_fixture(&dir, &files, "");
    for args in [&[][..], &["--write-baseline"]] {
        let (ok, stdout, stderr) = coverage_report(&dir, &out, args);
        assert!(!ok, "{args:?}: {stdout}");
        assert!(stderr.contains("no production lines"), "{args:?}: {stderr}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn writing_the_coverage_baseline_records_one_row_per_file() {
    let dir = temp_dir("coverage-write");
    let mut files = eleven(
        Measured("src/f00.rs", 400, 390, 0),
        Measured("src/f10.rs", 100, 95, 0),
    );
    files.push(Measured("src/small.rs", 99, 50, 0));
    let out = coverage_fixture(&dir, &files, "src/gone.rs\t99.0\n");
    let (ok, stdout, stderr) = coverage_report(&dir, &out, &["--write-baseline"]);
    assert!(ok, "{stdout}{stderr}");
    let written = fs::read_to_string(dir.join("scripts/coverage-baseline.tsv")).unwrap();
    let rows: Vec<&str> = written.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(rows.len(), 11, "{written}");
    assert_eq!(rows[0], "crates/langspan-core/src/f05.rs\t95.0");
    assert!(rows.contains(&"src/f00.rs\t97.5"), "{written}");
    assert!(!written.contains("gone.rs"), "{written}");
    assert!(!written.contains("small.rs"), "{written}");
    let (ok, stdout, _) = coverage_report(&dir, &out, &[]);
    assert!(ok, "{stdout}");
    assert!(!stdout.contains("no baseline row"), "{stdout}");

    let elsewhere = temp_dir("coverage-elsewhere");
    let artifact = elsewhere.join("target/coverage");
    fs::create_dir_all(&artifact).unwrap();
    fs::create_dir_all(elsewhere.join("scripts")).unwrap();
    fs::write(
        elsewhere.join("scripts/coverage-baseline.tsv"),
        "# A comment.\n",
    )
    .unwrap();
    for name in ["production.lcov", "all.lcov"] {
        let text = fs::read_to_string(out.join(name)).unwrap();
        assert!(!text.contains(&*dir.to_string_lossy()), "{text}");
        fs::write(artifact.join(name), text).unwrap();
    }
    let (ok, stdout, stderr) = coverage_report(&elsewhere, &artifact, &["--write-baseline"]);
    assert!(ok, "{stdout}{stderr}");
    let moved = fs::read_to_string(elsewhere.join("scripts/coverage-baseline.tsv")).unwrap();
    assert_eq!(moved, written, "the same rows in either checkout");
    let _ = fs::remove_dir_all(&dir);

    let dir = temp_dir("coverage-unprepared");
    let raw = format!(
        "SF:{}\nDA:1,1\nend_of_record\n",
        dir.join("src/f00.rs").display()
    );
    fs::write(artifact.join("production.lcov"), &raw).unwrap();
    fs::write(artifact.join("all.lcov"), &raw).unwrap();
    let (ok, _, stderr) = coverage_report(&elsewhere, &artifact, &[]);
    assert!(!ok);
    assert!(
        stderr.contains("no production lines")
            && stderr.contains("1 source outside the checkout")
            && stderr.contains("gate-checks coverage-report --prepare"),
        "{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&elsewhere);

    let baseline = read("scripts/coverage-baseline.tsv");
    let rows: Vec<&str> = baseline.lines().filter(|l| !l.starts_with('#')).collect();
    let mut sorted = rows.clone();
    sorted.sort_unstable();
    sorted.dedup_by(|a, b| a.split('\t').next() == b.split('\t').next());
    assert_eq!(rows, sorted, "rows are sorted, one per file");
}

#[test]
fn coverage_drops_test_only_items_that_integration_tests_compile() {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum LineKind {
        Production,
        TestOnly,
    }
    use LineKind::{Production as P, TestOnly as T};
    let annotated = [
        (P, "pub fn a() {}"),
        (T, "#[cfg(test)]"),
        (T, "mod tests {"),
        (T, "    fn t() { let _ = \"}\"; }"),
        (T, "}"),
        (T, "#[cfg(test)]"),
        (T, "#[path = \"../tests/support/shape.rs\"]"),
        (T, "mod shape;"),
        (P, "pub fn b() {"),
        (T, "    #[cfg(test)]"),
        (T, "    COUNT.with(|c| c.set(1));"),
        (P, "    let x = 1;"),
        (T, "    #[cfg(all(test, unix))]"),
        (T, "    mod inner {"),
        (T, "        fn u() {}"),
        (T, "    }"),
        (T, "    #[cfg(test)]"),
        (T, "    record("),
        (T, "        x,"),
        (T, "    );"),
        (P, "}"),
        (T, "#[cfg(test)]"),
        (T, "pub(crate) fn helper("),
        (T, "    a: u8,"),
        (T, ") -> u8 {"),
        (T, "    a"),
        (T, "}"),
        (P, "#[cfg(any(test, feature = \"x\"))]"),
        (P, "pub fn c() {}"),
        (P, "#[cfg(not(test))]"),
        (P, "pub fn d() {}"),
        (T, "#[cfg(test)]"),
        (T, "mod literals {"),
        (T, "    const RAW: &str = r#\""),
        (T, "}"),
        (T, "#[cfg(test)]"),
        (T, "\"#;"),
        (T, "    const TEXT: &str = \""),
        (T, "} \\\" {"),
        (T, "\";"),
        (T, "    const OPEN: char = '{';"),
        (T, "    fn f<'a>(x: &'a str) -> &'a str {"),
        (T, "        x // }"),
        (T, "    }"),
        (T, "    /* } */"),
        (T, "}"),
        (P, "pub const S: &str = \"#[cfg(test)]\";"),
        (P, "pub fn e() -> u8 {"),
        (T, "    #[cfg(test)]"),
        (T, "    { 1 }"),
        (P, "}"),
    ];
    let source: Vec<&str> = annotated.iter().map(|(_, line)| *line).collect();
    let production: Vec<usize> = annotated
        .iter()
        .enumerate()
        .filter_map(|(index, (kind, _))| (*kind == P).then_some(index + 1))
        .collect();
    let dir = temp_dir("coverage-test-only");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/m.rs"), source.join("\n") + "\n").unwrap();
    let measured = [Measured("src/m.rs", source.len(), source.len(), 0)];
    let out = coverage_fixture(&dir, &measured, "");
    let prepared = fs::read_to_string(out.join("production.lcov")).unwrap();
    assert_eq!(kept_lines(&prepared, "src/m.rs"), production, "{prepared}");
    let totals = format!("LF:{0}\nLH:{0}\nend_of_record\n", production.len());
    assert!(prepared.contains(&totals), "{prepared}");
    let (_, stdout, _) = coverage_report(&dir, &out, &[]);
    let row = format!(
        "| `src/m.rs` | {0} | {0} | 100.0 | none |",
        production.len()
    );
    assert!(stdout.contains(&row), "{stdout}");
    let (ok, _, stderr) = coverage_report(&dir, &out, &["--prepare"]);
    assert!(ok, "{stderr}");
    let again = fs::read_to_string(out.join("production.lcov")).unwrap();
    assert_eq!(again, prepared);
    let _ = fs::remove_dir_all(&dir);

    let dir = temp_dir("coverage-redact");
    let text = read("src/text/redact.rs");
    let source: Vec<&str> = text.lines().collect();
    let first = 1 + source.iter().position(|l| *l == "#[cfg(test)]").unwrap();
    fs::create_dir_all(dir.join("src/text")).unwrap();
    fs::write(dir.join("src/text/redact.rs"), &text).unwrap();
    let measured = [Measured("src/text/redact.rs", source.len(), 0, 0)];
    let out = coverage_fixture(&dir, &measured, "");
    let prepared = fs::read_to_string(out.join("production.lcov")).unwrap();
    let kept = kept_lines(&prepared, "src/text/redact.rs");
    let (before, after): (Vec<usize>, Vec<usize>) = kept.iter().partition(|&&n| n < first);
    assert_eq!(before, (1..first).collect::<Vec<_>>());
    assert!(
        after.len() == 1 && source[after[0] - 1].is_empty(),
        "{after:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The line numbers the record of `file` in a prepared export keeps.
fn kept_lines(export: &str, file: &str) -> Vec<usize> {
    export
        .split("end_of_record\n")
        .find(|record| record.starts_with(&format!("SF:{file}\n")))
        .unwrap_or_else(|| panic!("no record of {file} in {export}"))
        .lines()
        .filter_map(|line| line.strip_prefix("DA:"))
        .map(|da| da.split(',').next().unwrap().parse().unwrap())
        .collect()
}

/// Runs `gate-checks github-drift` against a saved observed state; returns
/// (exit code, stdout).
fn github_drift(observed: &Path) -> (i32, String) {
    let out = support::gate_checks_command("github-drift")
        .arg("--settings")
        .arg(root().join(".github/desired-settings.json"))
        .arg("--observed")
        .arg(observed)
        .output()
        .expect("run gate-checks github-drift");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
    )
}

#[test]
fn the_settings_drift_audit_names_each_changed_setting() {
    let desired = read(".github/desired-settings.json");
    for word in ["ghp_", "github_pat_", "ghs_", "\"token\"", "\"key\""] {
        assert!(
            !desired.contains(word),
            "desired-settings.json holds {word}"
        );
    }
    let dir = temp_dir("github-drift");
    let same = dir.join("same.json");
    fs::write(&same, &desired).unwrap();
    let (code, stdout) = github_drift(&same);
    assert_eq!(code, 0, "{stdout}");

    let drifted = desired
        .replacen(
            "\"delete_branch_on_merge\": true",
            "\"delete_branch_on_merge\": false",
            1,
        )
        .replacen(
            "\"required_approving_review_count\": 0",
            "\"required_approving_review_count\": 1",
            1,
        );
    assert_ne!(drifted, desired);
    let changed = dir.join("changed.json");
    fs::write(&changed, drifted).unwrap();
    let (code, stdout) = github_drift(&changed);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(code, 1, "{stdout}");
    assert!(
        stdout.contains("repo.delete_branch_on_merge: want true, GitHub has false"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "rulesets.main.rules.pull_request.required_approving_review_count: want 0, GitHub has 1"
        ),
        "{stdout}"
    );
    assert_eq!(stdout.lines().count(), 2, "{stdout}");
}

const WORKSPACE_PACKAGES: [&str; 4] = [
    "langspan",
    "langspan-core",
    "langspan-graph",
    "langspan-windows",
];

/// The version of each workspace package that `lock` pins, from its
/// `[[package]]` tables, sorted by name.
fn locked_workspace_versions(lock: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for table in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            table.lines().find_map(|line| {
                line.strip_prefix(&format!("{key} = \""))
                    .and_then(|rest| rest.strip_suffix('"'))
                    .map(str::to_owned)
            })
        };
        if let (Some(name), Some(version)) = (field("name"), field("version"))
            && WORKSPACE_PACKAGES.contains(&name.as_str())
        {
            found.push((name, version));
        }
    }
    found.sort();
    found
}

/// The fuzz targets build with `--locked` against their own lock file
/// (fuzz.yml), which release-please's rust updater doesn't touch, so a
/// release PR that bumps the workspace version without it fails Fuzz (#571).
/// release-please-config.json bumps it through `extra-files`, one entry per
/// workspace package, and the lock holds the current version. release-please's
/// toml updater parses the file into tagged values (`{ value, start, end }`),
/// so a filter compares `@.name.value`; `@.name` is an object and matches
/// nothing.
#[test]
fn fuzz_lock_pins_the_current_workspace_version() {
    let version = env!("CARGO_PKG_VERSION");
    let expected: Vec<(String, String)> = WORKSPACE_PACKAGES
        .iter()
        .map(|name| ((*name).to_owned(), version.to_owned()))
        .collect();
    assert_eq!(
        locked_workspace_versions(&read("fuzz/Cargo.lock")),
        expected,
        "fuzz/Cargo.lock pins another version of the workspace than Cargo.toml's {version}: run \
         `cargo update -p langspan --manifest-path fuzz/Cargo.toml`"
    );
    let config: serde_json::Value =
        serde_json::from_str(&read("release-please-config.json")).expect("the config parses");
    let extra = config["packages"]["."]["extra-files"]
        .as_array()
        .expect("release-please-config.json lists extra-files");
    for name in WORKSPACE_PACKAGES {
        let entry = serde_json::json!({
            "type": "toml",
            "path": "fuzz/Cargo.lock",
            "jsonpath": format!("$.package[?(@.name.value=='{name}')].version"),
        });
        assert!(
            extra.contains(&entry),
            "release-please-config.json doesn't bump {name} in fuzz/Cargo.lock: add {entry} to extra-files"
        );
    }
}

/// A release this workflow publishes starts no `release` event workflow, so
/// the release workflow calls npm-publish.yml itself once the published
/// archives pass, with the tag. npm trusts release.yml as the publisher, so
/// the publish goes through OIDC on npm 11.5.1 or later and no npm token
/// reaches either workflow. In npm-publish.yml every publish comes after the
/// check that each package's version is the tag's.
#[test]
fn every_release_publishes_to_npm_only_after_its_versions_match_the_tag() {
    let npm = job(&workflow("release.yml"), "npm");
    for wired in [
        "needs: [release-please, verify-published]",
        "needs.release-please.outputs.release_created == 'true'",
        "uses: ./.github/workflows/npm-publish.yml",
        "tag: ${{ needs.release-please.outputs.tag }}",
        "id-token: write",
    ] {
        assert!(npm.contains(wired), "release.yml's npm job lacks {wired}");
    }
    assert!(!npm.contains("secrets:"), "release.yml passes npm a secret");

    let publish = workflow("npm-publish.yml");
    assert!(publish.contains("  workflow_call:"));
    for name in ["release.yml", "npm-publish.yml"] {
        let text = workflow(name);
        for token in ["NPM_TOKEN", "NODE_AUTH_TOKEN"] {
            assert!(
                !text.contains(token),
                "{name} names {token}; npm trusted publishing needs no token"
            );
        }
    }
    let steps = steps(&job(&publish, "publish"));
    let check = steps
        .iter()
        .position(|step| step.contains("name: Check each package's version is the tag's"))
        .expect("npm-publish.yml checks no package version");
    for manifest in [
        "$RUNNER_TEMP/langspan-npm/package.json",
        "clients/typescript/package.json",
    ] {
        assert!(
            steps[check].contains(manifest),
            "the version check skips {manifest}"
        );
    }
    let npm_at = steps
        .iter()
        .position(|step| step.contains("npm install -g npm@11.5.1"))
        .expect("npm-publish.yml doesn't install npm 11.5.1, the first to publish through OIDC");
    let publishes: Vec<usize> = (0..steps.len())
        .filter(|&i| steps[i].contains("npm publish "))
        .collect();
    assert_eq!(publishes.len(), 2, "publish steps: {publishes:?}");
    for &i in &publishes {
        assert!(
            i > check && i > npm_at,
            "a publish runs before the version check or the npm install"
        );
        assert!(
            steps[i].contains("--provenance"),
            "a publish lacks provenance"
        );
    }
    assert!(job(&publish, "publish").contains("id-token: write"));
}

#[test]
fn no_workflow_merges_pull_requests_and_the_train_dispatches_the_soaked_sha() {
    for entry in fs::read_dir(root().join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("--admin"),
            "{} merges past main's rules",
            path.display()
        );
        for operation in [
            "gh pr merge",
            "enablePullRequestAutoMerge",
            "mergePullRequest",
            "pulls.merge",
        ] {
            assert!(
                !text.contains(operation),
                "{} uses {operation}",
                path.display()
            );
        }
        assert!(
            !text.split("/merge").skip(1).any(|tail| {
                !tail.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            }),
            "{} references the merge endpoint",
            path.display()
        );
    }
    assert!(!workflow("release.yml").contains("  release-pr-auto-merge:"));
    let promote = job(&workflow("latest-train.yml"), "promote");
    assert!(promote.contains("SOAKED: ${{ needs.evaluate.outputs.soaked }}"));
    assert!(promote.contains(r#"gh workflow run release.yml --ref main -f sha="$SOAKED""#));
}

#[test]
fn main_squashes_each_pull_request_under_its_title_in_a_queue_of_up_to_three() {
    let desired: serde_json::Value =
        serde_json::from_str(&read(".github/desired-settings.json")).unwrap();
    let proposed: serde_json::Value =
        serde_json::from_str(&read(".github/main-merge-queue.proposed.json")).unwrap();
    assert_eq!(desired["repo"]["squash_merge_commit_title"], "PR_TITLE");
    assert_eq!(
        desired["repo"]["squash_merge_commit_message"],
        "COMMIT_MESSAGES"
    );
    let main = &desired["rulesets"]["main"]["rules"];
    let queue = serde_json::json!({
        "check_response_timeout_minutes": 60,
        "grouping_strategy": "ALLGREEN",
        "max_entries_to_build": 3,
        "max_entries_to_merge": 3,
        "merge_method": "SQUASH",
        "min_entries_to_merge": 1,
        "min_entries_to_merge_wait_minutes": 5
    });
    assert_eq!(main["merge_queue"], queue);
    assert_eq!(
        main["pull_request"]["allowed_merge_methods"],
        serde_json::json!(["squash"])
    );
    let rules = proposed["rules"].as_array().unwrap();
    let rule = |name: &str| &rules.iter().find(|r| r["type"] == name).unwrap()["parameters"];
    assert_eq!(rule("merge_queue"), &queue);
    assert_eq!(
        rule("pull_request")["allowed_merge_methods"],
        serde_json::json!(["squash"])
    );
    let drift = read("tools/gate-checks/src/cmd/github_drift.rs");
    for field in [
        "\"squash_merge_commit_title\"",
        "\"squash_merge_commit_message\"",
    ] {
        assert!(drift.contains(field), "github-drift does not read {field}");
    }
}

const HARNESS: &str = "crates/langspan-core/tests/decision_golden.rs";
const VECTORS: &str = "crates/langspan-core/tests/golden/decisions";

fn blob(text: &str) -> String {
    let out = Command::new("git")
        .args(["hash-object", "--stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(text.as_bytes())?;
            child.wait_with_output()
        })
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A base with domains `a` and `b` that approves `v2` for `vector`; `out/` is the candidate.
fn oracle_repo(vector: &str) -> (Repo, String) {
    let repo = Repo::new();
    let write = |path: &str, text: &str| {
        let file = repo.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    write(HARNESS, "harness\n");
    for name in ["a", "b"] {
        write(&format!("{VECTORS}/{name}.steps.jsonl"), "steps\n");
        write(&format!("{VECTORS}/{name}.golden"), "v1\n");
        write(&format!("out/{name}.golden"), "v1\n");
    }
    write(".langspan/decision-approvals/a.golden", "v2\n");
    write(
        ".langspan/decision-approvals.json",
        &serde_json::json!({"approvals": [{
            "vector": format!("{VECTORS}/{vector}"),
            "artifact": ".langspan/decision-approvals/a.golden",
            "base_golden": blob("v1\n"),
            "base_steps": blob("steps\n"),
            "decisions": ["https://github.com/Langspan/LangSpan.dev/issues/1"]
        }]})
        .to_string(),
    );
    support::git(&repo.0, &["add", "."]);
    support::git(&repo.0, &["commit", "-qm", "base"]);
    let base = support::git(&repo.0, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    (repo, base)
}

/// Runs the oracle after committing `changes` to the candidate's `out/` and goldens.
fn run_oracle(repo: &Repo, base: &str, changes: &[(&str, &str)]) -> (bool, String) {
    for (name, text) in changes {
        fs::write(repo.0.join(format!("{VECTORS}/{name}.golden")), text).unwrap();
        fs::write(repo.0.join(format!("out/{name}.golden")), text).unwrap();
    }
    support::git(&repo.0, &["commit", "-qam", "candidate", "--allow-empty"]);
    let candidate = support::git(&repo.0, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let bin = repo.0.with_extension("bin");
    fs::create_dir_all(&bin).unwrap();
    let script = |name: &str, text: &str| {
        let path = bin.join(name);
        support::write_executable(&path, text);
    };
    script(
        "cargo",
        &format!(
            "#!/bin/sh\nprintf '{{\"reason\":\"compiler-artifact\",\"profile\":{{\"test\":true}},\"target\":{{\"src_path\":\"%s/{HARNESS}\"}},\"executable\":\"{}/decisions\"}}\\n' \"$(pwd -P)\"\n",
            bin.display()
        ),
    );
    script(
        "decisions",
        &format!(
            "#!/bin/sh\nfor f in out/*.golden; do cmp -s \"$f\" \"{VECTORS}/${{f#out/}}\" || {{ echo \"test result: FAILED. $f\"; exit 101; }}; done\necho 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured'\n"
        ),
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new("bash")
        .arg(root().join("scripts/frozen-decision-oracle.sh"))
        .args([base, &candidate])
        .current_dir(&repo.0)
        .env("PATH", path)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&bin);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn the_frozen_oracle_accepts_the_expected_results_the_base_approved() {
    let (repo, base) = oracle_repo("a.golden");
    let (passed, out) = run_oracle(&repo, &base, &[("a", "v2\n")]);
    assert!(passed, "{out}");
    assert!(
        out.contains(&format!("Using approved {VECTORS}/a.golden from {base}:")),
        "{out}"
    );
}

#[test]
fn the_frozen_oracle_rejects_other_results_for_an_approved_vector() {
    let (repo, base) = oracle_repo("a.golden");
    let (passed, out) = run_oracle(&repo, &base, &[("a", "v3\n")]);
    assert!(!passed, "{out}");
    assert!(out.contains("test result: FAILED. out/a.golden"), "{out}");
}

#[test]
fn the_frozen_oracle_rejects_an_unlisted_vector_beside_an_approved_one() {
    let (repo, base) = oracle_repo("a.golden");
    let (passed, out) = run_oracle(&repo, &base, &[("a", "v2\n"), ("b", "v2\n")]);
    assert!(!passed, "{out}");
    assert!(
        out.contains(&format!("Using approved {VECTORS}/a.golden from")),
        "{out}"
    );
    assert!(out.contains("test result: FAILED. out/b.golden"), "{out}");
}

#[test]
fn the_frozen_oracle_refuses_an_approval_of_scenario_inputs() {
    let (repo, base) = oracle_repo("a.steps.jsonl");
    let (passed, out) = run_oracle(&repo, &base, &[]);
    assert!(!passed, "{out}");
    assert!(
        out.contains(&format!(
            "invalid decision approval: {VECTORS}/a.steps.jsonl"
        )),
        "{out}"
    );
    assert!(!out.contains("test result"), "{out}");
}

#[test]
fn the_nightly_load_run_tests_main_once_and_reports_one_flake_issue() {
    let text = workflow("load.yml");
    assert!(text.contains("  schedule:\n"));
    assert!(text.contains("\npermissions: {}\n"));
    let load = job(&text, "load");
    assert!(load.contains("          ref: main\n"));
    assert!(load.contains("--retries 0"));
    assert!(load.contains("--test-threads \"$(nproc)\""));
    assert!(load.contains("      contents: read\n"));
    assert!(!load.contains("write"));
    let report = job(&text, "flake-report");
    assert!(report.contains("      issues: write # "));
    assert!(report.contains("--label flake"));
    assert!(!report.contains("actions/checkout"));
    for forbidden in ["trunk-red", "trunk-hold", "hold"] {
        assert!(!text.contains(forbidden), "load.yml names {forbidden}");
    }
}

#[test]
fn decision_oracle_codeql_and_scorecard_cancel_only_superseded_pull_requests() {
    for (file, expected_group, expected_cancel) in [
        (
            "decision-oracle.yml",
            "decision-oracle-${{ github.workflow }}-${{ github.event_name }}-${{ github.event.pull_request.number || github.sha }}",
            "${{ github.event_name == 'pull_request' }}",
        ),
        (
            "codeql.yml",
            "codeql-${{ github.event_name }}-${{ github.event.pull_request.number || github.sha }}",
            "${{ github.event_name == 'pull_request' }}",
        ),
        (
            "scorecard.yml",
            "scorecard-${{ github.event_name }}-${{ github.sha }}",
            "false",
        ),
    ] {
        let text = workflow(file);
        let (_, after) = text
            .split_once("\nconcurrency:\n")
            .unwrap_or_else(|| panic!("{file} lacks top-level concurrency"));
        let block: Vec<&str> = after
            .lines()
            .take_while(|line| line.starts_with("  "))
            .collect();
        let group = block
            .iter()
            .find_map(|line| line.strip_prefix("  group: "))
            .unwrap_or_else(|| panic!("{file} concurrency lacks group"));
        let cancel = block
            .iter()
            .find_map(|line| line.strip_prefix("  cancel-in-progress: "))
            .unwrap_or_else(|| panic!("{file} concurrency lacks cancel-in-progress"));
        assert_eq!(group, expected_group, "{file} concurrency group");
        assert_eq!(cancel, expected_cancel, "{file} cancel-in-progress");
        assert!(
            group.contains("github.event_name")
                && group.contains("github.sha")
                && !group.contains("github.ref"),
            "{file} group must separate push and merge_group runs: {group}"
        );
        let cancels_for = |event: &str| match cancel {
            "false" => false,
            "${{ github.event_name == 'pull_request' }}" => event == "pull_request",
            other => panic!("unexpected cancel expression in {file}: {other}"),
        };
        assert_eq!(
            cancels_for("pull_request"),
            file != "scorecard.yml",
            "{file} pull_request cancellation"
        );
        for event in [
            "push",
            "merge_group",
            "schedule",
            "workflow_call",
            "branch_protection_rule",
        ] {
            assert!(!cancels_for(event), "{file} must not cancel {event} runs");
        }
    }
}

#[test]
fn ratchet_tighten_isolates_token_minting_and_pins_its_security_shape() {
    let text = workflow("ratchet-tighten.yml");
    let header = text
        .split("\non:\n")
        .next()
        .expect("ratchet-tighten.yml has a header before `on:`");
    assert!(
        header.contains("environment secrets")
            && header.contains("ratchet-tighten")
            && header.contains("main")
            && header.contains("repository secrets"),
        "workflow header must document the ratchet-tighten environment-secret requirement:\n{header}"
    );
    let on = text
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\npermissions:").next())
        .expect("ratchet-tighten.yml has a top-level `on:` block");
    let mut triggers: Vec<&str> = on
        .lines()
        .filter_map(|line| {
            line.strip_prefix("  ")
                .filter(|rest| !rest.starts_with(' ') && rest.trim_end().ends_with(':'))
                .map(|rest| rest.trim_end().trim_end_matches(':'))
        })
        .collect();
    triggers.sort_unstable();
    assert_eq!(triggers, vec!["schedule", "workflow_dispatch"]);
    assert!(text.contains("\npermissions: {}\n"));

    let tighten = job(&text, "tighten");
    assert!(tighten.contains("      contents: read\n"), "{tighten}");
    assert!(
        !tighten.to_lowercase().contains("secrets."),
        "tighten must not read any secret:\n{tighten}"
    );
    assert!(
        !tighten.contains(": write"),
        "tighten must not hold write permissions:\n{tighten}"
    );
    assert!(tighten.contains("persist-credentials: false"), "{tighten}");
    assert!(tighten.contains("git diff --binary"), "{tighten}");
    assert!(
        tighten.contains("uses: actions/upload-artifact@"),
        "{tighten}"
    );

    let open_pr = job(&text, "open-pr");
    assert!(
        open_pr.contains("\n    needs: tighten\n") || open_pr.contains("\n    needs: [tighten]\n"),
        "{open_pr}"
    );
    assert!(
        open_pr.contains("\n    environment: ratchet-tighten\n"),
        "{open_pr}"
    );
    assert!(open_pr.contains("\n    permissions: {}\n"), "{open_pr}");
    assert!(open_pr.contains("persist-credentials: false"), "{open_pr}");
    assert!(
        open_pr.contains("uses: actions/download-artifact@"),
        "{open_pr}"
    );
    assert!(
        open_pr.contains("uses: actions/create-github-app-token@"),
        "{open_pr}"
    );
    assert!(open_pr.contains("git apply --index"), "{open_pr}");
    assert!(
        !open_pr.contains("diff --cached --name-only"),
        "bypassable diff --cached --name-only check must be removed:\n{open_pr}"
    );
    assert!(
        open_pr.contains("git -c core.quotepath=false diff --cached --no-renames --raw"),
        "open-pr must inspect staged entries with --no-renames --raw:\n{open_pr}"
    );
    assert!(
        open_pr.contains(":100644 100644 M") && open_pr.contains(":100644 000000 D"),
        "open-pr must enforce plain-file modify or baseline delete mode/status:\n{open_pr}"
    );
    let binary_guard_pos = open_pr
        .find("GIT binary patch")
        .expect("open-pr must reject patches containing GIT binary patch");
    let apply_pos = open_pr
        .find("git apply --index")
        .expect("open-pr must apply patch with git apply --index");
    assert!(
        binary_guard_pos < apply_pos,
        "GIT binary patch check must run before git apply --index"
    );
    let verify_step = steps(&open_pr)
        .into_iter()
        .find(|step| step.contains("name: Verify and apply tighten patch"))
        .expect("open-pr has a dedicated Verify and apply tighten patch step");
    assert!(
        !verify_step.contains("GH_TOKEN"),
        "Verify and apply tighten patch step must not receive GH_TOKEN:\n{verify_step}"
    );
    for forbidden in ["python3", "python", "bash", "sh", "cargo"] {
        assert!(
            !open_pr.split_whitespace().any(|word| word == forbidden),
            "open-pr must not run repository scripts ({forbidden}):\n{open_pr}"
        );
    }
    for forbidden in ["./scripts/", ".py", ".sh"] {
        assert!(
            !open_pr.contains(forbidden),
            "open-pr must not run repository scripts ({forbidden}):\n{open_pr}"
        );
    }

    let push_lines: Vec<&str> = open_pr
        .lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            !trimmed.starts_with("- name:")
                && !trimmed.starts_with("name:")
                && trimmed.split_whitespace().any(|word| word == "push")
        })
        .collect();
    assert_eq!(
        push_lines.len(),
        1,
        "expected one push in open-pr: {push_lines:?}"
    );
    assert!(
        push_lines[0].contains("HEAD:refs/heads/bot/ratchet-tighten"),
        "{push_lines:?}"
    );
    assert!(open_pr.contains("gh pr create"), "{open_pr}");
    assert!(open_pr.contains("--base main"), "{open_pr}");
    assert!(!open_pr.contains("--base trunk"), "{open_pr}");

    let uses: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            trimmed
                .strip_prefix("uses: ")
                .or_else(|| trimmed.strip_prefix("- uses: "))
        })
        .collect();
    assert!(
        uses.len() >= 5,
        "expected pinned actions in both jobs: {uses:?}"
    );
    for entry in uses {
        let spec = entry.split('#').next().unwrap().trim();
        let (_, sha) = spec
            .split_once('@')
            .unwrap_or_else(|| panic!("unpinned action: {entry}"));
        assert!(
            sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "action not pinned to 40-char SHA: {entry}"
        );
    }
}

fn ratchet_tighten_verify_script() -> String {
    let open_pr = job(&workflow("ratchet-tighten.yml"), "open-pr");
    let step = steps(&open_pr)
        .into_iter()
        .find(|s| s.contains("name: Verify and apply tighten patch"))
        .expect("ratchet-tighten.yml open-pr has a Verify and apply tighten patch step");
    let script: String = step
        .lines()
        .skip_while(|line| *line != "        run: |")
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| format!("{}\n", line.get(10..).unwrap_or("")))
        .collect();
    assert!(
        script.contains("git apply --index") && script.contains("--no-renames --raw"),
        "extracted verify script missing expected commands:\n{script}"
    );
    script
}

fn git_ok(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn init_ratchet_scratch_repo(repo: &Path) {
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::create_dir_all(repo.join("scripts/ratchets/baseline/src")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
    fs::write(repo.join("scripts/ratchets/comments.tsv"), "rs\t10\n").unwrap();
    fs::write(repo.join("scripts/ratchets/namespaces.tsv"), "cli\tcli\n").unwrap();
    fs::write(
        repo.join("scripts/ratchets/baseline/src/lib.rs.tsv"),
        "lines\t200\n",
    )
    .unwrap();
    fs::write(
        repo.join("scripts/ratchets/baseline/src/old.rs.tsv"),
        "lines\t160\n",
    )
    .unwrap();
    git_ok(repo, &["init", "-b", "main"]);
    git_ok(repo, &["add", "."]);
    git_ok(repo, &["commit", "-m", "initial"]);
}

fn run_ratchet_verify_step(
    script_path: &Path,
    repo: &Path,
    patch_path: &Path,
    patch_bytes: &[u8],
) -> std::process::Output {
    git_ok(repo, &["checkout", "-f", "main"]);
    git_ok(repo, &["reset", "--hard", "HEAD"]);
    git_ok(repo, &["clean", "-fdx"]);
    fs::write(patch_path, patch_bytes).unwrap();
    Command::new("bash")
        .args(["--noprofile", "--norc", "-eo", "pipefail"])
        .arg(script_path)
        .current_dir(repo)
        .env("PATCH", patch_path)
        .output()
        .expect("bash runs ratchet-tighten verify step")
}

#[test]
fn ratchet_tighten_open_pr_patch_guard_rejects_bypasses_and_accepts_tighten_patch() {
    let script = ratchet_tighten_verify_script();
    let dir = temp_dir("rt-guard");
    let script_path = dir.join("verify.sh");
    let patch_path = dir.join("ratchet-tighten.patch");
    let repo = dir.join("repo");
    fs::write(&script_path, script).unwrap();
    init_ratchet_scratch_repo(&repo);

    let capture_patch = |mutate: &dyn Fn(&Path)| -> Vec<u8> {
        git_ok(&repo, &["checkout", "-f", "main"]);
        git_ok(&repo, &["reset", "--hard", "HEAD"]);
        git_ok(&repo, &["clean", "-fdx"]);
        mutate(&repo);
        let out = Command::new("git")
            .args(["diff", "--cached", "--binary", "-M"])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };

    let valid_patch = capture_patch(&|r| {
        fs::write(r.join("scripts/ratchets/comments.tsv"), "rs\t9\n").unwrap();
        fs::write(
            r.join("scripts/ratchets/baseline/src/lib.rs.tsv"),
            "lines\t190\n",
        )
        .unwrap();
        git_ok(r, &["rm", "scripts/ratchets/baseline/src/old.rs.tsv"]);
        git_ok(
            r,
            &[
                "add",
                "scripts/ratchets/comments.tsv",
                "scripts/ratchets/baseline/src/lib.rs.tsv",
            ],
        );
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &valid_patch);
    assert!(
        out.status.success(),
        "valid tighten patch should succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let staged = git_ok(
        &repo,
        &["diff", "--cached", "--no-renames", "--name-status"],
    );
    assert!(
        staged.contains("M\tscripts/ratchets/comments.tsv"),
        "{staged}"
    );
    assert!(
        staged.contains("M\tscripts/ratchets/baseline/src/lib.rs.tsv"),
        "{staged}"
    );
    assert!(
        staged.contains("D\tscripts/ratchets/baseline/src/old.rs.tsv"),
        "{staged}"
    );

    let rename_new_patch = capture_patch(&|r| {
        git_ok(r, &["mv", "src/lib.rs", "scripts/ratchets/baseline/x.tsv"]);
    });
    assert!(
        String::from_utf8_lossy(&rename_new_patch).contains("rename from src/lib.rs"),
        "expected rename diff"
    );
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &rename_new_patch);
    assert!(
        !out.status.success(),
        "rename from src/lib.rs to scripts/ratchets/baseline/x.tsv must be rejected"
    );

    let rename_overwrite_patch = capture_patch(&|r| {
        git_ok(
            r,
            &[
                "mv",
                "-f",
                "src/lib.rs",
                "scripts/ratchets/baseline/src/lib.rs.tsv",
            ],
        );
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &rename_overwrite_patch);
    assert!(
        !out.status.success(),
        "rename overwriting an existing baseline file must be rejected"
    );

    let symlink_new_patch = capture_patch(&|r| {
        std::os::unix::fs::symlink(
            "../../../src/lib.rs",
            r.join("scripts/ratchets/baseline/x.tsv"),
        )
        .unwrap();
        git_ok(r, &["add", "scripts/ratchets/baseline/x.tsv"]);
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &symlink_new_patch);
    assert!(
        !out.status.success(),
        "new symlink under scripts/ratchets/baseline/ must be rejected"
    );

    let symlink_replace_patch = capture_patch(&|r| {
        fs::remove_file(r.join("scripts/ratchets/comments.tsv")).unwrap();
        std::os::unix::fs::symlink("../../src/lib.rs", r.join("scripts/ratchets/comments.tsv"))
            .unwrap();
        git_ok(r, &["add", "scripts/ratchets/comments.tsv"]);
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &symlink_replace_patch);
    assert!(
        !out.status.success(),
        "replacing an allowed table with a symlink must be rejected"
    );

    let binary_patch = capture_patch(&|r| {
        fs::write(r.join("scripts/ratchets/comments.tsv"), b"\0\x01\x02\x03").unwrap();
        git_ok(r, &["add", "scripts/ratchets/comments.tsv"]);
    });
    assert!(
        String::from_utf8_lossy(&binary_patch).contains("GIT binary patch"),
        "expected GIT binary patch"
    );
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &binary_patch);
    assert!(
        !out.status.success(),
        "binary patch must be rejected before apply"
    );
    let quiet = Command::new("git")
        .args(["diff", "--cached", "--quiet"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(
        quiet.success(),
        "binary patch must be rejected before git apply stages anything"
    );

    let mode_change_patch = capture_patch(&|r| {
        git_ok(
            r,
            &[
                "update-index",
                "--chmod=+x",
                "scripts/ratchets/comments.tsv",
            ],
        );
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &mode_change_patch);
    assert!(
        !out.status.success(),
        "mode change to 100755 on an allowed table must be rejected"
    );

    let add_baseline_patch = capture_patch(&|r| {
        fs::write(r.join("scripts/ratchets/baseline/new.tsv"), "lines\t1\n").unwrap();
        git_ok(r, &["add", "scripts/ratchets/baseline/new.tsv"]);
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &add_baseline_patch);
    assert!(
        !out.status.success(),
        "adding a new file under scripts/ratchets/baseline/ must be rejected"
    );

    let delete_table_patch = capture_patch(&|r| {
        git_ok(r, &["rm", "scripts/ratchets/comments.tsv"]);
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &delete_table_patch);
    assert!(
        !out.status.success(),
        "deleting a non-baseline table must be rejected"
    );

    let disallowed_table_patch = capture_patch(&|r| {
        fs::write(r.join("scripts/ratchets/namespaces.tsv"), "cli\tx\n").unwrap();
        git_ok(r, &["add", "scripts/ratchets/namespaces.tsv"]);
    });
    let out = run_ratchet_verify_step(&script_path, &repo, &patch_path, &disallowed_table_patch);
    assert!(
        !out.status.success(),
        "modifying a disallowed table must be rejected"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn macos_postmerge_runs_on_main_every_30_minutes_skips_tested_head_and_reports_main_red() {
    let text = workflow("macos-postmerge.yml");
    assert!(text.contains("\n  schedule:\n    - cron: \"7,37 * * * *\"\n"));
    assert!(text.contains("\n  workflow_dispatch:\n    inputs:\n      sha:\n"));
    assert!(text.contains("\npermissions: {}\n"));
    assert!(!text.contains("merge_group"));
    assert!(!text.contains("actions/cache/save"));
    let resolve = job(&text, "resolve");
    assert!(resolve.contains("      actions: read\n      contents: read\n"));
    assert!(resolve.contains("repos/$GH_REPO/git/ref/heads/main"));
    assert!(resolve.contains("macos-postmerge-$sha"));
    assert!(!resolve.contains("actions/checkout"));
    let macos = job(&text, "macos");
    assert!(macos.contains("ref: ${{ needs.resolve.outputs.sha }}"));
    assert!(macos.contains("actions/cache/restore@"));
    let shards = job(&text, "macos-tests");
    assert!(shards.contains("shard: [1, 2, 3, 4, 5, 6]"));
    assert!(shards.contains("ref: ${{ needs.resolve.outputs.sha }}"));
    let result = job(&text, "macos-result");
    assert!(result.contains("bash scripts/ci-shard-results.sh \"$RUNNER_TEMP/junit\""));
    let marker = steps(&result)
        .into_iter()
        .find(|step| step.starts_with("- name: Keep the completed main marker\n"))
        .expect("macos-result lacks Keep the completed main marker step");
    assert!(marker.contains("name: macos-postmerge-${{ needs.resolve.outputs.sha }}"));
    assert!(
        marker
            .lines()
            .any(|line| line == "          overwrite: true"),
        "Keep the completed main marker must set overwrite: true so rerunning a failed run can turn it green:\n{marker}"
    );
    assert!(!text.contains("trunk"), "macos-postmerge.yml names trunk");
    let red = job(&text, "main-red");
    for part in [
        "needs: [resolve, macos-result]",
        "if: ${{ !cancelled() && github.ref == 'refs/heads/main' && needs.resolve.outputs.run == 'true' }}",
        "      actions: read\n      issues: write\n",
        "      group: main-red-macOS\n      cancel-in-progress: false\n",
        "          PLATFORM: macOS\n",
        "          RESULT: ${{ needs.macos-result.result }}\n",
        "          WORKFLOW: macos-postmerge.yml\n",
        "          TESTED_SHA: ${{ needs.resolve.outputs.sha }}\n",
        "          DRY_RUN: \"false\"\n",
        "run: bash scripts/gate-checks.sh ci-main-red",
    ] {
        assert!(red.contains(part), "main-red lacks {part}: {red}");
    }
    assert!(red.contains("persist-credentials: false"));

    let windows = workflow("windows.yml");
    assert!(windows.contains("\n  push:\n    branches: [main]\n"));
    let windows_code: String = windows
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!windows_code.contains("trunk-red"));
    assert!(!windows_code.contains("issues: write"));
}

#[test]
fn every_main_push_dispatches_macos_postmerge_on_its_commit_and_next_cuts_when_it_passes() {
    let text = workflow("macos-postmerge.yml");
    assert!(
        text.contains("\non:\n  push:\n    branches: [main]\n  schedule:\n"),
        "{text}"
    );
    assert!(text.contains(
        "\nconcurrency:\n  group: macos-postmerge${{ github.event_name == 'push' && '-kick' || '' }}\n  cancel-in-progress: false\n"
    ));
    let kick = job(&text, "kick");
    assert!(
        kick.contains(
            "\n    if: github.event_name == 'push' && github.repository == 'Langspan/LangSpan.dev'\n"
        ),
        "{kick}"
    );
    assert!(
        kick.contains("\n    permissions:\n      actions: write\n    steps:\n"),
        "{kick}"
    );
    assert!(kick.contains("          PUSHED_SHA: ${{ github.sha }}\n"));
    assert!(
        kick.contains("run: gh workflow run macos-postmerge.yml --ref main -f sha=\"$PUSHED_SHA\"")
    );
    assert!(!kick.contains("actions/checkout"));
    assert!(job(&text, "resolve").contains(
        "\n    if: github.event_name != 'push' && (github.repository == 'Langspan/LangSpan.dev' || vars.LANGSPAN_QUEUE_BRANCH != '')\n"
    ));
    for id in ["macos", "macos-tests", "macos-result", "main-red"] {
        assert!(
            job(&text, id).contains("needs.resolve.outputs.run == 'true'"),
            "{id} runs only after resolve"
        );
    }

    let next = workflow("next.yml");
    assert!(next.contains("\n  workflow_run:"));
    assert!(next.contains(
        "\n    workflows: [\"Rust checks\", \"macOS post-merge\", \"Windows\"]\n    types: [completed]\n    branches: [main]\n"
    ));
    assert!(job(&next, "evaluate").contains(
        "contains(fromJSON('[\"push\", \"schedule\", \"workflow_dispatch\"]'), github.event.workflow_run.event)"
    ));
    assert!(
        read("scripts/green-sha.sh")
            .contains("(.event == \"schedule\" or .event == \"workflow_dispatch\")")
    );
}

#[test]
fn no_workflow_passes_jq_arg_to_gh() {
    let dir = root().join(".github/workflows");
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("yml") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        for (line_no, line) in text.lines().enumerate() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            if let Some((_, after_jq)) = line.split_once("--jq") {
                for bad in ["--arg", "--argjson", "--slurpfile"] {
                    assert!(
                        !after_jq.split_whitespace().any(|tok| tok == bad),
                        "{}:{} passes `{bad}` after `--jq`, which `gh` rejects",
                        path.display(),
                        line_no + 1
                    );
                }
            }
        }
    }
}

#[test]
fn macos_postmerge_resolve_runs_against_fake_gh_and_validates_dispatch_sha() {
    if Command::new("jq").arg("--version").output().is_err() {
        assert!(
            std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_none(),
            "jq is required"
        );
        return;
    }
    let text = workflow("macos-postmerge.yml");
    let resolve = job(&text, "resolve");
    let (_, after_run) = resolve
        .split_once("        run: |\n")
        .expect("resolve job lacks run block");
    let script: String = after_run
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");

    let main_sha = "1".repeat(40);
    let ancestor_sha = "2".repeat(40);
    let diverged_sha = "3".repeat(40);
    let fake_gh = format!(
        r#"#!/bin/sh
set -eu
[ "$1" = api ] || {{ echo "stub gh: only api" >&2; exit 2; }}
shift
filter= url=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jq) filter=$2; shift ;;
    -*) echo "stub gh: unknown flag $1" >&2; exit 1 ;;
    *)
      if [ -n "$url" ]; then
        echo "accepts 1 arg(s), received more" >&2
        exit 1
      fi
      url=$1 ;;
  esac
  shift
done
case "$url" in
  "repos/Langspan/LangSpan.dev/git/ref/heads/main")
    json='{{"object":{{"sha":"{main_sha}"}}}}' ;;
  "repos/Langspan/LangSpan.dev/actions/artifacts?name=macos-postmerge-{main_sha}"*)
    if [ "${{FAKE_TESTED:-no}}" = "yes" ]; then
      json='{{"artifacts":[{{"expired":false,"workflow_run":{{"id":77}}}}]}}'
    else
      json='{{"artifacts":[]}}'
    fi ;;
  "repos/Langspan/LangSpan.dev/actions/runs/77")
    json='{{"path":".github/workflows/macos-postmerge.yml","head_repository":{{"full_name":"langspan/langspan.dev"}},"status":"completed","conclusion":"success"}}' ;;
  "repos/Langspan/LangSpan.dev/compare/{ancestor_sha}...{main_sha}")
    json='{{"status":"ahead","behind_by":0,"merge_base_commit":{{"sha":"{ancestor_sha}"}}}}' ;;
  "repos/Langspan/LangSpan.dev/compare/{main_sha}...{main_sha}")
    json='{{"status":"identical","behind_by":0,"merge_base_commit":{{"sha":"{main_sha}"}}}}' ;;
  "repos/Langspan/LangSpan.dev/compare/{diverged_sha}...{main_sha}")
    json='{{"status":"diverged","behind_by":1,"merge_base_commit":{{"sha":"0000000000000000000000000000000000000000"}}}}' ;;
  *)
    echo "stub gh: 404 $url" >&2
    exit 1 ;;
esac
printf '%s\n' "$json" | jq -r "$filter"
"#
    );

    let base = support::scratch_dir("ls-macos-resolve");
    fs::create_dir_all(base.join("bin")).unwrap();
    support::write_executable(base.join("bin/gh"), &fake_gh);
    let path = format!(
        "{}:{}",
        base.join("bin").display(),
        std::env::var("PATH").unwrap()
    );

    let run_resolve = |case: &str, event: &str, input_sha: &str, tested: &str| {
        let out_file = base.join(format!("{case}.out"));
        let sum_file = base.join(format!("{case}.sum"));
        let _ = fs::remove_file(&out_file);
        let _ = fs::remove_file(&sum_file);
        let out = Command::new("bash")
            .args(["-c", &script])
            .env("PATH", &path)
            .env("GH_REPO", "Langspan/LangSpan.dev")
            .env("GH_TOKEN", "dummy")
            .env("EVENT_NAME", event)
            .env("INPUT_SHA", input_sha)
            .env("FAKE_TESTED", tested)
            .env("GITHUB_OUTPUT", &out_file)
            .env("GITHUB_STEP_SUMMARY", &sum_file)
            .output()
            .unwrap();
        let outputs = fs::read_to_string(&out_file).unwrap_or_default();
        (out, outputs)
    };

    let (out, outputs) = run_resolve("sched-untested", "schedule", "", "no");
    assert!(out.status.success(), "{out:?}");
    assert!(outputs.contains(&format!("sha={main_sha}\n")), "{outputs}");
    assert!(outputs.contains("run=true\n"), "{outputs}");

    let (out, outputs) = run_resolve("sched-tested", "schedule", "", "yes");
    assert!(out.status.success(), "{out:?}");
    assert!(outputs.contains(&format!("sha={main_sha}\n")), "{outputs}");
    assert!(outputs.contains("run=false\n"), "{outputs}");

    let (out, outputs) = run_resolve(
        "dispatch-ancestor",
        "workflow_dispatch",
        &ancestor_sha,
        "yes",
    );
    assert!(out.status.success(), "{out:?}");
    assert!(
        outputs.contains(&format!("sha={ancestor_sha}\n")),
        "{outputs}"
    );
    assert!(outputs.contains("run=true\n"), "{outputs}");

    for (name, bad_sha) in [
        ("short", "1234567"),
        ("uppercase", &"A".repeat(40)),
        ("non-hex", &"g".repeat(40)),
        ("diverged", &diverged_sha),
        ("missing", &"9".repeat(40)),
    ] {
        let (out, _) = run_resolve(name, "workflow_dispatch", bad_sha, "no");
        assert!(
            !out.status.success(),
            "workflow_dispatch must reject {name} ({bad_sha}): {out:?}"
        );
    }

    fs::remove_dir_all(base).unwrap();
}

#[test]
fn ci_runs_the_parse_engine_with_require_parse_and_tier1_never_does() {
    let text = workflow("test-integrity.yml");
    let check = job(&text, "test-integrity");
    let steps = steps(&check);
    let position = |needle: &str| {
        steps
            .iter()
            .position(|step| step.contains(needle))
            .unwrap_or_else(|| panic!("test-integrity has no step with {needle:?}:\n{check}"))
    };
    let choose = position("name: Choose the checker\n");
    let build = position("name: Build the base's gate-checks\n");
    let diff = position("id: diff\n");
    assert!(choose < build && build < diff, "{check}");
    for part in [
        "git cat-file -e \"$BASE_SHA:tools/gate-checks/src/hosted/test_integrity.rs\"",
        "git worktree add --detach \"$root\" \"$BASE_SHA\"",
        "git cat-file -e \"$BASE_SHA:scripts/test-integrity.py\"",
        "echo \"root=$root\" >> \"$GITHUB_OUTPUT\"",
    ] {
        assert!(steps[choose].contains(part), "{part}\n{}", steps[choose]);
    }
    assert!(!check.contains("python3"), "{check}");
    assert!(!check.contains("test-integrity-venv"), "{check}");
    assert!(!check.contains("test-integrity-requirements"), "{check}");
    for part in [
        "ROOT: ${{ steps.checker.outputs.root }}\n",
        "cd \"$ROOT\"\n",
        "rustup toolchain install\n",
        "bash scripts/gate-checks.sh --binary\n",
    ] {
        assert!(steps[build].contains(part), "{part}\n{}", steps[build]);
    }
    assert!(!steps[build].contains("if:"), "{}", steps[build]);
    for part in [
        "ROOT: ${{ steps.checker.outputs.root }}\n",
        "bash \"$ROOT/scripts/gate-checks.sh\" test-integrity diff --base \"$BASE_SHA\" --require-parse --json \"$out\"",
    ] {
        assert!(steps[diff].contains(part), "{part}\n{}", steps[diff]);
    }
    assert!(
        steps[diff]
            .contains("if [ \"$rc\" -ne 0 ] && [ \"$rc\" -ne 1 ]; then\n            exit \"$rc\"")
    );
    let rust = read("tools/gate-checks/src/hosted/test_integrity.rs");
    for marker in [
        "--require-parse",
        "--json",
        "\"approval\"",
        "\"merge-group-pr\"",
        "\"fence\"",
    ] {
        assert!(rust.contains(marker), "the Rust checker lost {marker:?}");
    }
    let tier1 = read("tools/gate-checks/src/cmd/tier1.rs");
    assert!(
        !tier1.contains("require-parse") && !tier1.contains("REQUIRE_PARSE"),
        "Tier 1 passes --require-parse"
    );
}

#[test]
fn test_integrity_checks_out_the_pr_head_or_merge_group_head() {
    let scan = job(&workflow("test-integrity.yml"), "test-integrity");
    let checkout = steps(&scan)
        .into_iter()
        .find(|step| step.contains("uses: actions/checkout@"))
        .unwrap();
    assert!(
        checkout.lines().any(|line| line.trim()
            == "ref: ${{ github.event.pull_request.head.sha || github.event.merge_group.head_sha }}"),
        "{checkout}"
    );
}

fn run_test_integrity_diff_step(
    repo: &Repo,
    event: &str,
    base: &str,
    head: &str,
) -> (bool, String) {
    let text = workflow("test-integrity.yml");
    let step = steps(&job(&text, "test-integrity"))
        .into_iter()
        .find(|step| step.contains("id: diff\n"))
        .expect("test-integrity checks the diff");
    let script: String = step
        .split_once("        run: |\n")
        .expect("the step runs a script")
        .1
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let temp = repo.0.join(".runner-temp");
    let checker = temp.join("checker/scripts");
    fs::create_dir_all(&checker).unwrap();
    fs::write(
        checker.join("gate-checks.sh"),
        r#"set -eu
echo "$(git rev-parse HEAD) $*" >> "$RUNNER_TEMP/called"
test "$1 $2 $3 $5 $6" = "test-integrity diff --base --require-parse --json"
if git diff "$4" HEAD -- tests/first.rs | grep -Fq -- '-assert!(checked);'; then
  if [ -f second.rs ]; then
    echo '{"findings":["first","second"]}' > "$7"
  else
    echo '{"findings":["first"]}' > "$7"
  fi
  exit 1
fi
echo '{"findings":[]}' > "$7"
"#,
    )
    .unwrap();
    let out = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .current_dir(&repo.0)
        .env("BASE_SHA", base)
        .env("EVENT_NAME", event)
        .env("MERGE_GROUP_HEAD_SHA", head)
        .env("ROOT", temp.join("checker"))
        .env("RUNNER_TEMP", &temp)
        .env("GITHUB_OUTPUT", temp.join("output"))
        .env("GITHUB_STEP_SUMMARY", temp.join("summary"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let called = fs::read_to_string(temp.join("called")).unwrap_or_default();
    let outputs = fs::read_to_string(temp.join("output")).unwrap_or_default();
    let _ = fs::remove_dir_all(&temp);
    (
        out.status.success(),
        format!("{called}{outputs}{}", String::from_utf8_lossy(&out.stderr)),
    )
}

#[test]
fn a_batched_merge_queue_commit_is_checked_as_the_whole_group() {
    let repo = Repo::new();
    fs::create_dir(repo.0.join("tests")).unwrap();
    let test = repo.0.join("tests/first.rs");
    fs::write(&test, "assert!(checked);\n").unwrap();
    let base = repo.commit("base.rs");
    fs::write(test, "").unwrap();
    let first = repo.commit("first.rs");
    let second = repo.commit("second.rs");
    let (ok, log) = run_test_integrity_diff_step(&repo, "merge_group", &base, &second);
    assert!(ok, "{log}");
    for head in [&first, &second] {
        assert!(
            log.contains(&format!(
                "{head} test-integrity diff --base {base} --require-parse"
            )),
            "{log}"
        );
    }
    for output in ["ahead=1", "count=2", "flagged=true"] {
        assert!(log.lines().any(|line| line == output), "{log}");
    }
    assert_eq!(
        support::git(&repo.0, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );

    support::git(&repo.0, &["checkout", "-q", &first]);
    let (ok, log) = run_test_integrity_diff_step(&repo, "merge_group", &base, &first);
    assert!(ok, "{log}");
    assert!(log.lines().any(|line| line == "ahead=0"), "{log}");
    assert_eq!(log.matches("test-integrity diff").count(), 1, "{log}");
    assert!(
        log.contains(&format!(
            "test-integrity diff --base {base} --require-parse"
        )),
        "{log}"
    );

    let (ok, log) = run_test_integrity_diff_step(&repo, "merge_group", &base, &second);
    assert!(
        !ok,
        "a checkout other than the merge_group head must fail: {log}"
    );
    assert!(!log.contains("test-integrity diff"), "{log}");

    support::git(&repo.0, &["checkout", "-q", &first]);
    let (ok, log) = run_test_integrity_diff_step(&repo, "merge_group", &second, &first);
    assert!(
        !ok,
        "a head whose parent is not after the base must fail: {log}"
    );
    assert!(!log.contains("test-integrity diff"), "{log}");

    support::git(&repo.0, &["checkout", "-q", &second]);
    let (ok, log) = run_test_integrity_diff_step(&repo, "pull_request", &base, "");
    assert!(ok, "{log}");
    assert!(log.lines().any(|line| line == "ahead=0"), "{log}");
    assert_eq!(log.matches("test-integrity diff").count(), 1, "{log}");
    assert!(
        log.contains(&format!(
            "test-integrity diff --base {base} --require-parse"
        )),
        "a pull request is still judged from its base: {log}"
    );
}

struct Chosen {
    ok: bool,
    root: String,
    rust_checker: String,
    log: String,
}

const RUST_CHECKER: &str = "tools/gate-checks/src/hosted/test_integrity.rs";

fn run_choose_checker_step_over_base(
    python_base: bool,
    unfetched_base: bool,
    rust_base: Option<&str>,
) -> Chosen {
    let text = workflow("test-integrity.yml");
    let check = job(&text, "test-integrity");
    let step = steps(&check)
        .into_iter()
        .find(|step| step.contains("name: Choose the checker\n"))
        .expect("test-integrity chooses its checker");
    let script: String = step
        .split_once("        run: |\n")
        .expect("the step runs a script")
        .1
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let repo = Repo::new();
    if python_base {
        fs::create_dir_all(repo.0.join("scripts")).unwrap();
        fs::write(
            repo.0.join("scripts/test-integrity.py"),
            "the base's retired checker --require-parse --json author_association\n",
        )
        .unwrap();
    }
    if let Some(body) = rust_base {
        fs::create_dir_all(repo.0.join("tools/gate-checks/src/hosted")).unwrap();
        fs::write(repo.0.join(RUST_CHECKER), body).unwrap();
    }
    let base_sha = repo.commit("README");
    fs::create_dir_all(repo.0.join("tools/gate-checks/src/hosted")).unwrap();
    fs::write(
        repo.0.join(RUST_CHECKER),
        "the pull request's own Rust checker\n",
    )
    .unwrap();
    let temp = repo.0.join("runner-temp");
    fs::create_dir_all(&temp).unwrap();
    let output = temp.join("output");
    let out = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .current_dir(&repo.0)
        .env(
            "BASE_SHA",
            if unfetched_base {
                "0123456789abcdef0123456789abcdef01234567"
            } else {
                &base_sha
            },
        )
        .env("RUNNER_TEMP", &temp)
        .env("GITHUB_OUTPUT", &output)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let written = fs::read_to_string(&output).unwrap_or_default();
    let root = written
        .lines()
        .find_map(|line| line.strip_prefix("root="))
        .unwrap_or_default()
        .to_owned();
    Chosen {
        ok: out.status.success(),
        rust_checker: fs::read_to_string(Path::new(&root).join(RUST_CHECKER)).unwrap_or_default(),
        root,
        log: format!(
            "{written}{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    }
}

#[test]
fn test_integrity_never_judges_a_pull_request_with_its_own_checker_when_the_base_has_one() {
    let base_rust = "the base's Rust checker\n";
    for python in [false, true] {
        let c = run_choose_checker_step_over_base(python, false, Some(base_rust));
        assert!(c.ok, "{}", c.log);
        assert!(
            c.root.ends_with("/runner-temp/test-integrity-base"),
            "{}",
            c.log
        );
        assert_eq!(
            c.rust_checker, base_rust,
            "the base worktree must hold the base's checker, not the pull request's: {}",
            c.log
        );
        assert!(
            c.log.contains("gate-checks test-integrity at the base"),
            "{}",
            c.log
        );
        assert!(!c.log.contains("::warning"), "{}", c.log);
    }

    let c = run_choose_checker_step_over_base(true, false, None);
    assert!(!c.ok && c.root.is_empty(), "{}", c.log);
    assert!(
        c.log
            .contains("::error title=Test integrity checker unusable::"),
        "{}",
        c.log
    );
    assert!(!c.log.contains("gate-checks runs"), "{}", c.log);

    let c = run_choose_checker_step_over_base(false, true, None);
    assert!(!c.ok && c.root.is_empty(), "{}", c.log);
    assert!(
        c.log
            .contains("::error title=Test integrity base missing::"),
        "{}",
        c.log
    );

    let c = run_choose_checker_step_over_base(false, false, None);
    assert!(c.ok, "{}", c.log);
    assert_eq!(
        c.rust_checker, "the pull request's own Rust checker\n",
        "{}",
        c.log
    );
    assert!(
        c.log
            .contains("::warning title=Test integrity on this commit's checker::"),
        "{}",
        c.log
    );
}

#[test]
fn test_integrity_escalates_findings_to_human_approval_with_pinned_least_privilege_jobs() {
    let text = workflow("test-integrity.yml");
    let on = text
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\npermissions:").next())
        .expect("test-integrity.yml has a top-level `on:` block");
    assert!(
        on.contains("  pull_request:\n    types: [opened, reopened, synchronize]\n"),
        "{on}"
    );
    assert!(
        on.contains("  pull_request_review:\n    types: [submitted, dismissed]\n"),
        "{on}"
    );
    assert!(
        on.lines().any(|line| line.trim_end() == "  merge_group:"),
        "{on}"
    );
    assert!(text.contains("\npermissions: {}\n"));
    assert!(!text.contains("pull_request_target"));

    let check = job(&text, "test-integrity");
    assert!(check.contains("\n    name: Test integrity\n"), "{check}");
    assert!(check.contains("      contents: read"), "{check}");
    assert!(check.contains("      pull-requests: read"), "{check}");
    assert!(
        !check.contains(": write"),
        "check job must stay read-only:\n{check}"
    );
    assert!(check.contains("approval"), "{check}");
    assert!(
        check.contains("merge-group-pr \"$MERGE_GROUP_HEAD_REF\" --base"),
        "merge_group check must validate single-PR group:\n{check}"
    );
    assert!(check.contains("fence"), "{check}");

    let label = job(&text, "label");
    assert!(
        !label.contains("actions/checkout"),
        "label job must not check out PR code:\n{label}"
    );
    let label_perms = label
        .split("\n    permissions:\n")
        .nth(1)
        .and_then(|rest| rest.split("\n    steps:").next())
        .expect("label job declares permissions");
    let perm_lines: Vec<&str> = label_perms
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert_eq!(perm_lines, vec!["pull-requests: write"]);
    assert!(
        label.contains("github.event.pull_request.head.repo.full_name != github.repository"),
        "label job must skip forks:\n{label}"
    );
    assert!(
        label.contains("github.actor == 'dependabot[bot]'"),
        "label job must skip dependabot:\n{label}"
    );
    assert!(
        label.contains("HTTP 403"),
        "label job must tolerate HTTP 403:\n{label}"
    );
    assert!(
        label.contains("HTTP 422"),
        "label job must tolerate HTTP 422:\n{label}"
    );
    assert!(
        !label.contains("DELETE"),
        "label job must never remove tier-2:\n{label}"
    );

    let mut action_refs = 0;
    for line in text.lines() {
        if let Some(after) = line
            .trim()
            .strip_prefix("uses: ")
            .or_else(|| line.trim().strip_prefix("- uses: "))
        {
            let reference = after.split_whitespace().next().unwrap_or("");
            let (_, sha) = reference
                .split_once('@')
                .unwrap_or_else(|| panic!("unpinned action: {reference}"));
            assert!(
                sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "action not pinned to 40-char hex SHA: {reference}"
            );
            action_refs += 1;
        }
    }
    assert!(
        action_refs >= 2,
        "expected pinned actions in test-integrity.yml"
    );
}

struct Approval<'a> {
    event: &'a str,
    head_ref: String,
    head_sha: String,
    head_repo: &'a str,
    base_ref: &'a str,
    compare: &'a str,
    trunk_ref: &'a str,
}

const TRUNK_BRANCH_SHA: &str = "abcdef0123456789abcdef0123456789abcdef01";
const TRUNK_REF_LOOKUP_FAILS: &str = "fail";

fn run_approval_step(repo: &Repo, base: &str, group: &str, a: &Approval) -> (bool, String, String) {
    approval_step_with_reviews(repo, base, group, a, "0", serde_json::json!([]))
}

fn approval_step_with_reviews(
    repo: &Repo,
    base: &str,
    group: &str,
    a: &Approval,
    ahead: &str,
    reviews: serde_json::Value,
) -> (bool, String, String) {
    let text = workflow("test-integrity.yml");
    let step = steps(&job(&text, "test-integrity"))
        .into_iter()
        .find(|step| step.contains("name: Require human approval for findings\n"))
        .expect("test-integrity requires approval for findings");
    let script: String = step
        .split_once("        run: |\n")
        .expect("the step runs a script")
        .1
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let temp = repo.0.join("runner-temp");
    let bin = temp.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(temp.join("test-integrity-findings.txt"), "a flagged test\n").unwrap();
    let log = temp.join("gh.log");
    let root = temp.join("base");
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(
        root.join("scripts/gate-checks.sh"),
        format!(
            "[ \"$1\" = test-integrity ] || exit 9\nshift\necho \"gate-checks $1\" >> '{log}'\ncase \"$1\" in\n  fence) cat \"$2\" ;;\n  merge-group-pr) echo 7 ;;\n  approval) exec \"$CHECKER\" test-integrity \"$@\" ;;\n  *) exit 9 ;;\nesac\n",
            log = log.display()
        ),
    )
    .unwrap();
    let pr = format!(
        r#"{{"head":{{"sha":"{}","ref":"{}","repo":{{"full_name":"{}"}}}},"base":{{"ref":"{}"}},"user":{{"login":"owner"}}}}"#,
        a.head_sha, a.head_ref, a.head_repo, a.base_ref
    );
    fs::write(temp.join("pr-fixture.json"), pr).unwrap();
    fs::write(temp.join("reviews-fixture.json"), reviews.to_string()).unwrap();
    support::write_executable(
        bin.join("gh"),
        format!(
            "#!/bin/sh\necho \"$*\" >> '{log}'\ncase \"$*\" in\n  *pulls/7/reviews*) cat '{reviews}' ;;\n  *pulls/7*) cat '{pr}' ;;\n  *repos/acme/shop/git/ref/heads/trunk*) [ '{trunk_ref}' = '{fails}' ] && exit 1; echo '{trunk_ref}' ;;\n  *repos/acme/shop/compare/{trunk_sha}...*) echo '{compare}' ;;\n  *) echo \"unexpected gh call: $*\" >&2; exit 1 ;;\nesac\n",
            log = log.display(),
            reviews = temp.join("reviews-fixture.json").display(),
            pr = temp.join("pr-fixture.json").display(),
            compare = a.compare,
            trunk_ref = a.trunk_ref,
            fails = TRUNK_REF_LOOKUP_FAILS,
            trunk_sha = TRUNK_BRANCH_SHA,
        ),
    );
    let summary = temp.join("summary");
    let pull_request = a.event != "merge_group";
    let pick = |value: &str| {
        if pull_request {
            value.to_owned()
        } else {
            String::new()
        }
    };
    let out = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .current_dir(&repo.0)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .env("RUNNER_TEMP", &temp)
        .env("GITHUB_STEP_SUMMARY", &summary)
        .env("GH_REPO", "acme/shop")
        .env("EVENT_NAME", a.event)
        .env("PR", pick("7"))
        .env("PR_HEAD_SHA", pick(&a.head_sha))
        .env("PR_AUTHOR", pick("owner"))
        .env("PR_HEAD_REF", pick(&a.head_ref))
        .env("PR_HEAD_REPO", pick(a.head_repo))
        .env("PR_BASE_REF", pick(a.base_ref))
        .env("DEFAULT_BRANCH", "main")
        .env("BASE_SHA", base)
        .env("MERGE_GROUP_BASE_SHA", if pull_request { "" } else { base })
        .env(
            "MERGE_GROUP_HEAD_SHA",
            if pull_request { "" } else { group },
        )
        .env(
            "MERGE_GROUP_HEAD_REF",
            if pull_request {
                String::new()
            } else {
                format!("refs/heads/gh-readonly-queue/main/pr-7-{base}")
            },
        )
        .env("AHEAD", ahead)
        .env("CHECKER", support::gate_checks())
        .env("COUNT", "1")
        .env("ROOT", &root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let written = fs::read_to_string(&summary).unwrap_or_default();
    let calls = fs::read_to_string(&log).unwrap_or_default();
    let _ = fs::remove_dir_all(&temp);
    (
        out.status.success(),
        format!(
            "{written}{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        calls,
    )
}

#[test]
fn test_integrity_runs_the_base_gate_checks_for_every_checker_call() {
    let repo = Repo::new();
    fs::create_dir_all(repo.0.join(".langspan")).unwrap();
    fs::write(repo.0.join(".langspan/land.json"), r#"{"onto": "trunk"}"#).unwrap();
    let base = repo.commit("README");
    let head = repo.commit("tests/changed.rs");
    let plain = Approval {
        event: "pull_request",
        head_ref: "feature".into(),
        head_sha: head.clone(),
        head_repo: "acme/shop",
        base_ref: "main",
        compare: "behind",
        trunk_ref: TRUNK_BRANCH_SHA,
    };
    let (ok, summary, calls) = run_approval_step(&repo, &base, &head, &plain);
    assert!(!ok, "{summary}");
    assert!(
        summary.contains("failing until a collaborator"),
        "{summary}"
    );
    assert!(summary.contains("a flagged test"), "{summary}");
    assert!(calls.contains("gate-checks approval\n"), "{calls}");
    assert!(calls.contains("gate-checks fence\n"), "{calls}");
}

#[test]
fn test_integrity_clears_a_promotion_only_when_its_head_is_already_on_trunk() {
    let repo = Repo::new();
    fs::create_dir_all(repo.0.join(".langspan")).unwrap();
    fs::write(repo.0.join(".langspan/land.json"), r#"{"onto": "trunk"}"#).unwrap();
    let base = repo.commit("README");
    let promoted = repo.commit("tests/landed.rs");
    support::git(&repo.0, &["checkout", "-q", "--detach", &base]);
    support::git(&repo.0, &["merge", "-q", "--no-ff", "--no-edit", &promoted]);
    let group = support::git(&repo.0, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let other = repo.commit("tests/other.rs");
    let promotion = |event, compare| Approval {
        event,
        head_ref: format!("promote/{promoted}"),
        head_sha: promoted.clone(),
        head_repo: "acme/shop",
        base_ref: "main",
        compare,
        trunk_ref: TRUNK_BRANCH_SHA,
    };

    for compare in ["behind", "identical"] {
        let (ok, summary, calls) =
            run_approval_step(&repo, &base, &group, &promotion("pull_request", compare));
        assert!(ok, "{summary}");
        assert!(summary.contains("already on `trunk`"), "{summary}");
        assert!(
            calls.contains("api repos/acme/shop/git/ref/heads/trunk --jq .object.sha"),
            "{calls}"
        );
        assert!(
            calls.contains(&format!(
                "repos/acme/shop/compare/{TRUNK_BRANCH_SHA}...{promoted}"
            )),
            "{calls}"
        );
        assert!(!calls.contains("/reviews"), "{calls}");
    }
    let short = Approval {
        head_ref: format!("promote/{}", &promoted[..12]),
        ..promotion("pull_request_review", "behind")
    };
    let (ok, summary, _) = run_approval_step(&repo, &base, &group, &short);
    assert!(ok, "{summary}");
    let (ok, summary, calls) =
        run_approval_step(&repo, &base, &group, &promotion("merge_group", "behind"));
    assert!(ok, "{summary}{calls}");
    assert!(summary.contains("already on `trunk`"), "{summary}");

    for compare in ["ahead", "diverged", ""] {
        let (ok, summary, calls) =
            run_approval_step(&repo, &base, &group, &promotion("pull_request", compare));
        assert!(!ok, "{compare}: {summary}");
        assert!(calls.contains("/reviews"), "{calls}");
    }
    for trunk_ref in [TRUNK_REF_LOOKUP_FAILS, "", "null", "trunk", &promoted[..12]] {
        let unresolved = Approval {
            trunk_ref,
            ..promotion("pull_request", "behind")
        };
        let (ok, summary, calls) = run_approval_step(&repo, &base, &group, &unresolved);
        assert!(!ok, "{trunk_ref:?}: {summary}");
        assert!(!calls.contains("/compare/"), "{calls}");
        assert!(calls.contains("/reviews"), "{calls}");
    }
    let unrelated = [
        Approval {
            head_ref: format!("promote/{other}"),
            ..promotion("pull_request", "behind")
        },
        Approval {
            head_repo: "fork/shop",
            ..promotion("pull_request", "behind")
        },
        Approval {
            base_ref: "trunk",
            ..promotion("pull_request", "behind")
        },
        Approval {
            head_ref: "release-please--branches--main--components--langspan".into(),
            ..promotion("pull_request", "behind")
        },
        Approval {
            head_ref: format!("promote/{promoted}-x"),
            ..promotion("pull_request", "behind")
        },
    ];
    for approval in &unrelated {
        let (ok, summary, calls) = run_approval_step(&repo, &base, &group, approval);
        assert!(!ok, "{}: {summary}", approval.head_ref);
        assert!(!calls.contains("/compare/"), "{calls}");
    }
    let merge_group_merging_another_head = Approval {
        head_ref: format!("promote/{other}"),
        head_sha: other.clone(),
        ..promotion("merge_group", "behind")
    };
    let (ok, summary, calls) =
        run_approval_step(&repo, &base, &group, &merge_group_merging_another_head);
    assert!(!ok, "{summary}");
    assert!(!calls.contains("/compare/"), "{calls}");
}

#[test]
fn an_approval_on_the_last_pull_request_cannot_clear_findings_queued_ahead() {
    let repo = Repo::new();
    let base = repo.commit("base");
    let group = repo.commit("group");
    let pr = Approval {
        event: "merge_group",
        head_ref: "feature".into(),
        head_sha: group.clone(),
        head_repo: "acme/shop",
        base_ref: "main",
        compare: "behind",
        trunk_ref: TRUNK_BRANCH_SHA,
    };
    let reviews = serde_json::json!([[{"commit_id": group, "state": "APPROVED",
        "author_association": "MEMBER", "user": {"type": "User", "login": "reviewer"}}]]);
    for ahead in ["0", "2", "invalid"] {
        let (ok, summary, calls) =
            approval_step_with_reviews(&repo, &base, &group, &pr, ahead, reviews.clone());
        assert_eq!(ok, ahead == "0", "ahead={ahead}: {summary}{calls}");
        assert_eq!(calls.contains("/reviews"), ahead == "0", "{calls}");
        if ahead == "2" {
            assert!(
                summary.contains("2 finding(s) belong to pull requests queued ahead"),
                "{summary}"
            );
        }
    }
}

#[test]
fn a_queued_squash_promotion_clears_only_its_own_findings() {
    let script = step_script(
        "test-integrity.yml",
        "name: Require human approval for findings",
    );
    let (_, body) = script.split_once("promoted_from_trunk() {").unwrap();
    let (body, _) = body.split_once("\n}").unwrap();
    let script =
        format!("set -euo pipefail\npromoted_from_trunk() {{{body}\n}}\npromoted_from_trunk");
    let repo = Repo::new();
    fs::create_dir(repo.0.join(".langspan")).unwrap();
    fs::write(repo.0.join(".langspan/land.json"), r#"{"onto":"trunk"}"#).unwrap();
    let base = repo.commit("base");
    let promoted = repo.commit("promoted");
    support::git(
        &repo.0,
        &["commit", "--amend", "-qm", "first-entry promotion"],
    );
    let single = support::git(&repo.0, &["rev-parse", "HEAD"]);
    support::git(&repo.0, &["checkout", "-q", "--detach", &base]);
    let first = repo.commit("first");
    support::git(&repo.0, &["merge", "--squash", &promoted]);
    support::git(&repo.0, &["commit", "-qm", "queued promotion"]);
    let second = support::git(&repo.0, &["rev-parse", "HEAD"]);
    support::git(&repo.0, &["reset", "--soft", &first]);
    let widened = repo.commit("extra");
    support::write_executable(
        repo.0.join("gh"),
        r#"#!/bin/sh
case "$2" in
  repos/acme/shop/git/ref/heads/trunk) echo "$PR_HEAD_SHA" ;;
  repos/acme/shop/compare/"$PR_HEAD_SHA"..."$PR_HEAD_SHA") echo identical ;;
  *) exit 2 ;;
esac
"#,
    );
    for (head, ahead, expected) in [
        (second.trim(), "0", true),
        (second.trim(), "1", false),
        (&widened, "0", false),
        (single.trim(), "0", true),
    ] {
        let out = Command::new("bash")
            .args(["-c", &script])
            .current_dir(&repo.0)
            .env(
                "PATH",
                format!("{}:{}", repo.0.display(), std::env::var("PATH").unwrap()),
            )
            .env("EVENT_NAME", "merge_group")
            .env("AHEAD", ahead)
            .env("MERGE_GROUP_BASE_SHA", &base)
            .env("MERGE_GROUP_HEAD_SHA", head)
            .env("BASE_SHA", &base)
            .env("PR_HEAD_SHA", &promoted)
            .env("PR_HEAD_REF", format!("promote/{promoted}"))
            .env("PR_HEAD_REPO", "acme/shop")
            .env("GH_REPO", "acme/shop")
            .env("DEFAULT_BRANCH", "main")
            .env("PR_BASE_REF", "main")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(if expected { 0 } else { 1 }),
            "head={head} ahead={ahead}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn prune_landed_branches_writes_only_contents_reads_pull_requests_and_runs_no_python() {
    let text = workflow("prune-landed-branches.yml");
    assert!(text.contains("\non:\n  schedule:\n"), "{text}");
    assert!(
        text.contains(
            "  workflow_dispatch:\n    inputs:\n      dry_run:\n        description: List the branches that would be deleted, without deleting them\n        type: boolean\n        default: true\n"
        ),
        "{text}"
    );
    assert!(text.contains("\npermissions: {}\n"), "{text}");
    let prune = job(&text, "prune");
    assert!(
        prune.contains(
            "    permissions:\n      contents: write # delete branch refs through the API\n      pull-requests: read # skip a branch an open pull request uses\n    steps:\n"
        ),
        "{prune}"
    );
    assert_eq!(text.matches("permissions:").count(), 2, "{text}");
    assert!(prune.contains("    if: github.repository == 'Langspan/LangSpan.dev'\n"));
    assert!(prune.contains("    timeout-minutes: 15\n"));
    assert!(prune.contains("          persist-credentials: false\n"));
    assert!(!text.to_lowercase().contains("python"), "{text}");
    for guard in [
        "HEAD | trunk | main | cla-signatures | dependabot/*) continue ;;",
        "cutoff=$(( $(date +%s) - 86400 ))",
        "cherry=$(git cherry origin/main \"$tip\")",
        "if [ \"$on_main\" -lt 1 ] || [ \"$off_main\" -ne 0 ]; then",
        "if [ -n \"$(git rev-list --merges \"origin/main..$tip\")\" ]; then",
        "gh pr list --state open --head \"$branch\" --json number --jq length",
        "line=\"DELETED $branch $tip\"",
        "MAX_DELETIONS: 25\n",
        "if [ \"$deleted\" -ge \"$MAX_DELETIONS\" ]; then",
        ">> \"$GITHUB_STEP_SUMMARY\"",
    ] {
        assert!(prune.contains(guard), "prune lacks the guard {guard}");
    }
}

fn prune_git(dir: &Path, args: &[&str], date: i64) -> String {
    let stamp = format!("@{date} +0000");
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Prune",
            "-c",
            "user.email=prune@example.invalid",
        ])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", &stamp)
        .env("GIT_COMMITTER_DATE", &stamp)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn prune_commit(dir: &Path, name: &str, date: i64) -> String {
    fs::write(dir.join(name), format!("{name}\n")).unwrap();
    prune_git(dir, &["add", name], date);
    prune_git(dir, &["commit", "-q", "-m", name], date);
    prune_git(dir, &["rev-parse", "HEAD"], date)
}

#[test]
fn prune_landed_branches_deletes_only_old_branches_whose_every_commit_is_on_main() {
    let text = workflow("prune-landed-branches.yml");
    let prune = job(&text, "prune");
    let (_, after_run) = prune
        .split_once("        run: |\n")
        .expect("the prune job has a run block");
    let script: String = after_run
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let (old, fresh) = (now - 3 * 86400, now - 60);
    let base = support::scratch_dir("ls-prune-landed");
    let work = base.join("work");
    fs::create_dir_all(&work).unwrap();
    prune_git(&work, &["init", "-q"], old);
    prune_commit(&work, "base", old);

    let mut tips = std::collections::BTreeMap::new();
    let mut landed_on_main = Vec::new();
    for (branch, date, commits) in [
        ("landed", old, &["landed"][..]),
        ("landed-too", old, &["landed-too"][..]),
        ("fresh", fresh, &["fresh"][..]),
        ("unlanded", old, &["unlanded"][..]),
        ("partial", old, &["partial-on", "partial-off"][..]),
        ("dependabot/cargo/x", old, &["bot"][..]),
        ("trunk", old, &["trunk"][..]),
        ("cla-signatures", old, &["cla"][..]),
        ("has-pr", old, &["has-pr"][..]),
        ("is-base", old, &["is-base"][..]),
        ("moved", old, &["moved"][..]),
        ("empty", old, &[][..]),
    ] {
        prune_git(&work, &["checkout", "-q", "-b", branch, "main"], date);
        for name in commits {
            let sha = prune_commit(&work, name, date);
            if *name != "unlanded" && *name != "partial-off" {
                landed_on_main.push(sha);
            }
        }
        tips.insert(branch, prune_git(&work, &["rev-parse", "HEAD"], date));
    }
    prune_git(&work, &["checkout", "-q", "--detach", "main"], old);
    let side = prune_commit(&work, "merged-side", old);
    prune_git(&work, &["checkout", "-q", "-b", "merged", "main"], old);
    let mainline = prune_commit(&work, "merged-mainline", old);
    prune_git(&work, &["merge", "--no-ff", "--no-commit", &side], old);
    fs::write(work.join("merged-unlanded"), "only in the merge\n").unwrap();
    prune_git(&work, &["add", "merged-unlanded"], old);
    prune_git(
        &work,
        &["commit", "-q", "-m", "merge with new content"],
        old,
    );
    landed_on_main.extend([side, mainline]);
    prune_git(&work, &["checkout", "-q", "main"], old);
    for sha in &landed_on_main {
        prune_git(&work, &["cherry-pick", sha], old + 60);
    }
    let origin = base.join("origin.git");
    prune_git(
        &base,
        &[
            "clone",
            "-q",
            "--bare",
            work.to_str().unwrap(),
            "origin.git",
        ],
        old,
    );
    prune_git(
        &base,
        &[
            "clone",
            "-q",
            "--branch",
            "main",
            origin.to_str().unwrap(),
            "checkout",
        ],
        old,
    );

    let fake_gh = r#"#!/bin/sh
set -eu
case "$1 $2" in
  "pr list")
    case "$5:$6" in
      --head:has-pr | --base:is-base) echo 1 ;;
      *) echo 0 ;;
    esac ;;
  "api repos/Langspan/LangSpan.dev/git/ref/heads/moved")
    echo ffffffffffffffffffffffffffffffffffffffff ;;
  "api repos/Langspan/LangSpan.dev/git/ref/heads/"*)
    git -C "$ORIGIN" rev-parse "refs/heads/${2#repos/Langspan/LangSpan.dev/git/ref/heads/}" ;;
  "api --method")
    echo "$3 $4" >> "$FAKE_LOG" ;;
  *)
    echo "stub gh: unexpected $*" >&2
    exit 1 ;;
esac
"#;
    fs::create_dir_all(base.join("bin")).unwrap();
    support::write_executable(base.join("bin/gh"), fake_gh);
    let path = format!(
        "{}:{}",
        base.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let run = |dry_run: &str, cap: &str| {
        let (log, summary) = (base.join("gh.log"), base.join("summary.md"));
        let _ = fs::remove_file(&log);
        let _ = fs::remove_file(&summary);
        let out = Command::new("bash")
            .args(["-c", &script])
            .current_dir(base.join("checkout"))
            .env("PATH", &path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GH_REPO", "Langspan/LangSpan.dev")
            .env("GH_TOKEN", "dummy")
            .env("DRY_RUN", dry_run)
            .env("MAX_DELETIONS", cap)
            .env("ORIGIN", &origin)
            .env("FAKE_LOG", &log)
            .env("GITHUB_STEP_SUMMARY", &summary)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        (
            String::from_utf8(out.stdout).unwrap(),
            fs::read_to_string(&log).unwrap_or_default(),
            fs::read_to_string(&summary).unwrap(),
        )
    };
    let (landed, landed_too, moved) = (&tips["landed"], &tips["landed-too"], &tips["moved"]);

    let (stdout, deletions, summary) = run("false", "25");
    assert_eq!(
        stdout,
        format!(
            "DELETED landed {landed}\nDELETED landed-too {landed_too}\nSKIPPED moved: it moved from {moved} to {}\n",
            "f".repeat(40)
        )
    );
    assert_eq!(
        deletions,
        "DELETE repos/Langspan/LangSpan.dev/git/refs/heads/landed\nDELETE repos/Langspan/LangSpan.dev/git/refs/heads/landed-too\n"
    );
    assert!(
        summary.starts_with(
            "## Prune landed branches\n\nDry run: false\n\nA branch landed by fast-forward shows nothing in `git cherry`, so it is never deleted here; delete it by hand.\n\n"
        ),
        "{summary}"
    );
    assert!(
        summary.ends_with(&format!("- `DELETED landed-too {landed_too}`\n")),
        "{summary}"
    );

    let (stdout, deletions, summary) = run("false", "1");
    let cap = "STOPPED at the cap of 1 deletions a run; the next run takes the rest";
    assert_eq!(stdout, format!("DELETED landed {landed}\n{cap}\n"));
    assert_eq!(
        deletions,
        "DELETE repos/Langspan/LangSpan.dev/git/refs/heads/landed\n"
    );
    assert!(
        summary.ends_with(&format!("- `DELETED landed {landed}`\n- {cap}\n")),
        "{summary}"
    );

    let (stdout, deletions, summary) = run("true", "25");
    assert!(
        stdout.starts_with(&format!("WOULD DELETE landed {landed}\n")),
        "{stdout}"
    );
    assert_eq!(deletions, "");
    assert!(
        summary.ends_with(&format!("- `WOULD DELETE landed-too {landed_too}`\n")),
        "{summary}"
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn every_job_that_reads_the_release_app_key_runs_in_a_main_only_environment() {
    let mut readers = Vec::new();
    let mut wrong = Vec::new();
    let mut names: Vec<_> = fs::read_dir(root().join(".github/workflows"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".yml") || name.ends_with(".yaml"))
        .collect();
    names.sort();
    for name in &names {
        let wanted = if name == "next.yml" {
            "next"
        } else {
            "release"
        };
        let text = workflow(name);
        let (_, jobs) = text.split_once("\njobs:\n").expect("a jobs map");
        let ids = jobs.lines().filter_map(|line| {
            line.strip_prefix("  ")
                .and_then(|rest| rest.strip_suffix(':'))
                .filter(|id| !id.starts_with([' ', '#']))
        });
        for id in ids {
            let body = job(&text, id);
            if !body.contains("secrets.RELEASE_APP_") {
                continue;
            }
            readers.push(format!("{name} {id}"));
            if !body.contains(&format!("\n    environment: {wanted}\n")) {
                wrong.push(format!("{name} {id} lacks `environment: {wanted}`"));
            }
        }
    }
    assert_eq!(readers.len(), 6, "{readers:?}");
    assert!(
        wrong.is_empty(),
        "issue #1456: the release app's key lives only in main-limited environments:\n{}",
        wrong.join("\n")
    );
}

const TRAIN_NEXT: &str = "0.56.1-next.20261201000000.abcdef0";

const TRAIN_FAKE_NPM: &str = r#"#!/bin/sh
case "$*" in
  *dist-tags.latest*) printf '%s\n' 0.56.0 ;;
  *dist-tags.next*) printf '%s\n' "$STUB_NEXT" ;;
  *) echo "unexpected npm $*" >&2; exit 1 ;;
esac
"#;

const TRAIN_FAKE_GH: &str = r##"#!/bin/sh
what="$1 $2"
filter=.
label=
for arg in "$@"; do
  case "$prev" in --jq) filter=$arg ;; --label) label=$arg ;; esac
  prev=$arg
done
if [ -n "${STUB_FAIL:-}" ]; then
  case "$*" in *"$STUB_FAIL"*) echo "gh: HTTP 502 for $*" >&2; exit 1 ;; esac
fi
case "$what" in
  "issue list")
    json=$(printf '%s\n' "${STUB_ISSUES:-[]}" |
      jq -c --arg label "$label" '[.[] | select($label == "" or any(.labels[]; .name == $label))]') ;;
  api\ *"/actions/workflows/"*)
    soak="{\"workflow_runs\":[{\"event\":\"${STUB_SOAK_EVENT:-schedule}\",\"conclusion\":\"success\"}]}"
    case "$*" in *"${STUB_UNSOAKED:-none}"*) json='{"workflow_runs":[]}' ;; *) json=$soak ;; esac ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
printf '%s\n' "$json" | jq -r "$filter"
"##;

fn train_gates_script() -> String {
    read(".github/latest-train/gates.sh")
}

struct TrainRepo {
    repo: Repo,
    bin: PathBuf,
    soaked: String,
}

impl TrainRepo {
    fn new() -> TrainRepo {
        TrainRepo::with_soaked_commit("feat: a user-facing change")
    }

    fn with_soaked_commit(message: &str) -> TrainRepo {
        let repo = Repo::new();
        let policy = r#"{"workflow":"check.yml","hosted_policy":["tools/gate-checks"]}"#;
        let train_gates = train_gates_script();
        for (path, text) in [
            (".langspan/promotion.json", policy),
            (
                "scripts/green-sha.sh",
                "#!/usr/bin/env bash\necho \"${STUB_GREEN:-true}\"\n",
            ),
            ("train-gates.sh", train_gates.as_str()),
        ] {
            let file = repo.0.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        train_commit(&repo, "chore(main): release 0.56.0");
        support::git(&repo.0, &["tag", "v0.56.0"]);
        fs::write(repo.0.join("src.rs"), message).unwrap();
        let soaked = train_commit(&repo, message);
        support::git(&repo.0, &["tag", &format!("v{TRAIN_NEXT}")]);
        let bin = repo.0.with_extension("bin");
        fs::create_dir_all(&bin).unwrap();
        for (name, script) in [("npm", TRAIN_FAKE_NPM), ("gh", TRAIN_FAKE_GH)] {
            support::write_prewarmed_executable(bin.join(name), script);
        }
        TrainRepo { repo, bin, soaked }
    }

    fn land(&self, path: &str, message: &str) -> String {
        let file = self.repo.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, message).unwrap();
        train_commit(&self.repo, message)
    }

    fn run(&self, env: &[(&str, &str)]) -> (std::process::Output, Vec<(String, String)>) {
        let output = self.repo.0.with_extension("github-output");
        let _ = fs::remove_file(&output);
        let mut command = Command::new("bash");
        command
            .arg("train-gates.sh")
            .current_dir(&self.repo.0)
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()))
            .env("GITHUB_OUTPUT", &output)
            .env("GH_REPO", "o/r")
            .env("STUB_NEXT", TRAIN_NEXT)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        for (key, value) in env {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        let written = fs::read_to_string(&output).unwrap_or_default();
        let values = written
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        (out, values)
    }

    fn verdict(&self, env: &[(&str, &str)]) -> (String, String) {
        let (out, values) = self.run(env);
        assert!(out.status.success(), "the train's gates failed: {out:?}");
        (
            last(&values, "ready").to_owned(),
            last(&values, "reason").to_owned(),
        )
    }
}

impl Drop for TrainRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.bin);
    }
}

fn train_commit(repo: &Repo, message: &str) -> String {
    support::git(&repo.0, &["add", "."]);
    let file = repo.0.join(".git").join("TRAIN_MESSAGE");
    fs::write(&file, message).unwrap();
    support::git(
        &repo.0,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qF",
            file.to_str().unwrap(),
        ],
    );
    support::git(&repo.0, &["rev-parse", "HEAD"])
        .trim()
        .to_owned()
}

#[test]
fn the_train_reports_the_soaked_next_and_latest_versions() {
    let train = TrainRepo::new();
    let (out, values) = train.run(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(last(&values, "ready"), "true", "{values:?}");
    assert_eq!(last(&values, "next"), TRAIN_NEXT);
    assert_eq!(last(&values, "latest"), "0.56.0");
    assert!(!values.iter().any(|(key, _)| key == "pr" || key == "head"));
    assert_eq!(last(&values, "soaked"), train.soaked);
    assert!(last(&values, "reason").contains("1 releasable commit"));
}

#[test]
fn the_train_may_carry_non_releasable_commits_landed_after_next() {
    let train = TrainRepo::new();
    train.land("docs/a.md", "docs: a note");
    train.land("tests/a.rs", "test: a check");
    assert_eq!(train.verdict(&[]).0, "true");
}

#[test]
fn each_train_gate_stops_the_train_with_its_reason() {
    let train = TrainRepo::new();
    let paused =
        r#"[{"number":5,"title":"@latest train paused: post-publish check failed","labels":[]}]"#;
    let red = r#"[{"number":6,"title":"main-red: macOS checks failing on main","labels":[{"name":"main-red"}]}]"#;
    let blocker = r#"[{"number":9,"title":"npm tarball misses a file","labels":[{"name":"bug"},{"name":"release-blocker"}]}]"#;
    for (env, reason) in [
        (vec![("STUB_ISSUES", paused)], "kill switch is on: issue #5"),
        (vec![("STUB_ISSUES", red)], "main-red issue is open: #6"),
        (
            vec![("STUB_ISSUES", blocker)],
            "an open release-blocker issue blocks a release: #9",
        ),
        (
            vec![("STUB_UNSOAKED", "dst-nightly.yml")],
            "has not soaked in dst-nightly.yml",
        ),
        (
            vec![("STUB_UNSOAKED", "fuzz.yml")],
            "has not soaked in fuzz.yml",
        ),
        (
            vec![("STUB_UNSOAKED", "load.yml")],
            "has not soaked in load.yml",
        ),
        (
            vec![("STUB_SOAK_EVENT", "pull_request")],
            "has not soaked in dst-nightly.yml fuzz.yml load.yml",
        ),
        (vec![("STUB_GREEN", "false")], "lacks green Rust checks"),
    ] {
        let (ready, said) = train.verdict(&env);
        assert_eq!(ready, "false", "{env:?}");
        assert!(said.contains(reason), "{env:?}: {said}");
    }
}

#[test]
fn a_priority_label_alone_never_stops_the_train_and_main_red_is_read_from_its_label() {
    let train = TrainRepo::new();
    let priorities = r#"[
      {"number":1249,"title":"Shared build cache","labels":[{"name":"roadmap"},{"name":"P0"}]},
      {"number":1456,"title":"Agent identity","labels":[{"name":"security"},{"name":"P1"}]},
      {"number":1481,"title":"Release fails","labels":[{"name":"bug"},{"name":"P1"}]},
      {"number":3,"title":"Main-red: an old title with no label","labels":[]}
    ]"#;
    let (ready, said) = train.verdict(&[("STUB_ISSUES", priorities)]);
    assert_eq!(
        ready, "true",
        "roadmap and setup issues carry P0 and P1 too; only release-blocker and the main-red label stop the train: {said}"
    );
}

#[test]
fn a_next_with_nothing_releasable_or_a_breaking_change_does_not_ride_the_train() {
    for (message, reason) in [
        ("chore: tidy", "holds no feat, fix, perf or deps commit"),
        ("feat!: drop the old flag", "breaking change"),
        (
            "fix: a fix\n\nBREAKING CHANGE: the store moved",
            "breaking change",
        ),
    ] {
        let train = TrainRepo::with_soaked_commit(message);
        let (ready, said) = train.verdict(&[]);
        assert_eq!(ready, "false", "{message}");
        assert!(said.contains(reason), "{message}: {said}");
    }
}

#[test]
fn later_features_and_breaking_changes_leave_the_train_ready_on_soaked_next() {
    let train = TrainRepo::new();
    for message in ["feat: another feature", "refactor!: remove an API"] {
        train.land("src/b.rs", message);
        let (out, values) = train.run(&[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(last(&values, "ready"), "true", "{values:?}");
        assert_eq!(last(&values, "soaked"), train.soaked);
    }
}

#[test]
fn a_hosted_policy_change_between_next_and_main_stops_the_train() {
    let train = TrainRepo::new();
    train.land("tools/gate-checks/x", "ci: change a hosted gate");
    let (ready, said) = train.verdict(&[]);
    assert_eq!(ready, "false");
    assert!(said.contains("hosted policy changed after @next"), "{said}");
}

#[test]
fn a_breaking_change_is_caught_however_long_the_history_behind_it() {
    let train = TrainRepo::new();
    let long = format!(
        "docs: a long note\n\n{}",
        "a line of notes\n".repeat(20_000)
    );
    train.land("docs/long.md", &long);
    train.land("src/c.rs", "refactor!: a breaking change");
    support::git(&train.repo.0, &["tag", "-f", &format!("v{TRAIN_NEXT}")]);
    let (ready, said) = train.verdict(&[]);
    assert_eq!(ready, "false", "{said}");
    assert!(said.contains("a breaking change is in"), "{said}");
}

#[test]
fn a_latest_release_ahead_of_next_stops_the_train() {
    let train = TrainRepo::new();
    train.land("src/new.rs", "fix: released separately");
    support::git(&train.repo.0, &["tag", "-f", "v0.56.0"]);
    let (ready, said) = train.verdict(&[]);
    assert_eq!(ready, "false");
    assert!(said.contains("not ahead of @latest"), "{said}");
}

#[test]
fn a_failed_read_fails_the_train_and_never_says_ready() {
    let train = TrainRepo::new();
    for broken in ["issue list", "workflows/fuzz.yml"] {
        let (out, values) = train.run(&[("STUB_FAIL", broken)]);
        assert!(!out.status.success(), "{broken}: {out:?}");
        assert_ne!(last(&values, "ready"), "true", "{broken}");
    }
}

#[test]
fn the_latest_train_dispatches_only_live_on_main_and_pauses_on_a_failed_install() {
    let text = workflow("latest-train.yml");
    let evaluate = job(&text, "evaluate");
    assert!(evaluate.contains("MODE: ${{ vars.LATEST_TRAIN_MODE }}"));
    assert!(evaluate.contains(
        "if [ \"$MODE\" = live ] && [ \"$REF\" = refs/heads/main ] && [ \"$MANUAL_DRY_RUN\" != true ]; then"
    ));
    assert!(train_gates_script().starts_with("#!/usr/bin/env bash\nset -euo pipefail\n"));
    let promote = job(&text, "promote");
    assert!(promote.contains(
        "if: needs.evaluate.outputs.ready == 'true' && needs.evaluate.outputs.live == 'true'"
    ));
    assert!(!promote.contains("environment:"));
    assert!(!promote.contains("RELEASE_APP"));
    assert!(promote.contains("permissions:\n      actions: write\n    steps:"));
    assert!(promote.contains("GH_TOKEN: ${{ github.token }}"));
    assert!(promote.contains(r#"[[ "$SOAKED" =~ ^[0-9a-f]{40}$ ]]"#));
    for name in ["evaluate", "verify-latest", "kill-switch"] {
        assert!(!job(&text, name).contains("RELEASE_APP"), "{name}");
    }
    assert!(evaluate.contains("unsoaked: ${{ steps.gates.outputs.unsoaked }}"));
    let soak = job(&text, "soak");
    assert!(soak.contains("if: needs.evaluate.outputs.unsoaked != ''"));
    assert!(soak.contains("actions: write # dispatch the soak runs"));
    assert!(soak.contains("gh workflow run \"$workflow\" --ref \"v$NEXT\""));
    assert!(!soak.contains("RELEASE_APP"));
    let verify = job(&text, "verify-latest");
    assert!(verify.contains("github.event.workflow_run.conclusion == 'success'"));
    assert!(verify.contains("langspan demo"));
    let kill = job(&text, "kill-switch");
    assert!(kill.contains("if: failure() && needs.verify-latest.result == 'failure'"));
    assert!(kill.contains("title=\"@latest train paused: "));
    assert!(kill.contains("npm dist-tag add langspan@%s latest"));
    assert!(train_gates_script().contains("in:title \"@latest train paused\""));
}

#[test]
fn a_soak_run_dispatched_on_the_exact_next_commit_counts_and_a_missing_one_is_named_for_dispatch() {
    let train = TrainRepo::new();
    let (ready, _) = train.verdict(&[("STUB_SOAK_EVENT", "workflow_dispatch")]);
    assert_eq!(ready, "true");
    let (_, values) = train.run(&[("STUB_SOAK_EVENT", "push")]);
    assert_eq!(last(&values, "ready"), "false");
    assert_eq!(
        last(&values, "unsoaked"),
        "dst-nightly.yml fuzz.yml load.yml"
    );
    assert_eq!(last(&values, "next"), TRAIN_NEXT);
}

#[test]
fn train_dispatch_rechecks_the_input_and_tags_the_soaked_commit() {
    let release = job(&workflow("release.yml"), "release-please");
    for part in [
        "run: bash .github/latest-train/gates.sh",
        "SHA: ${{ inputs.sha }}",
        "READY: ${{ steps.train-gates.outputs.ready }}",
        "SOAKED: ${{ steps.train-gates.outputs.soaked }}",
        "LATEST_TRAIN_MODE: ${{ vars.LATEST_TRAIN_MODE }}",
        r#"[ "$READY" = true ] && [ "$LATEST_TRAIN_MODE" = live ] && [ "$SOAKED" = "$SHA" ]"#,
        "INPUT_TARGET-BRANCH=release-train/$SHA",
        "INPUT_SKIP-GITHUB-RELEASE=true",
        r#"-f ref="refs/tags/v$version" -f sha="$SHA""#,
        "      - id: rp\n        if: github.event_name == 'push'\n        env:\n          INPUT_TOKEN: ${{ steps.app-token.outputs.token }}\n        run: node release-please-action/dist/index.js",
    ] {
        assert!(release.contains(part), "missing {part}");
    }
    for line in release.lines().filter(|line| line.contains("inputs.sha")) {
        assert_eq!(line.trim(), "SHA: ${{ inputs.sha }}");
    }
    let validate = step_script(
        "release.yml",
        "      - name: Require a live train for the requested SHA\n",
    );
    let sha = "a".repeat(40);
    for (ready, mode, requested, permitted) in [
        ("true", "live", sha.as_str(), true),
        ("false", "live", sha.as_str(), false),
        ("true", "", sha.as_str(), false),
        (
            "true",
            "live",
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            false,
        ),
    ] {
        let out = Command::new("bash")
            .args(["-c", &validate])
            .env("SHA", requested)
            .env("SOAKED", &sha)
            .env("READY", ready)
            .env("LATEST_TRAIN_MODE", mode)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            permitted,
            "{ready} {mode} {requested}"
        );
    }
}

#[test]
fn the_release_build_stamps_a_stable_version() {
    let repo = Repo::new();
    let manifests = [
        (
            "Cargo.toml",
            "[package]\nname = \"langspan\"\nversion = \"1.0.0\"\n",
        ),
        (
            "Cargo.lock",
            "[[package]]\nname = \"langspan\"\nversion = \"1.0.0\"\n",
        ),
    ];
    for (file, text) in manifests {
        fs::write(repo.0.join(file), text).unwrap();
    }
    train_commit(&repo, "build: sample manifests");
    let temp = repo.0.join("runner");
    fs::create_dir(&temp).unwrap();
    let script = step_script(
        "release-build.yml",
        "      - name: Stamp the package version\n",
    );
    let out = Command::new("bash")
        .args(["-c", &script])
        .current_dir(&repo.0)
        .env("RUNNER_TEMP", temp)
        .env("TAG", "v1.1.0")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    for (file, original) in manifests {
        assert_eq!(
            fs::read_to_string(repo.0.join(file)).unwrap(),
            original.replace("1.0.0", "1.1.0")
        );
    }
}

#[test]
fn incident_guard_checks_closed_events_with_only_issue_write_access() {
    let text = workflow("incident-guard.yml");
    assert!(text.contains("\non:\n  issues:\n    types: [closed]\n"));
    assert!(text.contains("\npermissions: {}\n"));
    assert_eq!(
        workflow_write_scopes(&text),
        BTreeSet::from(["issues".into()])
    );
    let guard = job(&text, "incident-guard");
    for required in [
        "if: github.repository == 'Langspan/LangSpan.dev'",
        "contents: read",
        "issues: write",
        "ref: main",
        "persist-credentials: false",
        "ISSUE_TITLE: ${{ github.event.issue.title }}",
        "ISSUE_NUMBER: ${{ github.event.issue.number }}",
        "ISSUE_LABELS: ${{ toJSON(github.event.issue.labels.*.name) }}",
        "REPO: ${{ github.repository }}",
        "run: bash scripts/gate-checks.sh incident-guard",
    ] {
        assert!(guard.contains(required), "{required}");
    }
    for step in steps(&guard) {
        let mut in_env = false;
        for line in step.lines() {
            if !line.starts_with("          ") {
                in_env = line.trim() == "env:";
            }
            assert!(in_env || !line.contains("${{"), "{line}");
        }
    }
    assert!(job(&workflow("latest-train.yml"), "kill-switch").contains("Prevented-by:"));
}
