#![cfg(unix)]

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
static SCRATCH: AtomicUsize = AtomicUsize::new(0);

struct Golden {
    blobs: Vec<Vec<u8>>,
    cases: Vec<Vec<String>>,
}

fn unhex(text: &[u8]) -> Vec<u8> {
    let digit = |b: u8| (b as char).to_digit(16).expect("a hex digit") as u8;
    text.chunks(2)
        .map(|pair| (digit(pair[0]) << 4) | digit(pair[1]))
        .collect()
}

fn decode(encoding: &str, payload: &[u8]) -> Vec<u8> {
    match encoding {
        "raw" => payload.to_vec(),
        "hex" => unhex(payload),
        "rep" => {
            let text = std::str::from_utf8(payload).expect("a repeat is text");
            let (byte, count) = text.split_once(' ').expect("a repeat is BYTE COUNT");
            vec![unhex(byte.as_bytes())[0]; count.parse().expect("a count")]
        }
        other => panic!("unknown blob encoding {other}"),
    }
}

fn load(name: &str) -> Golden {
    let data = std::fs::read(Path::new(GOLDEN).join(name)).expect("read a golden file");
    let mut blobs = Vec::new();
    let mut at = 0;
    while data[at..].starts_with(b"blob ") {
        let end = at
            + data[at..]
                .iter()
                .position(|&b| b == b'\n')
                .expect("a header");
        let header = std::str::from_utf8(&data[at..end]).expect("a text header");
        let fields: Vec<&str> = header.split(' ').collect();
        assert_eq!(
            fields[1].parse::<usize>().ok(),
            Some(blobs.len()),
            "{header}"
        );
        let length: usize = fields[3].parse().expect("a length");
        blobs.push(decode(fields[2], &data[end + 1..end + 1 + length]));
        at = end + 1 + length + 1;
    }
    let text = std::str::from_utf8(&data[at..]).expect("cases are text");
    let mut cases = Vec::new();
    let mut case = Vec::new();
    for line in text.lines() {
        if line == "end" {
            cases.push(std::mem::take(&mut case));
        } else {
            case.push(line.to_owned());
        }
    }
    assert!(case.is_empty(), "{name} ends inside a case");
    let cases = expand(&cases);
    Golden { blobs, cases }
}

/// The entries of a tree by path, each as the line that plants it.
type Tree = BTreeMap<String, String>;

/// Applies one `dir`, `link`, `file` or `gone` line to `tree`.
fn change(tree: &mut Tree, line: &str) {
    let fields = match line.split(' ').next() {
        Some("dir" | "gone") => 2,
        Some("link") => 3,
        _ => 4,
    };
    let path = line.splitn(fields, ' ').last().expect("a path");
    if line.starts_with("gone ") {
        assert!(tree.remove(path).is_some(), "{line}: no such entry");
    } else {
        let before = tree.insert(path.to_owned(), line.to_owned());
        assert_ne!(before.as_deref(), Some(line), "changes nothing");
    }
}

fn digest(tree: &[String]) -> String {
    let hash = Sha256::digest(tree.join("\n"));
    hash.iter().take(4).map(|b| format!("{b:02x}")).collect()
}

/// Every entry of `tree` with the directories its paths imply, in the order
/// [`listing`] walks them.
fn walked(tree: &Tree) -> Vec<String> {
    fn walk(tree: &Tree, dir: &Path, out: &mut Vec<String>) {
        let inside = tree
            .iter()
            .filter(|(path, _)| Path::new(path).parent() == Some(dir));
        let (dirs, files): (Vec<_>, Vec<_>) =
            inside.partition(|(_, line)| line.starts_with("dir "));
        out.extend(dirs.iter().chain(&files).map(|(_, line)| (*line).clone()));
        for (path, _) in dirs {
            walk(tree, Path::new(path), out);
        }
    }
    let mut whole = tree.clone();
    for path in tree.keys() {
        for dir in Path::new(path).ancestors().skip(1) {
            let dir = dir.display().to_string();
            if !dir.is_empty() {
                whole.entry(dir.clone()).or_insert(format!("dir {dir}"));
            }
        }
    }
    let mut out = Vec::new();
    walk(&whole, Path::new(""), &mut out);
    out
}

