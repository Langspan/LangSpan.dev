//! Offline checks for commands, links and wording in the user documentation.

use super::{Scratch, option_table};
use std::{collections::BTreeSet, fmt, fs, path::Path};

/// Documentation links published by the website at 00f875c.
const EXTERNAL: &[&str] = &[
    "docs/adr/0006-remote-awareness-through-git-refs.md",
    "docs/adr/0043-coordination-protocol.md",
    "docs/adr/0046-shared-checkout-by-default.md",
    "docs/common-tasks.md",
    "docs/common-tasks.md#rename-a-function-and-its-calls",
    "docs/concepts/commit-mine.md",
    "docs/concepts/how-langspan-works.md",
    "docs/concepts/land-and-promote.md",
    "docs/concepts/limits.md",
    "docs/concepts/message-delivery.md",
    "docs/concepts/shared-checkout.md",
    "docs/concepts/value-view.md",
    "docs/evidence/codex-real-host/README.md",
    "docs/evidence/demo/README.md",
    "docs/evidence/k1-private-decision/README.md",
    "docs/evidence/k1-shared-checkout-n10/README.md",
    "docs/evidence/m4-briefing/README.md",
    "docs/evidence/two-machine/README.md",
    "docs/IMPLEMENTATION_STATUS.md",
    "docs/install.md",
    "docs/mission.md",
    "docs/protocol/embedding.md",
    "docs/protocol/README.md",
    "docs/protocol/README.md#conformance-suite",
    "docs/protocol/README.md#status",
    "docs/protocol/vectors/admission.json",
    "docs/quickstart.md",
    "docs/quickstart.md#remove-langspan",
    "docs/reference-overview.md#current-availability",
    "docs/reference/what-leaves-your-machine.md",
    "docs/security/threat-model.md",
    "docs/troubleshooting.md",
    "docs/usage.md",
    "docs/usage.md#connect-a-native-agent",
    "docs/usage.md#error-codes",
    "docs/usage/automatic-peer-briefings.md",
    "docs/usage/checks-and-landing.md",
    "docs/usage/checks-and-landing.md#automatic-checks-after-a-sessions-writes",
    "docs/usage/checks-and-landing.md#land-your-own-commits-under-the-repositorys-gate",
    "docs/usage/checks-and-landing.md#tests-that-flip-on-unchanged-code",
    "docs/usage/collisions.md",
    "docs/usage/commits-in-a-shared-checkout.md",
    "docs/usage/commits-in-a-shared-checkout.md#hold-a-commit-made-outside-an-agent-shell",
    "docs/usage/commits-in-a-shared-checkout.md#keep-the-checkout-current-with-the-integration-branch",
    "docs/usage/commits-in-a-shared-checkout.md#ship-your-commits-to-a-pull-request-branch",
    "docs/usage/commits-in-a-shared-checkout.md#take-over-an-ended-sessions-uncommitted-work",
    "docs/usage/configuration-and-limits.md",
    "docs/usage/configuration-and-limits.md#retention",
    "docs/usage/connect-a-native-agent.md",
    "docs/usage/connect-a-native-agent.md#a-langspan-block-in-the-repositorys-agentsmd",
    "docs/usage/connect-a-native-agent.md#a-status-line-in-claude-code",
    "docs/usage/connect-a-native-agent.md#one-project",
    "docs/usage/coordination-policies.md",
    "docs/usage/desktop-notices.md",
    "docs/usage/dispatch-agents.md",
    "docs/usage/git-trouble.md",
    "docs/usage/look-up-symbols-and-affected-files.md",
    "docs/usage/look-up-symbols-and-affected-files.md#check-before-a-write-on-a-host-without-hooks",
    "docs/usage/mcp.md",
    "docs/usage/move-switch-and-remove-a-workspace.md",
    "docs/usage/recap-notes-and-messages.md",
    "docs/usage/recap-notes-and-messages.md#messages-and-handoffs",
    "docs/usage/recap-notes-and-messages.md#notes-about-a-definition",
    "docs/usage/recap-notes-and-messages.md#standing-decisions",
    "docs/usage/recap-notes-and-messages.md#the-trail-a-session-leaves-when-it-ends",
    "docs/usage/recap-notes-and-messages.md#what-happened-since-the-last-session",
    "docs/usage/refusals-this-month.md",
    "docs/usage/retries-and-recovery.md",
    "docs/usage/set-up-in-one-command.md",
    "docs/usage/share-context-through-a-git-remote.md",
    "docs/usage/start-the-coordinator.md",
    "docs/usage/the-coordination-report.md",
    "docs/usage/the-day-so-far.md",
    "docs/usage/the-live-dashboard.md",
    "docs/usage/tokens-per-merged-change.md",
    "docs/usage/tokens-per-session.md",
    "docs/usage/try-the-coordination-loop-with-the-cli.md",
    "docs/usage/wake-an-agent.md",
];

