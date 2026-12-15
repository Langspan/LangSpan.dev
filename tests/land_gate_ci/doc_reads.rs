use std::{fs, path::Path};

fn doc_read_set() -> std::process::Command {
    super::support::gate_checks_command("doc-read-set")
}

#[test]
fn model_read_set_follows_the_named_rust_source() {
    let root = super::support::scratch_dir("ls-model-reads");
    fs::create_dir(root.join("src")).unwrap();
    let first = "src/first.rs";
    let second = "src/second.rs";
    for source in [first, second] {
        fs::write(root.join(source), source).unwrap();
    }
    let read = |source: &str| {
        doc_read_set()
            .args(["/bin/cat", source])
            .env("NEXTEST_BINARY_ID", "langspan::formal_model_sources")
            .current_dir(&root)
            .output()
            .unwrap()
    };
    for (named, undeclared) in [(first, second), (second, first)] {
        for model in fs::read_dir("docs/evidence/models").unwrap() {
            let model = root
                .join("docs/evidence/models")
                .join(model.unwrap().file_name());
            fs::create_dir_all(&model).unwrap();
            fs::write(
                model.join("README.md"),
                format!("`{named}::push` (formerly {undeclared}::push)"),
            )
            .unwrap();
        }
        let allowed = read(named);
        assert!(allowed.status.success(), "{allowed:?}");
        assert_eq!(allowed.stdout, named.as_bytes());
        let refused = read(undeclared);
        assert!(!refused.status.success(), "{refused:?}");
        assert!(String::from_utf8_lossy(&refused.stderr).contains("Operation not permitted"));
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn generated_docs_refuse_a_child_read_in_either_checkout() {
    let policy = super::support::scratch_dir("ls-doc-policy");
    fs::write(policy.join("Cargo.toml"), "policy").unwrap();
    let run = |input: &Path| {
        doc_read_set()
            .arg("/bin/cat")
            .arg(input)
            .env("NEXTEST_BINARY_ID", "generated-docs")
            .env("LANGSPAN_GATE_POLICY", &policy)
            .output()
            .unwrap()
    };
    let allowed = run(Path::new("README.md"));
    assert!(allowed.status.success(), "{allowed:?}");
    assert_eq!(allowed.stdout, fs::read("README.md").unwrap());
    for input in [Path::new("Cargo.toml"), &policy.join("Cargo.toml")] {
        let output = run(input);
        assert!(!output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Operation not permitted"));
    }
    let checked = doc_read_set()
        .arg("--generated-docs")
        .env("LANGSPAN_GATE_POLICY", &policy)
        .output()
        .unwrap();
    assert!(checked.status.success(), "{checked:?}");
    fs::remove_dir_all(policy).unwrap();
}

#[test]
fn readers_and_children_can_only_open_declared_repository_inputs() {
    let root = super::support::scratch_dir("ls-doc-reads");
    for input in [
        "README.md",
        "docs/claims.json",
        "docs/evidence/k1-private-decision/README.md",
        "docs/evidence/k1-shared-checkout-n10/README.md",
        "undeclared.md",
    ] {
        let file = root.join(input);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, input).unwrap();
    }
    let run = |command: &[&str]| {
        doc_read_set()
            .args(command)
            .env("NEXTEST_BINARY_ID", "langspan::claims")
            .current_dir(&root)
            .output()
            .unwrap()
    };
    let allowed = run(&["/bin/cat", "README.md"]);
    assert!(allowed.status.success(), "{allowed:?}");
    assert_eq!(allowed.stdout, b"README.md");
    for args in [
        vec!["/bin/cat", "undeclared.md"],
        vec!["/bin/sh", "-c", "/bin/cat undeclared.md && echo read"],
    ] {
        let refused = run(&args);
        assert!(!refused.status.success(), "{refused:?}");
        let error = String::from_utf8_lossy(&refused.stderr);
        assert!(error.contains("Operation not permitted"), "{error}");
    }
    let renamed = root.join("renamed.md");
    fs::rename(root.join("README.md"), &renamed).unwrap();
    for input in ["renamed.md", "README.md"] {
        let refused = run(&["/bin/sh", "-c", "/bin/cat \"$1\" || true", "sh", input]);
        assert!(!refused.status.success(), "{refused:?}");
        assert!(String::from_utf8_lossy(&refused.stderr).contains("README.md"));
        if renamed.exists() {
            fs::remove_file(&renamed).unwrap();
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn prunable_agent_docs_are_optional_inputs_and_required_inputs_stay_required() {
    let root = super::support::scratch_dir("ls-optional-reads");
    let listed = doc_read_set()
        .args(["--required", "langspan::engineering_knowledge"])
        .output()
        .unwrap();
    assert!(listed.status.success(), "{listed:?}");
    let listed = String::from_utf8(listed.stdout).unwrap();
    assert!(
        listed
            .lines()
            .any(|rel| rel == "benchmarks/skills/cases.json"),
        "{listed}"
    );
    for rel in listed.lines() {
        let path = root.join(rel);
        if Path::new(rel).extension().is_some() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, rel).unwrap();
        } else {
            fs::create_dir_all(&path).unwrap();
        }
    }
    let run = |input: &str| {
        doc_read_set()
            .args(["/bin/cat", input])
            .env("NEXTEST_BINARY_ID", "langspan::engineering_knowledge")
            .current_dir(&root)
            .output()
            .unwrap()
    };
    let without_docs = run("benchmarks/skills/cases.json");
    assert!(without_docs.status.success(), "{without_docs:?}");
    fs::create_dir_all(root.join("docs/engineering")).unwrap();
    fs::write(root.join("docs/engineering/catalog.md"), "catalog").unwrap();
    let with_catalog = run("docs/engineering/catalog.md");
    assert!(with_catalog.status.success(), "{with_catalog:?}");
    assert_eq!(with_catalog.stdout, b"catalog");
    fs::remove_file(root.join("benchmarks/skills/cases.json")).unwrap();
    let missing = run("docs/engineering/catalog.md");
    assert!(!missing.status.success(), "{missing:?}");
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("doc-read-set:"),
        "{missing:?}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn tool_count_reads_whichever_terminal_ui_exists_and_nothing_undeclared() {
    let root = super::support::scratch_dir("ls-ui-reads");
    let old_ui = ["src/cli/live.rs"];
    let listed = doc_read_set()
        .args(["--required", "langspan::tool_count_in_docs"])
        .output()
        .unwrap();
    assert!(listed.status.success(), "{listed:?}");
    for rel in String::from_utf8(listed.stdout).unwrap().lines() {
        let path = root.join(rel);
        if old_ui.contains(&rel) {
            continue;
        }
        if Path::new(rel).extension().is_some() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, rel).unwrap();
        } else {
            fs::create_dir_all(&path).unwrap();
        }
    }
    let new_ui = ["src/tui.rs", "src/tui/flow.rs"];
    for source in new_ui.iter().chain(&["src/undeclared.rs"]) {
        let path = root.join(source);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    let run = |input: &str| {
        doc_read_set()
            .args(["/bin/cat", input])
            .env("NEXTEST_BINARY_ID", "langspan::tool_count_in_docs")
            .current_dir(&root)
            .output()
            .unwrap()
    };
    for source in new_ui {
        let read = run(source);
        assert!(read.status.success(), "{read:?}");
        assert_eq!(read.stdout, source.as_bytes());
    }
    let refused = run("src/undeclared.rs");
    assert!(!refused.status.success(), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("Operation not permitted"));
    let retired = root.join("src/dashboard/dashboard.html");
    fs::create_dir_all(retired.parent().unwrap()).unwrap();
    fs::write(&retired, "src/dashboard/dashboard.html").unwrap();
    let refused_dashboard = run("src/dashboard/dashboard.html");
    assert!(!refused_dashboard.status.success(), "{refused_dashboard:?}");
    assert!(
        String::from_utf8_lossy(&refused_dashboard.stderr).contains("Operation not permitted")
    );
    for source in old_ui {
        let path = root.join(source);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
        let read = run(source);
        assert!(read.status.success(), "{read:?}");
        assert_eq!(read.stdout, source.as_bytes());
    }
    fs::remove_dir_all(root).unwrap();
}
