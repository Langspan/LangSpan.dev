use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

const GENERATED: &[&str] = &[
    "README.md",
    "docs/claims.json",
    "docs/feature-map.json",
    "docs/feature-map.md",
    "docs/tables/readme-result.txt",
    "docs/usage/mcp.md",
    "docs/usage/retries-and-recovery.md",
    "docs/adr/0037-protocol-capabilities.md",
    "crates/langspan-core/src/protocol.rs",
    "docs/evidence/k1-private-decision/results.md",
    "docs/evidence/k1-shared-checkout-n10/results.md",
    "docs/tables/mcp-tools",
    "docs/tables/capabilities",
    "fixtures/event-types",
];
const ROWS: &str = r"(docs/tables/(mcp-tools|capabilities)|fixtures/event-types)/[^/]+[.]txt";
const MODEL_READMES: &[&str] = &[
    "docs/evidence/models/lease-ownership/README.md",
    "docs/evidence/models/stale-agent-recovery/README.md",
    "docs/evidence/models/conflicting-edits/README.md",
    "docs/evidence/models/concurrent-landing-and-promotion/README.md",
];
const TOOL_COUNT_EXTRA: &[&str] = &["src/cli/run/option_table.rs", "docs/reference/cli.md"];

fn required(reader: &str) -> Option<Vec<&'static str>> {
    let list: Vec<&'static str> = match reader {
        "generated-docs" => GENERATED.to_vec(),
        "langspan::adr_numbers" => vec!["docs/adr", "docs/adr/README.md"],
        "langspan::demo" => vec!["README.md", "docs/quickstart.md"],
        "langspan::install_script" => vec![
            "README.md",
            "docs/install.md",
            "docs/security/threat-model.md",
            ".github/workflows/release.yml",
        ],
        "langspan::protocol_conformance" => vec![
            "docs/protocol/README.md",
            "docs/adr/0043-coordination-protocol.md",
            "docs/protocol/vectors",
            "docs/protocol/schema",
        ],
        "langspan::formal_model_sources" => MODEL_READMES.to_vec(),
        "langspan::claims" => vec![
            "README.md",
            "docs/claims.json",
            "docs/evidence/k1-private-decision/README.md",
            "docs/evidence/k1-shared-checkout-n10/README.md",
        ],
        "langspan::engineering_knowledge" => vec![
            "tools/gate-checks/src/cmd/tier1.rs",
            "benchmarks/skills/cases.json",
            "benchmarks/skills/test_run.py",
            "benchmarks/skills/run.py",
            "benchmarks/skills/summary.py",
            "benchmarks/skills/outcomes",
            "benchmarks/skills/outcomes/test_fixtures.py",
            "benchmarks/skills/outcomes/fixtures.py",
            "benchmarks/skills/outcomes/executor.py",
        ],
        "langspan::readme_and_agent_docs" => vec![
            "README.md",
            "docs/assets/recordings/demo.sh",
            "docs/assets/recordings/launchctl.sh",
            "docs/assets/recordings/stand-in.sh",
            "docs/install.md",
            "docs/usage/set-up-in-one-command.md",
        ],
        "langspan::tool_count_in_docs" => {
            GENERATED.iter().chain(TOOL_COUNT_EXTRA).copied().collect()
        }
        "langspan::versions_in_docs" => vec![
            "src/store.rs",
            "CHANGELOG.md",
            "docs/IMPLEMENTATION_STATUS.md",
            "release-please-config.json",
            "docs/security/threat-model.md",
            "docs/usage.md",
            "docs/usage",
        ],
        _ => return None,
    };
    Some(list)
}

fn optional(reader: &str) -> &'static [&'static str] {
    match reader {
        "langspan::engineering_knowledge" => &[
            "docs/engineering.md",
            "docs/engineering-standard.md",
            "docs/engineering/catalog.md",
            "docs/engineering/sources.md",
            "docs/engineering/coverage.md",
            "docs/engineering/examples.md",
            ".agents/skills",
            ".claude/skills",
        ],
        "langspan::tool_count_in_docs" => &["src/cli/live.rs"],
        _ => &[],
    }
}