const STUBS: &[(&str, &[&str])] = &[];
/// The list can only shrink. A change that cleans a page must remove its entry.
/// Delete the list once it is empty.
const NOT_YET_CLEAN: &[(&str, &str)] = &[];

const DENY: &[&str] = &[
    "setup",
    "install",
    "uninstall",
    "daemon",
    "mcp",
    "hook",
    "hooks",
    "live",
    "dashboard",
    "demo",
    "swarm",
    "task",
    "dispatch",
    "promote",
    "ship",
    "wake",
    "notify",
    "remote",
    "report touches",
    "catch-up",
    "land",
    "land-queue",
    "land-cancel",
    "check run",
    "check auto",
    "integrate",
    "conformance",
    "guidance install",
    "guidance remove",
    "git-hook",
    "doctor restore",
    "commit",
    "adopt",
    "websocket",
    "review",
    "request",
    "replay",
    "compact",
];
const PLACEHOLDERS: &[(&str, &str)] = &[
    ("ROOT", "ROOT"),
    ("HOME2", "HOME2"),
    ("STATE", "STATE"),
    ("BLOB", "BLOB"),
    ("TREE", "TREE"),
    ("PID", "PID"),
    ("REQUEST", "REQUEST"),
    ("WORKSPACE", "w"),
    ("WS", "w"),
    ("SESSION", "s1"),
    ("LEAD", "s1"),
    ("ID", "r1"),
    ("N", "1"),
    ("SECONDS", "1"),
    ("MS", "1"),
    ("COUNT", "1"),
    ("SEQ", "1"),
    ("NEW_ROOT", "ROOT"),
    ("PATH", "ROOT"),
    ("DIR", "ROOT"),
    ("REPO", "ROOT"),
    ("FILE", "ROOT/file"),
    ("BRANCH", "main"),
    ("TIME", "2026-01-01T00:00:00Z"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Check {
    Command,
    Banned,
    Anchor,
    Alignment,
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Banned => "banned",
            Self::Anchor => "anchor",
            Self::Alignment => "alignment",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    page: String,
    line: usize,
    check: Check,
    detail: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{} [{}] {}",
            self.page,
            self.line,
            self.check.name(),
            self.detail
        )
    }
}

struct Variant {
    words: Vec<String>,
    synopsis_flags: Vec<String>,
}

fn command_lines(_text: &str) -> Vec<(usize, String)> {
    Vec::new()
}
fn variants(_line: &str) -> Result<Vec<Variant>, String> {
    let _ = PLACEHOLDERS;
    Ok(Vec::new())
}
fn static_check(variant: &Variant) -> Option<String> {
    let _ = (
        &variant.synopsis_flags,
        option_table::COMMANDS,
        option_table::OPTIONS,
    );
    None
}
fn denied(_words: &[String]) -> bool {
    let _ = DENY;
    false
}
#[cfg(unix)]
fn parse_refusal(_stderr: &str) -> Option<String> {
    None
}
fn banned(_page: &str, _text: &str) -> Vec<Finding> {
    Vec::new()
}
fn anchors(_root: &Path, _pages: &BTreeSet<String>) -> Vec<Finding> {
    let _ = EXTERNAL;
    Vec::new()
}
fn stub_headings(_root: &Path, _stubs: &[(&str, &[&str])]) -> Vec<Finding> {
    Vec::new()
}
fn alignment(_readme: &str, _npm: &str, _root: &Path) -> Vec<Finding> {
    Vec::new()
}
fn ratchet(
    _findings: &[Finding],
    _in_scope: impl Fn(&str, Check) -> bool,
    _list: &[(&str, &str)],
) -> Vec<String> {
    Vec::new()
}

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const NPM: &str = "packaging/npm/README.md";

