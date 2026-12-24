//! What a person copies from the documentation or follows in it: every
//! `langspan` command names a command and options the help has, and every
//! link to a page or a heading leads there.

use super::Scratch;
use std::{collections::BTreeMap, collections::BTreeSet, fs, path::Path};

/// The pages langspan.dev links to.
const WEBSITE_LINKS: &[&str] = &[
    "docs/adr/0006-remote-awareness-through-git-refs.md",
    "docs/adr/0043-coordination-protocol.md",
    "docs/adr/0046-shared-checkout-by-default.md",
    "docs/common-tasks.md",
    "docs/concepts/commit-mine.md",
    "docs/concepts/how-langspan-works.md",
    "docs/concepts/land-and-promote.md",
    "docs/concepts/limits.md",
    "docs/concepts/message-delivery.md",
    "docs/concepts/shared-checkout.md",
    "docs/evidence/codex-real-host/README.md",
    "docs/evidence/demo/README.md",
    "docs/evidence/m4-briefing/README.md",
    "docs/IMPLEMENTATION_STATUS.md",
    "docs/install.md",
    "docs/mission.md",
    "docs/protocol/embedding.md",
    "docs/protocol/README.md",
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
    "docs/usage/look-up-symbols-and-affected-files.md",
    "docs/usage/look-up-symbols-and-affected-files.md#check-before-a-write-on-a-host-without-hooks",
    "docs/usage/mcp.md",
    "docs/usage/move-switch-and-remove-a-workspace.md",
    "docs/usage/notes-and-messages.md",
    "docs/usage/notes-and-messages.md#messages-and-handoffs",
    "docs/usage/notes-and-messages.md#notes-about-a-definition",
    "docs/usage/notes-and-messages.md#standing-decisions",
    "docs/usage/retries-and-recovery.md",
    "docs/usage/set-up-in-one-command.md",
    "docs/usage/start-the-coordinator.md",
    "docs/usage/the-live-dashboard.md",
    "docs/usage/try-the-coordination-loop-with-the-cli.md",
];

/// The Markdown pages people read, by path from the repository's root.
fn pages() -> BTreeMap<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut pages = BTreeMap::new();
    let mut paths = vec![root.join("README.md"), root.join("SECURITY.md")];
    paths.extend([root.join("packaging/npm/README.md"), root.join("docs")]);
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(
                fs::read_dir(path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else if path.extension().is_some_and(|extension| extension == "md") {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            pages.insert(name.to_owned(), fs::read_to_string(&path).unwrap());
        }
    }
    pages
}

/// `text`'s lines with their numbers, each with the language of the fence it
/// is in; the fences themselves are left out.
fn lines(text: &str) -> Vec<(usize, Option<&str>, &str)> {
    let mut fence: Option<(&str, &str)> = None;
    let mut lines = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let start = line.trim_start();
        let rest = start.trim_start_matches(['`', '~']);
        let mark = &start[..start.len() - rest.len()];
        match fence {
            None if mark.len() >= 3 && !rest.contains('`') => fence = Some((mark, rest.trim())),
            Some((open, _)) if mark.starts_with(open) && rest.is_empty() => fence = None,
            _ => lines.push((n + 1, fence.map(|(_, language)| language), line)),
        }
    }
    lines
}

/// The `langspan` commands in `text`'s shell blocks, without the program's
/// name and without what a shell does with them.
fn commands(text: &str) -> Vec<(usize, String)> {
    const SHELL: [&str; 7] = ["sh", "bash", "shell", "console", "text", "zsh", ""];
    let mut commands = Vec::new();
    let mut lines = lines(text).into_iter();
    while let Some((n, language, line)) = lines.next() {
        if !language.is_some_and(|language| SHELL.contains(&language)) {
            continue;
        }
        let line = line.trim().trim_start_matches(['$', '%', ' ']);
        let mut line = line.trim_end_matches(" &&").to_owned();
        while line.ends_with('\\') {
            line.pop();
            line.push_str(lines.next().map_or("", |(_, _, next)| next.trim()));
        }
        let Some((program, mut said)) = line.split_once(' ') else {
            continue;
        };
        if program.rsplit('/').next() != Some("langspan") {
            continue;
        }
        for end in [" | ", " && ", " || ", " > ", " 2>", " # ", " -- ", ";"] {
            said = said.split(end).next().unwrap();
        }
        commands.push((n, said.trim().to_owned()));
    }
    commands
}