fn members(reader: &str) -> &'static [&'static str] {
    match reader {
        "generated-docs" => &[ROWS],
        "langspan::adr_numbers" => &[r"docs/adr/[^/]+[.]md"],
        "langspan::protocol_conformance" => &[r"docs/protocol/(schema|vectors)/[^/]+[.]json"],
        "langspan::engineering_knowledge" => &[
            r"[.]agents/skills/[^/]+/SKILL[.]md",
            r"[.]claude/skills/[^/]+",
        ],
        "langspan::tool_count_in_docs" => &[ROWS, r".*[.]md", r"src/tui([.]rs|/.+[.]rs)"],
        "langspan::versions_in_docs" => &[r"docs/(security/threat-model|usage)(/[^/]+[.]md)?"],
        _ => &[],
    }
}

fn os_error(error: &std::io::Error, path: &Path) -> String {
    let text = error.to_string();
    let text = text
        .rsplit_once(" (os error ")
        .map_or(text.as_str(), |(head, _)| head);
    match error.raw_os_error() {
        Some(code) => format!("[Errno {code}] {text}: '{}'", path.display()),
        None => format!("{text}: '{}'", path.display()),
    }
}

fn resolve(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map_err(|e| os_error(&e, path))
}

struct Profile {
    args: Vec<String>,
    lines: Vec<String>,
}

impl Profile {
    fn allow(&mut self, filter: &str, value: &str) {
        let name = format!("INPUT{}", self.lines.len());
        self.args.push("-D".into());
        self.args.push(format!("{name}={value}"));
        self.lines
            .push(format!("(allow file-read* ({filter} (param \"{name}\")))"));
    }

