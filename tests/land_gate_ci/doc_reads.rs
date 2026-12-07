use std::{fs, path::Path, process::Command};

#[test]
fn model_read_set_follows_the_named_rust_source() {
    let root = super::support::scratch_dir("ls-model-reads");
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(root.join("scripts/model-refs.py"), "").unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let first = "src/first.rs";
    let second = "src/second.rs";
    for source in [first, second] {
        fs::write(root.join(source), source).unwrap();
    }
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/doc-read-set.py");
    let read = |source: &str| {
        Command::new("python3")
            .args(["-I", "-B"])
            .arg(&runner)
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
fn tier1_refuses_a_generated_docs_child_read_in_either_checkout() {
    let policy = super::support::scratch_dir("ls-doc-policy");
    let scripts = policy.join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    for script in ["doc-read-set.py", "land-tier1.py"] {
        fs::copy(Path::new("scripts").join(script), scripts.join(script)).unwrap();
    }
    fs::write(policy.join("Cargo.toml"), "policy").unwrap();
    fs::write(
        scripts.join("gen-docs.py"),
        "import os, subprocess\nsubprocess.run(['/bin/cat', os.environ['INPUT']], check=True)\n",
    )
    .unwrap();
    let run = |input: &Path| {
        Command::new("python3")
            .args(["-I", "-B", "-c", "import runpy, sys; g = runpy.run_path(sys.argv[1]); g['run_lane'](g['plan'](['docs/usage.md'])[0][:1])"])
            .arg(scripts.join("land-tier1.py"))
            .env("INPUT", input)
            .output()
            .unwrap()
    };
    assert!(run(Path::new("README.md")).status.success());
    for input in [Path::new("Cargo.toml"), &policy.join("Cargo.toml")] {
        let output = run(input);
        assert!(!output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Operation not permitted"));
    }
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
        "scripts/claims.py",
        "undeclared.md",
    ] {
        let file = root.join(input);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, input).unwrap();
    }
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/doc-read-set.py");
    let run = |command: &[&str]| {
        Command::new("python3")
            .args(["-I", "-B"])
            .arg(&runner)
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