/// Writes out the trees that the cases of a file hold as changes
/// (README.md, "Case files").
fn expand(cases: &[Vec<String>]) -> Vec<Vec<String>> {
    let mut tree = Tree::new();
    let mut out = Vec::new();
    for case in cases {
        let mut rest = case[1..].iter().peekable();
        let inherited = rest.next_if(|line| line.starts_with("from previous "));
        if inherited.is_none() {
            tree.clear();
        }
        let plants = |line: &&String| {
            ["dir ", "link ", "file ", "gone "]
                .iter()
                .any(|kind| line.starts_with(kind))
        };
        while let Some(line) = rest.next_if(plants) {
            change(&mut tree, line);
        }
        let mut whole = vec![case[0].clone()];
        let planted = walked(&tree);
        if let Some(line) = inherited {
            assert_eq!(
                *line,
                format!("from previous {}", digest(&planted)),
                "the tree of case {} changed: check that it still tests what it did",
                out.len()
            );
        }
        whole.extend(planted);
        let mut after = tree.clone();
        for line in rest {
            match line.strip_prefix("after-") {
                Some(line) => change(&mut after, line),
                None => whole.push(line.clone()),
            }
        }
        if case[0].ends_with(" copied") {
            whole.extend(walked(&after).iter().map(|line| format!("after-{line}")));
        } else {
            assert_eq!(after, tree, "only a copied case has a tree after the run");
        }
        out.push(whole);
    }
    out
}

fn git(dir: &Path, args: &[&str], input: &[u8]) -> Vec<u8> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run git");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input)
        .expect("feed git");
    let out = child.wait_with_output().expect("wait for git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    out.stdout
}

#[derive(Default)]
struct GitState {
    blobs: Vec<usize>,
    export: usize,
    head: usize,
    detached: usize,
    config: usize,
    index: usize,
}

fn restore_git(tree: &Path, state: &GitState, blobs: &[Vec<u8>]) {
    git(tree, &["init", "-q"], b"");
    for &blob in &state.blobs {
        git(tree, &["hash-object", "-w", "--stdin"], &blobs[blob]);
    }
    if !blobs[state.export].is_empty() {
        git(tree, &["fast-import", "--quiet"], &blobs[state.export]);
    }
    let head = String::from_utf8_lossy(&blobs[state.head]).into_owned();
    let detached = String::from_utf8_lossy(&blobs[state.detached]).into_owned();
    if !head.is_empty() {
        git(tree, &["symbolic-ref", "HEAD", &head], b"");
    } else if !detached.is_empty() {
        git(tree, &["update-ref", "--no-deref", "HEAD", &detached], b"");
    }
    for line in String::from_utf8_lossy(&blobs[state.config]).lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        git(tree, &["config", key, value], b"");
    }
    if !blobs[state.index].is_empty() {
        git(
            tree,
            &["update-index", "-z", "--index-info"],
            &blobs[state.index],
        );
    }
}

fn plant(root: &Path, kind: &str, fields: &[&str], blobs: &[Vec<u8>]) {
    let blob = |at: usize| &blobs[fields[at].parse::<usize>().expect("a blob id")];
    match kind {
        "dir" => std::fs::create_dir_all(root.join(fields[0])).expect("plant a directory"),
        "link" => std::os::unix::fs::symlink(
            std::str::from_utf8(blob(0)).expect("a text link"),
            root.join(fields[1]),
        )
        .expect("plant a link"),
        "file" => {
            let path = root.join(fields[2]);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("plant a parent");
            std::fs::write(&path, blob(1)).expect("plant a file");
            if fields[0] == "x" {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("make it executable");
            }
        }
        other => panic!("unknown tree entry {other}"),
    }
}

