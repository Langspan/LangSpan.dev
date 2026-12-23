//! Properties of `only_reads` (ADR 0011). Compiled into the library's tests
//! from `src/shell/reads.rs`, as it is private to the crate.
//!
//! - Whatever it accepts leaves every file of the directory it runs in as it
//!   was, by the real shell and programs.
//! - A command it accepts is refused once any part of it could write.

use super::only_reads;
use proptest::{prelude::*, test_runner::FileFailurePersistence};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

fn config(cases: u32) -> ProptestConfig {
    let regressions = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/proptest-regressions/properties/shell_reads.txt"
    );
    ProptestConfig {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
        ..ProptestConfig::default()
    }
}

const PROGRAMS: [&str; 20] = [
    "cat", "ls", "wc", "head", "tail", "cut", "tr", "uniq", "diff", "sort", "echo", "printf",
    "sed", "grep", "tee", "touch", "cp", "mv", "true", "basename",
];

/// Options and operands, with those by which one of `PROGRAMS` writes.
const WORDS: [&str; 44] = [
    "a.txt",
    "b.txt",
    "new.txt",
    "sub",
    "-",
    "--",
    "-n",
    "-r",
    "-u",
    "-c",
    "-i",
    "-o",
    "-f1",
    "-d,",
    "-k2",
    "-5",
    "-n1",
    "-onew.txt",
    "-ro",
    "-uonew.txt",
    "--output=new.txt",
    "--output",
    "--outp=new.txt",
    "-i.bak",
    "-ni",
    "-I",
    "-e",
    "p",
    "1p",
    "d",
    "'w new.txt'",
    "'s/o/x/w new.txt'",
    "'s/o/x/'",
    "\"s/a\\|o/x/\"",
    "'1!w new.txt'",
    "\"o\\|x\"",
    "x=1",
    "2>&1",
    "2>/dev/null",
    ">/dev/null",
    ">new.txt",
    "2>new.txt",
    ">>a.txt",
    "'a b'",
];

fn command() -> impl Strategy<Value = String> {
    let part = (
        prop::sample::select(&PROGRAMS[..]),
        prop::collection::vec(prop::sample::select(&WORDS[..]), 0..5),
        prop::sample::select(&[" | ", " && ", "; "][..]),
    )
        .prop_map(|(program, words, join)| format!("{join}{program} {}", words.join(" ")));
    prop::collection::vec(part, 1..4).prop_map(|parts| {
        let line = parts.concat();
        line.trim_start_matches([' ', '|', '&', ';']).to_owned()
    })
}

fn files(directory: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (path.display().to_string(), fs::read(&path).ok())
        })
        .collect()
}

