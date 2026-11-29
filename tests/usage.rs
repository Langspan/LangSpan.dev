//! The usage reader (#62) over a transcript recorded from a real Claude Code
//! run (message text scrubbed). These tests read real files because the file
//! offset and the read bound are what they verify.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use langspan::usage::read_new;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A private directory removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "ls-usage-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/usage/claude-code-transcript.jsonl")
}

#[test]
fn counts_each_message_once_and_names_the_model() {
    let delta = read_new(&fixture(), 0, 1 << 20).unwrap();
    assert_eq!(delta.turns, 2);
    assert_eq!(delta.input_tokens, 4);
    assert_eq!(delta.output_tokens, 539 + 375);
    assert_eq!(delta.cache_read_tokens, 28303 + 56465);
    assert_eq!(delta.cache_write_tokens, 28162 + 1728);
    assert_eq!(delta.model.as_deref(), Some("claude-fable-5-2"));
    assert_eq!(delta.unread_lines, 0);
    assert_eq!(delta.offset, std::fs::metadata(fixture()).unwrap().len());
}

#[test]
fn no_text_leaves_the_reader() {
    let delta = read_new(&fixture(), 0, 1 << 20).unwrap();
    let shown = format!("{delta:?}");
    assert!(!shown.contains("PRIVATE"), "{shown}");
}

#[test]
fn a_long_transcript_is_read_in_bounded_calls_that_add_up() {
    let whole = read_new(&fixture(), 0, 1 << 20).unwrap();
    let (mut offset, mut output, mut calls) = (0, 0, 0);
    while offset < whole.offset {
        let part = read_new(&fixture(), offset, 700).unwrap();
        assert!(part.offset > offset, "a call must make progress");
        assert!(part.offset - offset <= 700);
        offset = part.offset;
        output += part.output_tokens;
        calls += 1;
    }
    assert!(calls > 1, "the bound forced several calls");
    // The two messages' lines fall in different calls here, so each is
    // counted once; a message split across calls would count in both.
    assert!(output >= whole.output_tokens);
}

#[test]
fn a_line_still_being_written_waits_for_the_next_call() {
    let dir = Dir::new();
    let path = dir.path().join("t.jsonl");
    let mut file = std::fs::File::create(&path).unwrap();
    let line =
        br#"{"type":"assistant","message":{"id":"m1","model":"m","usage":{"output_tokens":7}}}"#;
    file.write_all(line).unwrap();
    let first = read_new(&path, 0, 1 << 20).unwrap();
    assert_eq!((first.turns, first.offset), (0, 0));
    file.write_all(b"\n").unwrap();
    let second = read_new(&path, first.offset, 1 << 20).unwrap();
    assert_eq!((second.turns, second.output_tokens), (1, 7));
}

#[test]
fn a_line_over_the_bound_is_passed_and_counted_unread() {
    let dir = Dir::new();
    let path = dir.path().join("t.jsonl");
    std::fs::write(&path, vec![b'x'; 5000]).unwrap();
    let delta = read_new(&path, 0, 1000).unwrap();
    assert_eq!((delta.offset, delta.unread_lines), (1000, 1));
}

#[test]
fn a_replaced_shorter_file_is_read_from_the_start() {
    let delta = read_new(&fixture(), u64::MAX, 1 << 20).unwrap();
    assert_eq!(delta.turns, 2);
}

#[test]
fn a_missing_transcript_names_the_file() {
    let error = read_new(&PathBuf::from("/nonexistent/t.jsonl"), 0, 10).unwrap_err();
    assert!(
        error.to_string().contains("/nonexistent/t.jsonl"),
        "{error}"
    );
}