fn listing(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .expect("list a directory")
        .map(|entry| {
            let entry = entry.expect("an entry");
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .filter(|(name, _)| name != ".git")
        .collect();
    entries.sort();
    let rel = |path: &Path| {
        path.strip_prefix(root)
            .expect("under the root")
            .display()
            .to_string()
    };
    let link = |path: &Path| {
        let target = std::fs::read_link(path).expect("read a link");
        format!("link {} {}", target.display(), rel(path))
    };
    let mut dirs = Vec::new();
    for (_, path) in entries.iter().filter(|(_, p)| p.is_dir()) {
        if path.is_symlink() {
            out.push(link(path));
        } else {
            out.push(format!("dir {}", rel(path)));
            dirs.push(path.clone());
        }
    }
    for (_, path) in entries.iter().filter(|(_, p)| !p.is_dir()) {
        if path.is_symlink() {
            out.push(link(path));
            continue;
        }
        let mode = std::fs::metadata(path)
            .expect("stat a file")
            .permissions()
            .mode();
        let x = if mode & 0o100 != 0 { "x" } else { "-" };
        let text = String::from_utf8_lossy(&std::fs::read(path).expect("read a file")).into_owned();
        out.push(format!("file {x} {} {text:?}", rel(path)));
    }
    for path in dirs {
        listing(root, &path, out);
    }
}

fn expected_entry(kind: &str, fields: &[&str], blobs: &[Vec<u8>]) -> String {
    let blob = |at: usize| {
        String::from_utf8_lossy(&blobs[fields[at].parse::<usize>().unwrap()]).into_owned()
    };
    match kind {
        "dir" => format!("dir {}", fields[0]),
        "link" => format!("link {} {}", blob(0), fields[1]),
        _ => format!("file {} {} {:?}", fields[0], fields[2], blob(1)),
    }
}

fn normalized(text: &[u8], swaps: &[(&Path, &str)]) -> String {
    let mut text = String::from_utf8_lossy(text).into_owned();
    for (path, token) in swaps {
        let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let mut forms = vec![real.display().to_string(), path.display().to_string()];
        forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
        for form in forms {
            text = text.replace(&form, token);
        }
    }
    text
}

fn replay(case: &[String], blobs: &[Vec<u8>]) -> Result<(), String> {
    let header: Vec<&str> = case[0].split(' ').collect();
    let (tool, mode) = (header[1], header[2]);
    let scratch = std::env::temp_dir().join(format!(
        "gate-checks-golden-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    ));
    let tree = scratch.join(if tool == "content" { "tree" } else { "t" });
    let lists = scratch.join("lists");
    std::fs::create_dir_all(&scratch).expect("make the scratch directory");
    if tool == "content" || mode != "empty" {
        std::fs::create_dir_all(&tree).expect("make the tree");
    }
    let result = run_case(case, blobs, tool, mode, &scratch, &tree, &lists);
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn run_case(
    case: &[String],
    blobs: &[Vec<u8>],
    tool: &str,
    mode: &str,
    scratch: &Path,
    tree: &Path,
    lists: &Path,
) -> Result<(), String> {
    let text =
        |id: &str| String::from_utf8_lossy(&blobs[id.parse::<usize>().unwrap()]).into_owned();
    let (mut state, mut has_git, mut git_done) = (GitState::default(), false, false);
    let (mut args, mut envs, mut after) = (Vec::new(), Vec::new(), Vec::new());
    let (mut code, mut stdout, mut stderr) = (String::new(), String::new(), String::new());
    for line in &case[1..] {
        let (kind, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let fields: Vec<&str> = rest.splitn(3, ' ').collect();
        let fields: Vec<&str> = match kind {
            "dir" | "after-dir" => vec![rest],
            "link" | "after-link" => rest.splitn(2, ' ').collect(),
            _ => fields,
        };
        if has_git && !git_done && !kind.starts_with("git") {
            restore_git(tree, &state, blobs);
            git_done = true;
        }
        match kind {
            "dir" | "link" | "file" => plant(tree, kind, &fields, blobs),
            "git" => has_git = true,
            "git-blob" => state.blobs.push(fields[0].parse().unwrap()),
            "git-export" => state.export = fields[0].parse().unwrap(),
            "git-head" => state.head = fields[0].parse().unwrap(),
            "git-detached" => state.detached = fields[0].parse().unwrap(),
            "git-config" => state.config = fields[0].parse().unwrap(),
            "git-index" => state.index = fields[0].parse().unwrap(),
            "list" => {
                std::fs::create_dir_all(lists).expect("make the lists");
                std::fs::write(
                    lists.join(rest.split_once(' ').unwrap().1),
                    &blobs[fields[0].parse::<usize>().unwrap()],
                )
                .expect("write a list");
            }
            "arg" => args.push(
                text(fields[0])
                    .replace("<root>", &tree.display().to_string())
                    .replace("<lists>", &lists.display().to_string()),
            ),
            "env" => envs.push((rest.split_once(' ').unwrap().1.to_owned(), text(fields[0]))),
            "code" => code = fields[0].to_owned(),
            "stdout" => stdout = text(fields[0]),
            "stderr" => stderr = text(fields[0]),
            "after-dir" | "after-link" | "after-file" => {
                after.push(expected_entry(&kind["after-".len()..], &fields, blobs))
            }
            other => panic!("unknown directive {other}"),
        }
    }
    let mut command = Command::new(BINARY);
    command
        .arg(tool)
        .args(&args)
        .current_dir(scratch)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs(envs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let combined = tool == "content" && mode == "combined";
    let output = if combined {
        let log = scratch.join("combined.log");
        let file = std::fs::File::create(&log).expect("make the log");
        let status = command
            .stdout(file.try_clone().expect("share the log"))
            .stderr(file)
            .status()
            .expect("run gate-checks");
        std::process::Output {
            status,
            stdout: std::fs::read(&log).expect("read the log"),
            stderr: Vec::new(),
        }
    } else {
        command.output().expect("run gate-checks")
    };
    let swaps: Vec<(&Path, &str)> = if tool == "content" {
        vec![(tree, "<root>"), (lists, "<lists>")]
    } else {
        vec![(tree, "<root>"), (scratch, "<root>")]
    };
    let actual = (
        output
            .status
            .code()
            .map_or("none".to_owned(), |c| c.to_string()),
        normalized(&output.stdout, &swaps),
        normalized(&output.stderr, &swaps),
    );
    let wanted = (code, stdout, stderr);
    if actual != wanted {
        return Err(format!(
            "{args:?}\n  expected {wanted:?}\n  actual   {actual:?}"
        ));
    }
    if tool == "ratchets" && mode == "copied" {
        let mut found = Vec::new();
        listing(tree, tree, &mut found);
        if found != after {
            return Err(format!(
                "{args:?}: the tree after the run differs\n  expected {after:?}\n  actual   {found:?}"
            ));
        }
    }
    Ok(())
}

fn replays(name: &str, cases: usize) {
    let golden = load(name);
    assert_eq!(golden.cases.len(), cases, "{name}: pinned case count");
    let failures: Vec<String> = golden
        .cases
        .iter()
        .enumerate()
        .filter_map(|(at, case)| {
            replay(case, &golden.blobs)
                .err()
                .map(|e| format!("case {at}: {e}"))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{name}: {} of {cases} cases differ:\n{}",
        failures.len(),
        failures
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

macro_rules! golden {
    ($($test:ident: $file:literal, $cases:literal;)*) => {
        $(#[test] fn $test() { replays($file, $cases); })*
        const PINNED: &[&str] = &[$($file),*];
    };
}

golden! {
    planted_comment_cases_match_the_python_reference: "ratchets_comments.cases", 11;
    planted_exec_mode_cases_match_the_python_reference: "ratchets_exec_modes.cases", 19;
    planted_indexing_cases_match_the_python_reference: "ratchets_indexing.cases", 27;
    planted_interface_cases_match_the_python_reference: "ratchets_interface.cases", 10;
    planted_io_and_clock_cases_match_the_python_reference: "ratchets_io_and_clock.cases", 69;
    planted_lib_alias_cases_match_the_python_reference: "ratchets_lib_aliases.cases", 8;
    planted_namespace_cases_match_the_python_reference: "ratchets_namespaces.cases", 252;
    planted_slice_cases_match_the_python_reference: "ratchets_planted_slices.cases", 47;
    planted_registry_cases_match_the_python_reference: "ratchets_registries.cases", 23;
    planted_restricted_api_cases_match_the_python_reference: "ratchets_restricted_apis.cases", 49;
    planted_scripts_owner_cases_match_the_python_reference: "ratchets_scripts_owners.cases", 22;
    planted_signature_cases_match_the_python_reference: "ratchets_signatures.cases", 13;
    planted_size_and_surface_cases_match_the_python_reference: "ratchets_size_and_surface.cases", 43;
    planted_src_top_level_cases_match_the_python_reference: "ratchets_src_top_level.cases", 13;
    planted_suppression_cases_match_the_python_reference: "ratchets_suppressions.cases", 20;
    lexer_fixture_cases_match_the_python_reference: "ratchets_lexer_fixtures.cases", 9;
    word_boundary_neighbour_cases_match_the_python_reference: "ratchets_word_boundaries.cases", 3;
    content_categories_match_the_python_reference: "content_every_category.cases", 7;
    content_clean_trees_and_arguments_match_the_python_reference: "content_clean_trees_and_arguments.cases", 12;
    content_non_ascii_and_case_folding_match_the_python_reference: "content_non_ascii_and_case_folding.cases", 3;
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(|line| line.trim().to_owned()).collect()
}

#[test]
fn a_case_holds_only_what_changed_since_the_previous_one() {
    let first = lines("case ratchets tree\nfile - 0 src/a.rs\nfile - 1 src/b.rs\ncode 0");
    let second = lines(
        "case ratchets copied\nfrom previous 92f8e070\ngone src/b.rs\nfile x 2 src/a.rs\ndir empty\n\
         code 1\nafter-gone empty\nafter-file - 3 out/new.rs",
    );
    let third = lines("case ratchets tree\nfile - 4 c.rs\ncode 0");
    assert_eq!(
        expand(&[first, second, third]),
        [
            lines("case ratchets tree\ndir src\nfile - 0 src/a.rs\nfile - 1 src/b.rs\ncode 0"),
            lines(
                "case ratchets copied\ndir empty\ndir src\nfile x 2 src/a.rs\ncode 1\n\
                 after-dir out\nafter-dir src\nafter-file - 3 out/new.rs\nafter-file x 2 src/a.rs",
            ),
            lines("case ratchets tree\nfile - 4 c.rs\ncode 0"),
        ]
    );
}

#[test]
#[should_panic(expected = "the tree of case 1 changed")]
fn an_edit_that_reaches_a_later_case_fails_until_that_case_changes_too() {
    let later = lines("case ratchets tree\nfrom previous 9fd7b9e5\ncode 0");
    let first = lines("case ratchets tree\nfile - 0 src/a.rs\ncode 0");
    assert_eq!(
        expand(&[first.clone(), later.clone()])[1],
        expand(&[first])[0]
    );
    let edited = lines("case ratchets tree\nfile - 1 src/a.rs\ncode 0");
    expand(&[edited, later]);
}

#[test]
#[should_panic(expected = "changes nothing")]
fn a_line_that_leaves_the_previous_tree_as_it_was_is_refused() {
    let first = lines("case ratchets tree\nfile - 0 src/a.rs\ncode 0");
    let later = lines("case ratchets tree\nfrom previous 0\nfile - 0 src/a.rs\ncode 0");
    expand(&[first, later]);
}

#[test]
fn a_changed_expectation_fails_the_replay() {
    let golden = load("ratchets_interface.cases");
    let case = golden
        .cases
        .iter()
        .find(|case| case[0] == "case ratchets copied")
        .expect("a case with a tree after the run");
    assert_eq!(replay(case, &golden.blobs), Ok(()));
    for kind in ["code ", "stdout ", "stderr ", "after-dir ", "after-file "] {
        let mut changed = case.clone();
        let at = changed
            .iter()
            .position(|line| line.starts_with(kind))
            .expect("the line to change");
        match kind {
            "code " => changed[at] = "code 7".into(),
            "stdout " | "stderr " => changed[at] = format!("{kind}0"),
            _ => drop(changed.remove(at)),
        }
        assert!(replay(&changed, &golden.blobs).is_err(), "{kind}");
    }
}

#[test]
fn every_golden_file_is_replayed() {
    let mut found: Vec<String> = std::fs::read_dir(GOLDEN)
        .expect("list the golden files")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".cases"))
        .collect();
    found.sort();
    let mut pinned: Vec<String> = PINNED.iter().map(|name| (*name).to_owned()).collect();
    pinned.sort();
    assert_eq!(found, pinned);
}

#[test]
fn comment_lines_of_the_lexer_fixtures_match_the_python_reference() {
    let fixtures =
        ["indexing.rs", "lexing.rs", "paths.rs"].map(|name| format!("tests/fixtures/{name}"));
    let output = Command::new(BINARY)
        .arg("comment-lines")
        .args(&fixtures)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run gate-checks comment-lines");
    assert!(output.status.success(), "{output:?}");
    let expected = std::fs::read_to_string(Path::new(GOLDEN).join("comment_lines.expected"))
        .expect("read the pinned comment lines");
    assert!(!expected.is_empty());
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn content_requires_a_blocklist_and_exits_2_without_one() {
    let scratch =
        std::env::temp_dir().join(format!("gate-checks-blocklist-{}", std::process::id()));
    std::fs::create_dir_all(scratch.join("tree/scripts")).expect("make a tree");
    std::fs::write(
        scratch.join("tree/LICENSE"),
        "Apache License\nVersion 2.0\n",
    )
    .expect("write a licence");
    std::fs::write(scratch.join("tree/notes.txt"), "plain words\n").expect("write a note");
    std::fs::write(
        scratch.join("tree/scripts/content-blocklist.txt"),
        "# none\n",
    )
    .expect("write a blocklist");
    let tree = scratch.join("tree").display().to_string();
    for args in [
        vec![tree.as_str()],
        vec!["--committed", &tree],
        vec!["--text-env", "PATH", &tree],
        vec!["--blocklist"],
    ] {
        let output = Command::new(BINARY)
            .arg("content")
            .args(&args)
            .current_dir(&scratch)
            .output()
            .expect("run gate-checks content");
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        if args != ["--blocklist"] {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("--blocklist FILE is required"),
                "{output:?}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