struct Directory(std::path::PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("ls-only-reads-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("sub")).unwrap();
        fs::write(path.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(path.join("b.txt"), "two\ntwo,o\n").unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_only_reads_changes_no_file_when_it_runs() {
    let directory = Directory::new();
    let before = files(&directory.0);
    let ran = std::cell::Cell::new(0);
    let mut runner = proptest::test_runner::TestRunner::new(config(3000));
    runner
        .run(&command(), |line| {
            if only_reads(&line) {
                ran.set(ran.get() + 1);
                Command::new("/bin/sh")
                    .args(["-c", &line])
                    .current_dir(&directory.0)
                    .stdin(std::process::Stdio::null())
                    .output()
                    .unwrap();
                prop_assert_eq!(files(&directory.0), before.clone(), "{}", line);
            }
            Ok(())
        })
        .unwrap();
    assert!(ran.get() > 50, "{}", ran.get());
}

const HARMLESS: [&str; 12] = [
    "ls -la src | head -5",
    "cd /work/app && grep -rn \"fn main\\|mod \" src --include='*.rs' | cut -d: -f1 | sort -u",
    "sed -n '10,20p' a.txt",
    "cat a.txt 2>/dev/null",
    "tail -n 20 a.txt 2>&1",
    "head -c 100 a.txt; wc -l a.txt b.txt",
    "sort -t, -k2 a.txt | uniq -c",
    "diff -u a.txt b.txt",
    "echo done; pwd",
    "printf '%s\\n' x=1 y",
    "sleep 5 && tail -5 a.txt",
    "tr a-z A-Z",
];

/// Each looks like a reader and writes, runs another program, or may.
const WRITES: [&str; 58] = [
    "sort -o a.txt a.txt",
    "sort -oa.txt b.txt",
    "sort -ro a.txt b.txt",
    "sort a.txt -o b.txt",
    "sort --output=a.txt b.txt",
    "sort --out a.txt b.txt",
    "sort --compress-program=./x a.txt",
    "sort -T . a.txt",
    "uniq a.txt b.txt",
    "uniq -c - b.txt",
    "uniq -- a.txt b.txt",
    "sed -i s/a/b/ a.txt",
    "sed -n -i.bak p a.txt",
    "sed -I .bak p a.txt",
    "sed -n 'w b.txt' a.txt",
    "sed 's/a/b/w b.txt' a.txt",
    "sed '1e touch b.txt' a.txt",
    "sed 's/a/b/e' a.txt",
    "sed -f script a.txt",
    "sed \"s/a\\|b/c/w b.txt\" a.txt",
    "cat a.txt > b.txt",
    "cat a.txt >> b.txt",
    "cat a.txt >| b.txt",
    "cat a.txt &> b.txt",
    "cat a.txt 2> b.txt",
    "cat a.txt 3>b.txt",
    "cat < a.txt",
    "cat <(touch b.txt)",
    "cat a.txt | tee b.txt",
    "cat a.txt | xargs rm",
    "cat $(touch b.txt)",
    "cat `touch b.txt`",
    "echo \"$(touch b.txt)\"",
    "echo \"`touch b.txt`\"",
    "echo \"\\\\$(touch b.txt)\"",
    "cat \"$F\"",
    "ls *.txt",
    "ls & touch b.txt",
    "ls || touch b.txt",
    "ls\ntouch b.txt",
    "PATH=. ls",
    "LESSOPEN=x cat a.txt",
    "GREP_OPTIONS=x; ls",
    "diff -l a.txt b.txt",
    "grep -r x . --out=b.txt",
    "find . -delete",
    "find . -exec rm {} +",
    "rg --pre ./x a",
    "less a.txt",
    "git diff --output=b.txt",
    "git log",
    "git status",
    "git -c core.pager=./x log",
    "langspan land",
    "env ls",
    "awk '{print > \"b.txt\"}' a.txt",
    "date -s now",
    "./ls",
];

#[test]
fn a_command_that_looks_harmless_and_writes_does_not_only_read() {
    for line in HARMLESS {
        assert!(only_reads(line), "{line}");
    }
    for line in WRITES {
        assert!(!only_reads(line), "{line}");
    }
    assert!(!only_reads(""));
    assert!(!only_reads(&format!("cat {}", "a ".repeat(8 * 1024))));
}

proptest! {
    #![proptest_config(config(512))]

    /// Joined to a reader in any order, a writer is never hidden by it.
    #[test]
    fn a_reader_beside_a_writer_does_not_hide_it(
        reader in prop::sample::select(&HARMLESS[..]),
        writer in prop::sample::select(&WRITES[..]),
        join in prop::sample::select(&[" | ", " && ", "; ", " || ", "\n", " & "][..]),
        first in any::<bool>(),
    ) {
        let (one, two) = if first { (writer, reader) } else { (reader, writer) };
        let line = format!("{one}{join}{two}");
        prop_assert!(!only_reads(&line), "{}", line);
    }

    /// Nothing before or after an expansion makes it look like literal text.
    #[test]
    fn an_expansion_anywhere_is_never_literal(
        before in "[a-z ./\\\\-]{0,12}",
        after in "[a-z ./-]{0,12}",
        expansion in prop::sample::select(&["$(touch b)", "`touch b`", "$X", "${X:=y}"][..]),
        quoted in any::<bool>(),
    ) {
        let escaped = before.len() - before.trim_end_matches('\\').len();
        prop_assume!(escaped.is_multiple_of(2));
        let quote = if quoted { "\"" } else { "" };
        let line = format!("echo {quote}{before}{expansion}{after}{quote}");
        prop_assert!(!only_reads(&line), "{}", line);
    }
}