fn options(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| {
            word.strip_prefix("--")
                .is_some_and(|name| name.starts_with(|c: char| c.is_ascii_lowercase()))
        })
}

/// Each command's name with the options its usage lines in the help give.
fn usage(help: &str) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut usage: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    let mut name = None;
    for line in help.lines().filter_map(|line| line.strip_prefix("  ")) {
        if line.starts_with(|c: char| c.is_ascii_lowercase()) {
            name = line.split_whitespace().next();
        }
        if let Some(name) = name {
            usage.entry(name).or_default().extend(options(line));
        }
    }
    usage
}

/// What is wrong with `command`, as a person would type it.
fn unknown(command: &str, usage: &BTreeMap<&str, BTreeSet<&str>>) -> Option<String> {
    const EVERYWHERE: [&str; 5] = [
        "--help",
        "--json",
        "--request-id",
        "--state-dir",
        "--version",
    ];
    let mut words = command.split_whitespace().peekable();
    while let Some(option) = words.next_if(|word| word.starts_with(['-', '['])) {
        if option.ends_with("--state-dir") {
            words.next();
        }
    }
    let mut own = None;
    if let Some(name) = words.next().filter(|name| *name != "COMMAND") {
        own = usage.get(name);
        if own.is_none() {
            return Some(format!("no command {name}"));
        }
    }
    options(command)
        .find(|option| !EVERYWHERE.contains(option) && !own.is_some_and(|own| own.contains(option)))
        .map(|option| format!("no option {option}"))
}