    fn allow_input(&mut self, root: &Path, relative: &str) -> Result<(), String> {
        let path = root.join(relative);
        if Path::new(relative).is_absolute() || resolve(&path)? != path {
            return Err(format!(
                "{relative} resolves to another input; review its read set"
            ));
        }
        self.allow("literal", &path.to_string_lossy());
        Ok(())
    }
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn sandbox(reader: &str, command: &[String]) -> Result<std::convert::Infallible, String> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let policy = match std::env::var_os("LANGSPAN_GATE_POLICY") {
        Some(given) => resolve(Path::new(&given))?,
        None => root.clone(),
    };
    let mut profile = Profile {
        args: vec!["-D".into(), format!("ROOT={}", root.display())],
        lines: vec!["(version 1)".into(), "(allow default)".into()],
    };
    if policy != root {
        profile.args.push("-D".into());
        profile.args.push(format!("POLICY={}", policy.display()));
        profile
            .lines
            .push("(deny file-read* file-write* (subpath (param \"POLICY\")))".into());
    }
    profile
        .lines
        .push("(deny file-read* file-write* (subpath (param \"ROOT\")))".into());
    profile.lines.push(
        "(allow file-read-metadata (require-all (subpath (param \"ROOT\")) (vnode-type DIRECTORY)))"
            .into(),
    );
    if matches!(
        reader,
        "langspan::engineering_knowledge"
            | "langspan::readme_and_agent_docs"
            | "langspan::tool_count_in_docs"
    ) {
        profile
            .lines
            .push("(allow file-read-metadata (subpath (param \"ROOT\")))".into());
    }
    let inputs = required(reader).ok_or_else(|| format!("'{reader}'"))?;
    for relative in inputs {
        profile.allow_input(&root, relative)?;
    }
    for relative in optional(reader) {
        if std::fs::symlink_metadata(root.join(relative)).is_ok() {
            profile.allow_input(&root, relative)?;
        }
    }
    if reader == "langspan::formal_model_sources" {
        let mut sources = std::collections::BTreeSet::new();
        for readme in MODEL_READMES {
            for (source, _) in super::model_refs::rust_transitions(&root.join(readme))? {
                sources.insert(source);
            }
        }
        for source in sources {
            profile.allow_input(&root, &source.to_string_lossy())?;
        }
    }
    let quoted_root = escape(&root.to_string_lossy());
    for pattern in members(reader) {
        profile.allow("regex", &format!("^{quoted_root}/({pattern})$"));
    }
    if reader == "langspan::tool_count_in_docs" {
        profile.lines.push(
            "(allow file-read-data (require-all (subpath (param \"ROOT\")) (vnode-type DIRECTORY)))"
                .into(),
        );
    }
    if reader == "langspan::demo" {
        let langspan = std::env::var_os("NEXTEST_BIN_EXE_langspan")
            .ok_or_else(|| "'NEXTEST_BIN_EXE_langspan'".to_string())?;
        let langspan = resolve(Path::new(&langspan))?;
        profile.allow("literal", &langspan.to_string_lossy());
    }
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        let profiles = escape(&root.join("target/llvm-cov-target").to_string_lossy());
        profile.args.push("-D".into());
        profile
            .args
            .push(format!("PROFILES=^{profiles}/[^/]+[.]profraw$"));
        profile
            .lines
            .push("(allow file-read* file-write* (regex (param \"PROFILES\")))".into());
    }
    if reader == "langspan::protocol_conformance"
        && std::env::var_os("LANGSPAN_UPDATE_GOLDEN").is_some()
    {
        profile.args.push("-D".into());
        profile.args.push(format!(
            "VECTORS=^{quoted_root}/docs/protocol/vectors/[^/]+[.]json$"
        ));
        profile
            .lines
            .push("(allow file-write-data (regex (param \"VECTORS\")))".into());
    }
    let program = if reader == "generated-docs" {
        std::env::current_exe().map_err(|e| e.to_string())?
    } else {
        let first = command
            .first()
            .ok_or_else(|| "no command to run".to_string())?;
        resolve(Path::new(first))?
    };
    profile.allow("literal", &program.to_string_lossy());
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if exe != program {
        profile.allow("literal", &exe.to_string_lossy());
    }
    let error = std::process::Command::new("/usr/bin/sandbox-exec")
        .env("LANGSPAN_GATE_CHECKS_BINARY", &exe)
        .args(&profile.args)
        .arg("-p")
        .arg(profile.lines.join("\n"))
        .args(command)
        .exec();
    Err(os_error(&error, Path::new("/usr/bin/sandbox-exec")))
}

fn generated_docs() -> Result<std::convert::Infallible, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = [
        exe.to_string_lossy().into_owned(),
        "gen-docs".into(),
        "--check".into(),
        "--root".into(),
        ".".into(),
    ];
    sandbox("generated-docs", &command)
}

pub fn main(args: &[String]) -> i32 {
    let outcome = match args.first().map(String::as_str) {
        None => {
            eprintln!(
                "usage: gate-checks doc-read-set (--generated-docs | --required READER | COMMAND ARGS...)"
            );
            return 2;
        }
        Some("--generated-docs") => generated_docs(),
        Some("--required") => {
            let reader = args.get(1).map_or("", String::as_str);
            let Some(inputs) = required(reader) else {
                eprintln!("doc-read-set: '{reader}'");
                return 1;
            };
            for input in inputs {
                println!("{input}");
            }
            return 0;
        }
        Some(_) => match std::env::var("NEXTEST_BINARY_ID") {
            Ok(reader) => sandbox(&reader, args),
            Err(_) => Err("'NEXTEST_BINARY_ID'".into()),
        },
    };
    match outcome {
        Ok(never) => match never {},
        Err(error) => {
            eprintln!("doc-read-set: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_count_optional_omits_deleted_dashboard_html() {
        let paths = optional("langspan::tool_count_in_docs");
        assert!(!paths.contains(&"src/dashboard/dashboard.html"));
        assert!(paths.contains(&"src/cli/live.rs"));
    }
}
