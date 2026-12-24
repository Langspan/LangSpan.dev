#![cfg(unix)]

use crate::support;
use support::{World, git};

use serde_json::Value;
use std::fs;
crate::fixture!(Fixture);

impl Fixture {
    fn new() -> Self {
        let world = Fixture(
            World::files("ls-moments", &[("a.txt", "base\n"), ("b.txt", "base\n")])
                .committed()
                .owned()
                .published()
                .started(&[]),
        );
        let work = world.work();
        for (branch, file, text) in [("feature-a", "a.txt", "A\n"), ("feature-b", "b.txt", "B\n")] {
            git(&work, &["checkout", "--quiet", "-b", branch, "main"]);
            fs::write(work.join(file), text).unwrap();
            git(&work, &["commit", "--quiet", "-am", branch]);
        }
        git(&work, &["checkout", "--quiet", "main"]);
        world.register("work", &work);
        world
    }
}

#[test]
fn the_event_feed_serves_a_landing_with_its_branch_and_commits() {
    let w = Fixture::new();
    let both = ["feature-a", "feature-b"];
    let verify = ["--", "sh", "-c", "grep -q A a.txt && grep -q B b.txt"];
    let (code, text, err) = w.cli(
        &[
            &[
                "integrate",
                "check",
                "work",
                "--onto",
                "main",
                "--name",
                "unit",
            ][..],
            &both[..],
            &verify[..],
        ]
        .concat(),
    );
    assert_eq!(code, 0, "{text}{err}");
    let (code, text, err) = w.cli(
        &[
            &["land", "work", "--onto", "main", "--name", "unit"][..],
            &both[..],
            &["--apply"][..],
        ]
        .concat(),
    );
    assert_eq!(code, 0, "{text}{err}");
    let landed = git(&w.base.join("hub.git"), &["rev-parse", "refs/heads/main"])
        .trim()
        .to_owned();

    let feed = w.json(&["events", "--after", "0", "--limit", "1000"]);
    let row = feed["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"]["type"] == "landed")
        .unwrap_or_else(|| panic!("no landed row in the feed: {feed}"));
    assert_eq!(row["event"]["landing"]["onto"], "main", "{row}");
    assert_eq!(
        row["event"]["landing"]["commit_oid"],
        landed.as_str(),
        "{row}"
    );
    assert!(
        row["seq"].as_u64().is_some() && row["event"]["at_ms"].is_null(),
        "{row}"
    );
    let inputs = row["event"]["landing"]["inputs"].as_array().unwrap();
    assert!(
        !inputs.is_empty() && inputs.iter().all(Value::is_string),
        "{row}"
    );
    assert_eq!(row["event"]["landing"]["workspace_id"], "work", "{row}");
    assert!(
        feed["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["event"]["type"] != "landed")
            .all(|r| r["event"].get("landing").is_none())
    );
}