#[test]
fn every_documented_command_is_one_the_help_has() {
    let help = super::help();
    let usage = usage(&help);
    for (command, wrong) in [
        ("status --json", None),
        ("--state-dir DIR land HEAD --onto main", None),
        ("frobnicate x", Some("no command frobnicate")),
        ("land --bogus", Some("no option --bogus")),
        ("status --home x", Some("no option --home")),
        ("check flaky WORKSPACE [--frob]", Some("no option --frob")),
    ] {
        assert_eq!(unknown(command, &usage).as_deref(), wrong, "{command}");
    }
    let read = "```sh\n$ ./target/release/langspan status \\\n  --mine | jq .\n```\nlangspan prose";
    assert_eq!(commands(read), [(2, "status --mine".to_owned())]);
    let pages = pages();
    let documented = pages.iter().filter(|(page, _)| !is_a_record(page));
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (page, text) in documented {
        for (n, command) in commands(text) {
            checked += 1;
            let why = unknown(&command, &usage);
            wrong.extend(why.map(|why| format!("{page}:{n} `langspan {command}`: {why}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(checked > 100, "only {checked} commands were found");
}

/// A decision, a plan or a result as it was at its time.
fn is_a_record(page: &str) -> bool {
    [
        "docs/adr/",
        "docs/evidence/",
        "docs/research/",
        "docs/engineering/",
    ]
    .iter()
    .any(|folder| page.starts_with(folder))
}

/// The names `text`'s headings and HTML anchors can be linked by.
fn anchors(text: &str) -> BTreeSet<String> {
    let mut anchors = BTreeSet::new();
    for (_, _, line) in lines(text).iter().filter(|(_, fence, _)| fence.is_none()) {
        for attribute in ["id=\"", "name=\""] {
            let values = line.split(attribute).skip(1);
            anchors.extend(values.filter_map(|rest| Some(rest.split_once('"')?.0.to_owned())));
        }
        let title = line.trim_start_matches('#');
        if title.len() == line.len() || !title.starts_with(' ') {
            continue;
        }
        let mut title = title.trim().to_lowercase();
        while let Some((before, link)) = title.split_once("](") {
            let after = link.split_once(')').map_or("", |(_, after)| after);
            title = format!("{before}{after}");
        }
        let kept = title
            .chars()
            .filter(|c| c.is_alphanumeric() || " -_".contains(*c));
        let name = kept.collect::<String>().replace(' ', "-");
        let repeated = (1..).map(|n| format!("{name}-{n}"));
        let mut names = std::iter::once(name.clone()).chain(repeated);
        anchors.extend(names.find(|name| !anchors.contains(name)));
    }
    anchors
}

/// The links to other places of this repository in `text`'s prose.
fn links(text: &str) -> Vec<(usize, String)> {
    let mut links = Vec::new();
    for (n, _, line) in lines(text)
        .into_iter()
        .filter(|(_, fence, _)| fence.is_none())
    {
        let prose: String = line.split('`').step_by(2).collect();
        for link in prose.split("](").skip(1) {
            let link = link
                .split([')', ' '])
                .next()
                .unwrap()
                .trim_matches(['<', '>']);
            if !link.contains(':') && !link.starts_with('/') {
                links.push((n, link.to_owned()));
            }
        }
    }
    links
}

#[test]
fn every_link_between_pages_leads_to_a_page_and_a_heading() {
    let text = "# One [two](x.md) it's `3`\n<a id=\"own\"></a>\n# One [two](x.md) it's `3`\n";
    assert_eq!(
        anchors(text),
        ["one-two-its-3", "one-two-its-3-1", "own"]
            .map(String::from)
            .into()
    );
    let text = "[a](b.md#c) `[no](d.md)` [e](https://x)\n```\n[f](g.md)\n```";
    assert_eq!(links(text), [(1, "b.md#c".to_owned())]);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pages = pages();
    let anchors: BTreeMap<_, _> = pages
        .iter()
        .map(|(page, text)| (page, anchors(text)))
        .collect();
    let leads = |target: &str| {
        let (page, anchor) = target.split_once('#').unwrap_or((target, ""));
        let known = anchors.get(&page.to_owned());
        root.join(page).exists()
            && (anchor.is_empty() || known.is_none_or(|known| known.contains(anchor)))
    };
    let mut broken: Vec<_> = WEBSITE_LINKS
        .iter()
        .filter(|link| !leads(link))
        .map(|link| format!("langspan.dev links {link}"))
        .collect();
    for (page, text) in &pages {
        for (n, link) in links(text) {
            let mut target: Vec<_> = page.split('/').collect();
            target.pop();
            let (path, anchor) = link.split_once('#').unwrap_or((&link, ""));
            for part in path.split('/').filter(|part| !matches!(*part, "" | ".")) {
                match part {
                    ".." => drop(target.pop()),
                    part => target.push(part),
                }
            }
            let target = match path {
                "" => page.clone(),
                _ => target.join("/"),
            };
            if !leads(&format!("{target}#{anchor}")) {
                broken.push(format!("{page}:{n} links {link}"));
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

#[test]
fn troubleshooting_quotes_setup_and_install_errors() {
    let scratch = Scratch::new("setup-errors");
    let home = scratch.0.join("owner");
    let home = home.to_str().unwrap();
    let guide = include_str!("../../../docs/troubleshooting.md");
    let args = ["setup", "--yes", "--home", home].map(String::from);
    let output = super::run(&scratch.0, &scratch.0.join("state"), &args);
    assert!(!output.status.success());
    let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let message = error["message"]
        .as_str()
        .unwrap()
        .replace(home, "~")
        .replace('\\', "/");
    assert!(guide.contains(&format!("`{message}`")), "{message}");
}