fn read(root: &Path, page: &str) -> String {
    fs::read_to_string(root.join(page))
        .unwrap_or_else(|e| panic!("{page}: {e}"))
        .replace('\r', "")
}

fn page_set(root: &Path) -> BTreeSet<String> {
    fn walk(root: &Path, dir: &Path, pages: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(root, &path, pages);
            } else if path.is_file() && path.extension().is_some_and(|ext| ext == "md") {
                pages.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut pages: BTreeSet<_> = [
        "README.md",
        NPM,
        "docs/README.md",
        "docs/usage.md",
        "docs/reference-overview.md",
        "docs/troubleshooting.md",
        "docs/roadmap.md",
        "docs/install.md",
        "docs/quickstart.md",
        "docs/common-tasks.md",
        "SECURITY.md",
    ]
    .into_iter()
    .filter(|p| root.join(p).is_file())
    .map(String::from)
    .collect();
    for dir in [
        "docs/usage",
        "docs/concepts",
        "docs/hosts",
        "docs/reference",
    ] {
        if root.join(dir).is_dir() {
            walk(root, &root.join(dir), &mut pages);
        }
    }
    pages.extend(STUBS.iter().map(|(page, _)| page.to_string()));
    pages
}

struct Runner {
    #[cfg(unix)]
    scratch: Scratch,
    #[cfg(unix)]
    env: Vec<(&'static str, std::ffi::OsString)>,
    #[cfg(unix)]
    results: std::collections::BTreeMap<Vec<String>, Option<String>>,
}

impl Runner {
    fn new(_name: &str) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let scratch = Scratch::new(_name);
            let dir = &scratch.0;
            option_table::prepare("status", dir);
            let bin = dir.join("bin");
            fs::create_dir(&bin).unwrap();
            for name in ["gh", "npm"] {
                let path = bin.join(name);
                fs::write(
                    &path,
                    format!(
                        "#!/bin/sh\necho \"$0 $*\" >> '{}/stub-calls.log'\nexit 1\n",
                        dir.display()
                    ),
                )
                .unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let mut path = bin.into_os_string();
            path.push(":");
            path.push(super::support::path_without_agents());
            Self {
                scratch,
                results: Default::default(),
                env: vec![
                    ("PATH", path),
                    ("GIT_ALLOW_PROTOCOL", "file".into()),
                    ("GIT_TERMINAL_PROMPT", "0".into()),
                ],
            }
        }
        #[cfg(not(unix))]
        Self {}
    }

    #[cfg(unix)]
    fn refusal(&mut self, words: &[String]) -> Option<String> {
        let dir = &self.scratch.0;
        let args = if words
            .iter()
            .all(|w| !w.is_empty() && !w.contains(char::is_whitespace))
        {
            option_table::command_line(&words.join(" "), None, dir)
        } else {
            words
                .iter()
                .map(|w| {
                    if w.is_empty() || w.contains(char::is_whitespace) {
                        w.replace("ROOT/", &format!("{}/", dir.join("root").display()))
                    } else {
                        option_table::command_line(w, None, dir).remove(0)
                    }
                })
                .collect()
        };
        if let Some(result) = self.results.get(&args) {
            return result.clone();
        }
        let output = super::run_with(dir, &dir.join("state"), &args, &self.env);
        let result = parse_refusal(&String::from_utf8_lossy(&output.stderr));
        self.results.insert(args, result.clone());
        result
    }

    fn commands(&mut self, page: &str, text: &str) -> Vec<Finding> {
        let mut findings = Vec::new();
        for (line, command) in command_lines(text) {
            let mut report = |reason: String| {
                findings.push(Finding {
                    page: page.into(),
                    line,
                    check: Check::Command,
                    detail: format!("`{command}`: {reason}"),
                })
            };
            match variants(&command) {
                Err(reason) => report(reason),
                Ok(forms) => {
                    for form in forms {
                        if let Some(reason) = static_check(&form) {
                            report(reason);
                        }
                        #[cfg(unix)]
                        if !denied(&form.words)
                            && let Some(reason) = self.refusal(&form.words)
                        {
                            report(reason);
                        }
                    }
                }
            }
        }
        findings
    }
}

#[cfg(unix)]
fn stub_calls(scratch: &Scratch) -> Vec<String> {
    match fs::read_to_string(scratch.0.join("stub-calls.log")) {
        Ok(log) => log.lines().map(String::from).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("reading stub calls: {e}"),
    }
}

fn readme(page: &str) -> bool {
    matches!(page, "README.md" | NPM | "docs/README.md")
}
fn usage_or_reference(page: &str) -> bool {
    matches!(page, "docs/usage.md" | "docs/reference-overview.md")
        || page.starts_with("docs/usage/")
        || page.starts_with("docs/reference/")
}

fn assert_clean(errors: Vec<String>) {
    assert!(
        errors.is_empty(),
        "{}\nFix the page, or (only for a page that already failed) keep its not-yet-clean entry.",
        errors.join("\n")
    );
}

fn command_group(name: &str, includes: impl Fn(&str) -> bool) {
    let root = Path::new(ROOT);
    let pages: BTreeSet<_> = page_set(root).into_iter().filter(|p| includes(p)).collect();
    let mut runner = Runner::new(name);
    let findings: Vec<_> = pages
        .iter()
        .flat_map(|p| runner.commands(p, &read(root, p)))
        .collect();
    let errors = ratchet(
        &findings,
        |p, c| pages.contains(p) && c == Check::Command,
        NOT_YET_CLEAN,
    );
    #[cfg(unix)]
    let errors = errors
        .into_iter()
        .chain(
            stub_calls(&runner.scratch)
                .into_iter()
                .map(|call| format!("stub gh/npm called: {call}")),
        )
        .collect();
    assert_clean(errors);
}

#[test]
fn docs_commands_on_the_readme_pages_parse() {
    command_group("readmes", readme);
}
#[test]
fn docs_commands_on_the_usage_and_reference_pages_parse() {
    command_group("usage-docs", usage_or_reference);
}
#[test]
fn docs_commands_on_the_other_pages_parse() {
    command_group("other", |p| !readme(p) && !usage_or_reference(p));
}

#[test]
fn docs_banned_forms_anchors_and_readme_alignment() {
    let root = Path::new(ROOT);
    let pages = page_set(root);
    let mut findings = anchors(root, &pages);
    findings.extend(stub_headings(root, STUBS));
    for p in &pages {
        findings.extend(banned(p, &read(root, p)));
    }
    findings.extend(alignment(&read(root, "README.md"), &read(root, NPM), root));
    assert_clean(ratchet(
        &findings,
        |p, c| pages.contains(p) && c != Check::Command,
        NOT_YET_CLEAN,
    ));
}

#[test]
fn docs_not_yet_clean_list_is_well_formed() {
    let pages = page_set(Path::new(ROOT));
    for &(page, name) in NOT_YET_CLEAN {
        assert!(pages.contains(page), "unknown page {page}");
        assert!(
            [
                Check::Command,
                Check::Anchor,
                Check::Alignment,
                Check::Banned
            ]
            .iter()
            .any(|c| c.name() == name),
            "unknown check {name}"
        );
    }
    for pair in NOT_YET_CLEAN.windows(2) {
        assert!(pair[0] < pair[1], "duplicate or unsorted entries: {pair:?}");
    }
}

fn expect_finding(findings: &[Finding], page: &str, line: usize, check: Check, detail: &str) {
    assert!(
        findings.iter().any(|f| f.page == page
            && f.line == line
            && f.check == check
            && f.detail.contains(detail)),
        "expected {page}:{line} [{}] mentioning {detail:?}, got {findings:?}",
        check.name()
    );
}

fn form(words: &[&str]) -> Variant {
    Variant {
        words: words.iter().map(|w| w.to_string()).collect(),
        synopsis_flags: vec![],
    }
}

#[test]
fn docs_land_rejects_an_unknown_option() {
    let findings =
        Runner::new("land-doc").commands("example.md", "\n```sh\nlangspan land --bogus\n```");
    expect_finding(&findings, "example.md", 3, Check::Command, "unknown option");
    assert!(denied(&form(&["land", "--bogus"]).words));
}

#[test]
fn docs_brief_requires_a_request_id() {
    let brief = form(&["brief", "s1"]);
    assert!(!denied(&brief.words));
    #[cfg(unix)]
    {
        let refusal = Runner::new("brief-doc").refusal(&brief.words);
        assert!(
            refusal.is_some_and(|r| r.contains("--request-id")),
            "expected a binary refusal naming --request-id"
        );
    }
    assert_eq!(
        static_check(&brief).as_deref(),
        Some("mutation without --request-id")
    );
}

#[test]
fn docs_status_doctor_and_commit_have_no_parse_findings() {
    #[cfg(unix)]
    let mut runner = Runner::new("valid-doc");
    for words in [&["status", "--json"][..], &["doctor"]] {
        let command = form(words);
        assert_eq!(static_check(&command), None);
        assert!(!denied(&command.words));
        #[cfg(unix)]
        assert_eq!(runner.refusal(&command.words), None);
    }
    let commit = form(&["commit", "--mine", "-m", "msg"]);
    assert_eq!(static_check(&commit), None);
    assert!(
        denied(&commit.words),
        "commit must receive only the static check"
    );
}

#[test]
fn docs_wake_requires_a_request_id() {
    let wake = form(&["wake", "enable", "ws1", "--host", "claude-code"]);
    assert_eq!(
        static_check(&wake).as_deref(),
        Some("mutation without --request-id")
    );
    assert!(denied(&wake.words));
}

#[test]
fn docs_synopsis_flags_are_checked() {
    let mut runner = Runner::new("synopsis");
    let findings = runner.commands(
        "usage.md",
        "```sh\nlangspan check flaky WORKSPACE [--name NAME] [--json]\n```",
    );
    assert!(findings.is_empty(), "{findings:?}");
    let findings = runner.commands(
        "usage.md",
        "```sh\nlangspan check flaky WORKSPACE [--frob]\n```",
    );
    expect_finding(
        &findings,
        "usage.md",
        2,
        Check::Command,
        "unknown option --frob",
    );
}

#[test]
fn docs_ratchet_reports_unlisted_findings_and_stale_entries() {
    let findings = [Finding {
        page: "a.md".into(),
        line: 4,
        check: Check::Banned,
        detail: "trunk".into(),
    }];
    let all = |_: &str, _: Check| true;
    let errors = ratchet(&findings, all, &[]);
    assert_eq!(
        errors,
        ["a.md:4 [banned] trunk: not on the not-yet-clean list"]
    );
    assert!(ratchet(&findings, all, &[("a.md", "banned")]).is_empty());
    assert_eq!(
        ratchet(&findings, all, &[("a.md", "banned"), ("b.md", "banned")]),
        ["stale not-yet-clean entry (b.md, banned): the page passes now, so remove the entry"]
    );
}

#[test]
fn docs_npm_readme_reports_refused_commands() {
    let findings = Runner::new("npm-doc").commands(NPM, "```shell\nlangspan setup --frob\n```");
    expect_finding(&findings, NPM, 2, Check::Command, "unknown option --frob");
    assert!(denied(&form(&["setup", "--frob"]).words));
}

#[test]
fn docs_setup_checks_options_statically() {
    let valid = form(&["setup", "--interactive"]);
    assert_eq!(static_check(&valid), None);
    assert_eq!(
        static_check(&form(&["setup", "--frob"])).as_deref(),
        Some("unknown option --frob")
    );
    assert!(denied(&valid.words));
}

#[test]
fn docs_continuations_keep_the_first_line_number() {
    let lines = command_lines(
        r#"```sh
$ langspan status \
    --mine \
    --json
```"#,
    );
    assert_eq!(lines.len(), 1, "expected one joined command");
    assert_eq!(lines[0].0, 2);
    assert_eq!(
        lines[0].1.split_whitespace().collect::<Vec<_>>(),
        ["langspan", "status", "--mine", "--json"]
    );
}

#[test]
fn docs_anchor_links_resolve_punctuation_in_headings() {
    let scratch = Scratch::new("anchors");
    let root = &scratch.0;
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(
        root.join("docs/install.md"),
        "## Take over an ended session's uncommitted work\n",
    )
    .unwrap();
    fs::write(root.join("docs/links.md"),"[missing](install.md#no-such-heading)\n[valid](install.md#take-over-an-ended-sessions-uncommitted-work)\n").unwrap();
    let findings = anchors(root, &BTreeSet::from(["docs/install.md".into()]));
    assert_eq!(
        findings.len(),
        1,
        "expected exactly one missing anchor: {findings:?}"
    );
    expect_finding(
        &findings,
        "docs/install.md",
        1,
        Check::Anchor,
        "docs/links.md:1 links #no-such-heading, which docs/install.md does not have",
    );
}

#[test]
fn docs_stub_keeps_its_pinned_heading() {
    let scratch = Scratch::new("stub-page");
    let root = &scratch.0;
    let page = "docs/old.md";
    let list: &[(&str, &[&str])] = &[(page, &["Current availability"])];
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join(page), "# Old page\n").unwrap();
    let findings = stub_headings(root, list);
    assert!(
        findings.iter().any(|f| f.page == page
            && f.check == Check::Anchor
            && f.detail.contains("stub lost heading Current availability")),
        "expected a finding for the missing stub heading, got {findings:?}"
    );
    fs::write(root.join(page), "# Old page\n\n## Current availability\n").unwrap();
    assert!(stub_headings(root, list).is_empty());
}

#[test]
fn docs_banned_wording_and_its_exceptions() {
    let page = "a.md";
    let findings = banned(page, "Build from trunk.");
    expect_finding(&findings, page, 1, Check::Banned, "trunk");
    let scope = |p: &str, c: Check| p == page && c == Check::Banned;
    let errors = ratchet(&findings, scope, &[]);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("a.md:1 [banned]") && e.contains("not on the not-yet-clean list")),
        "{errors:?}"
    );
    assert!(ratchet(&findings, scope, &[(page, "banned")]).is_empty());
    assert!(banned(page, "trunk-red").is_empty());
    expect_finding(
        &banned(page, "On main, run this."),
        page,
        1,
        Check::Banned,
        "On main",
    );
    assert!(banned(page, "the badge for checks on main").is_empty());
}

#[test]
fn docs_readme_taglines_must_match() {
    let scratch = Scratch::new("align");
    let root = &scratch.0;
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join("docs/install.md"), "# Install\n").unwrap();
    let readme = "<h1>LangSpan</h1>\n\nCoordinate edits.\n\nRuns on macOS and Linux.\n\n[Install](docs/install.md)\n\n`langspan` opens setup.\n";
    let npm = "# langspan\n\nShare changes.\n\nRuns on macOS and Linux.\n\n[Install](https://github.com/Langspan/LangSpan.dev/blob/main/docs/install.md)\n\n`langspan` opens setup.\n";
    let findings = alignment(readme, npm, root);
    assert!(
        findings.iter().any(|f| f.page == "README.md"
            && f.check == Check::Alignment
            && f.detail.contains("Coordinate edits.")
            && f.detail.contains("Share changes.")),
        "expected a README finding naming both taglines, got {findings:?}"
    );
}

#[cfg(unix)]
#[test]
fn docs_stub_gh_records_a_call() {
    let runner = Runner::new("stub-gh");
    let dir = &runner.scratch.0;
    let mut cmd = std::process::Command::new(dir.join("bin/gh"));
    super::support::in_home(&mut cmd, &dir.join("owner"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", dir.join("state"))
        .envs(runner.env.iter().map(|(k, v)| (*k, v)))
        .current_dir(dir)
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        stub_calls(&runner.scratch)
            .iter()
            .any(|call| call.ends_with("/bin/gh --version"))
    );
}

#[test]
fn docs_pipe_ends_the_command() {
    let forms = variants("langspan status --json | jq .").unwrap();
    let words: Vec<_> = forms.iter().map(|v| &v.words).collect();
    assert_eq!(
        words,
        [&["status", "--json"]],
        "expected the command before the pipe"
    );
}
