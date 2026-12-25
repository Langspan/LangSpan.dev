//! The versions the documents state are the ones in the code: the wire
//! protocol and the store's schema in the threat model and in `docs/usage/`,
//! the crate's own on the status page, and only published releases elsewhere.

use std::{fs, path::Path};

const STATUS: &str = "docs/IMPLEMENTATION_STATUS.md";
const THREATS: &str = "docs/security/threat-model.md";
const OWN: &str = env!("CARGO_PKG_VERSION");

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn words(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The numbers that follow `phrase` in `text`.
fn stated(text: &str, phrase: &str) -> Vec<i64> {
    let after = text.split(phrase).skip(1);
    let digits = after.map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next().unwrap());
    digits.filter_map(|digits| digits.parse().ok()).collect()
}

#[test]
fn a_protocol_no_release_had_comes_with_a_schema_no_release_had() {
    let of_the_releases = [(10, 4), (11, 9), (12, 11)];
    let protocol = i64::from(langspan::protocol::PROTOCOL_VERSION);
    let schema = stated(&read("src/store.rs"), "const SCHEMA_VERSION: i64 = ")[0];
    for (its_protocol, its_schema) in of_the_releases {
        assert!(
            protocol == its_protocol || schema > its_schema,
            "a program of protocol {its_protocol} could write to the store of this one: raise SCHEMA_VERSION above {its_schema}"
        );
    }
}

#[test]
fn the_documents_state_the_protocol_and_the_schema_of_the_code() {
    let text = "protocol 10, not 9. the wire protocol is version 10; marker version 4";
    assert_eq!(stated(text, "protocol "), [10]);
    assert_eq!(stated(text, "protocol is version "), [10]);
    let protocol = i64::from(langspan::protocol::PROTOCOL_VERSION);
    let schema = stated(&read("src/store.rs"), "const SCHEMA_VERSION: i64 = ")[0];
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/usage");
    let mut usage = read("docs/usage.md");
    for page in fs::read_dir(folder).unwrap() {
        usage += &fs::read_to_string(page.unwrap().path()).unwrap();
    }
    for (name, text) in [
        (THREATS, words(&read(THREATS))),
        ("docs/usage", words(&usage)),
    ] {
        let mut protocols = stated(&text, "protocol ");
        protocols.extend(stated(&text, "protocol is version "));
        let schemas = stated(&text, "schema marker version ");
        for (what, stated, own) in [
            ("protocol", protocols, protocol),
            ("schema", schemas, schema),
        ] {
            assert!(!stated.is_empty(), "{name} states no {what} version");
            assert!(
                stated.iter().all(|n| *n == own),
                "{name}: {what} {stated:?}, not {own}"
            );
        }
    }
}

/// Every `vX.Y.Z` in `text`, but not a format's example ("like `v1.2.3`").
fn releases(text: &str) -> Vec<String> {
    let text = text.replace("like `v", "");
    let named = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'));
    let named = named.map(|word| word.trim_end_matches('.'));
    let release = |word: &&str| {
        let parts = word
            .strip_prefix('v')
            .map(|rest| rest.split('.').map(str::parse::<u32>));
        parts.is_some_and(|parts| parts.clone().count() == 3 && parts.clone().all(|n| n.is_ok()))
    };
    named.filter(release).map(str::to_owned).collect()
}

#[test]
fn only_published_releases_are_named() {
    let named = releases("Since v0.1.0. On v0.9.0 (run 1), v2, like `v1.2.3`.");
    assert_eq!(named, ["v0.1.0", "v0.9.0"]);
    let changelog = read("CHANGELOG.md");
    let published = |version: &str| {
        changelog.contains(&format!("\n## [{version}]("))
            || changelog.contains(&format!("\n## {version} ("))
    };
    assert!(published(OWN), "CHANGELOG.md has no {OWN}");
    for page in [THREATS, STATUS] {
        for release in releases(&read(page)) {
            assert!(published(&release[1..]), "{page} names {release}");
        }
    }
}

/// A release pull request bumps `Cargo.toml`, so it must bump the status page
/// with it, or main goes red the moment it merges (#644): release-please
/// rewrites the lines that carry its marker.
#[test]
fn a_release_bumps_the_status_page() {
    let status = read(STATUS);
    let summary =
        format!("\n## Current summary: version {OWN} <!-- x-release-please-version -->\n");
    assert!(status.contains(&summary), "{STATUS} lacks {summary}");
    let elsewhere = status
        .replacen(&summary, "", 1)
        .replace(&format!("v{OWN}"), "");
    for line in elsewhere.lines().filter(|line| line.contains(OWN)) {
        assert!(line.contains("x-release-please-version"), "{line}");
    }
    let config: serde_json::Value =
        serde_json::from_str(&read("release-please-config.json")).unwrap();
    let extra = config["packages"]["."]["extra-files"].as_array().unwrap();
    assert!(extra.contains(&serde_json::json!({"type": "generic", "path": STATUS})));
}
