#![cfg(unix)]

use release_smoke::contents::{self, ARCHIVE_REQUIRED, TARGETS};
use release_smoke::packaged::{self, Candidate, Options, find_tool, sha256};
use release_smoke::proc;
use release_smoke::report::{Status, TOTAL};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(120);

fn candidate() -> PathBuf {
    let binary = std::env::var_os("LANGSPAN_SMOKE_BINARY").expect(
        "set LANGSPAN_SMOKE_BINARY to a release build of langspan, such as target/release/langspan",
    );
    std::path::absolute(binary).unwrap()
}

fn source() -> PathBuf {
    std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

fn ok(command: &mut Command) -> String {
    proc::run(command, LIMIT)
        .unwrap()
        .require_success()
        .unwrap()
        .stdout
        .clone()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("release-smoke-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

enum Damage {
    Intact,
    Omit(&'static str),
    Extra(&'static str),
    BinaryNotExecutable,
}

fn release_dir(name: &str, damage: Damage) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    let binary = candidate();
    let said = ok(Command::new(&binary).arg("--version"));
    let version = said.trim().strip_prefix("langspan ").unwrap().to_owned();
    let stem = contents::archive_stem(&version, contents::host_target().unwrap());
    let folder = dir.join("src").join(&stem);
    std::fs::create_dir_all(&folder).unwrap();
    let omit = match damage {
        Damage::Omit(file) => Some(file),
        _ => None,
    };
    for file in ARCHIVE_REQUIRED.iter().filter(|file| Some(**file) != omit) {
        let from = match *file {
            "langspan" => binary.clone(),
            "THIRD-PARTY-LICENSES.html" => source().join("packaging/about.hbs"),
            other => source().join(other),
        };
        std::fs::copy(from, folder.join(file)).unwrap();
    }
    if let Damage::Extra(file) = damage {
        std::fs::write(folder.join(file), "{}\n").unwrap();
    }
    if let Damage::BinaryNotExecutable = damage {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            folder.join("langspan"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
    }
    let archive = dir.join(format!("{stem}.tar.gz"));
    ok(Command::new(find_tool("tar").unwrap())
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(dir.join("src"))
        .arg(&stem));
    let digest = sha256(&archive).unwrap();
    let sums: String = TARGETS
        .iter()
        .map(|(_, _, target)| {
            format!(
                "{digest}  {}.tar.gz\n",
                contents::archive_stem(&version, target)
            )
        })
        .collect();
    std::fs::write(dir.join("SHA256SUMS"), sums).unwrap();
    let staged = dir.join("npm");
    ok(Command::new(find_tool("node").unwrap())
        .arg(source().join("packaging/npm/stage.js"))
        .arg(dir.join("SHA256SUMS"))
        .arg(&staged));
    ok(Command::new(find_tool("npm").unwrap())
        .current_dir(&staged)
        .args(["pack", "--pack-destination"])
        .arg(&dir));
    let tarball = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "tgz"))
        .unwrap();
    (dir, tarball)
}

fn strip(tarball: &Path, file: &str) -> PathBuf {
    let dir = tarball.parent().unwrap().join("stripped");
    std::fs::create_dir_all(&dir).unwrap();
    let tar = find_tool("tar").unwrap();
    ok(Command::new(&tar)
        .arg("-xzf")
        .arg(tarball)
        .arg("-C")
        .arg(&dir));
    std::fs::remove_file(dir.join(file)).unwrap();
    let stripped = tarball.with_file_name("stripped.tgz");
    ok(Command::new(&tar)
        .arg("-czf")
        .arg(&stripped)
        .arg("-C")
        .arg(&dir)
        .arg("package"));
    stripped
}

fn add(tarball: &Path, file: &str) -> PathBuf {
    let dir = tarball.parent().unwrap().join("added");
    std::fs::create_dir_all(&dir).unwrap();
    let tar = find_tool("tar").unwrap();
    ok(Command::new(&tar)
        .arg("-xzf")
        .arg(tarball)
        .arg("-C")
        .arg(&dir));
    std::fs::write(dir.join(file), "{}\n").unwrap();
    let added = tarball.with_file_name("added.tgz");
    ok(Command::new(&tar)
        .arg("-czf")
        .arg(&added)
        .arg("-C")
        .arg(&dir)
        .arg("package"));
    added
}

fn smoke(candidate: Candidate) -> packaged::Outcome {
    timed_smoke(candidate, Duration::from_millis(4))
}

fn timed_smoke(candidate: Candidate, fixed_time: Duration) -> packaged::Outcome {
    packaged::run(&Options {
        candidate,
        upgrade_from: None,
        source: source(),
        keep: false,
        fixed_time: Some(fixed_time),
    })
}

fn failed_step(outcome: &packaged::Outcome) -> (String, String) {
    let failed = outcome
        .steps
        .iter()
        .find(|step| step.step != TOTAL && step.status == Status::Fail)
        .unwrap_or_else(|| panic!("no step failed: {:?}", outcome.steps));
    (failed.step.clone(), failed.detail.clone())
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn the_packed_candidate_installs_and_runs_end_to_end() {
    let outcome = smoke(Candidate::Binary(candidate()));
    assert_eq!(outcome.error, None, "{:#?}", outcome.steps);
    let names: Vec<&str> = outcome.steps.iter().map(|s| s.step.as_str()).collect();
    assert_eq!(
        names,
        [
            "stage",
            "tarball-contents",
            "npm-install",
            "version",
            "daemon",
            "doctor",
            "init",
            "land-refused",
            "agree",
            "land",
            "replay",
            "two-sessions",
            "startup-time",
            "replay-time",
            "daemon-stop",
            TOTAL
        ]
    );
    let no_yes = packaged::nobody_can_agree(cfg!(target_os = "macos"), &proc::above_this());
    for step in &outcome.steps {
        let is_skipped = no_yes && step.step == "land";
        let expected = if is_skipped {
            Status::Skip
        } else {
            Status::Pass
        };
        assert_eq!(step.status, expected, "{step:?}");
    }
}

#[test]
fn nobody_can_agree_only_under_a_shell_that_launchd_started() {
    let chain = |names: &[&str]| -> Vec<proc::Parent> {
        let first = u32::try_from(names.len()).unwrap();
        let pids = (1..=first).rev();
        pids.zip(names)
            .map(|(pid, name)| proc::Parent {
                pid,
                parent: pid - 1,
                name: (*name).into(),
            })
            .collect()
    };
    let runner = chain(&[
        "cargo",
        "bash",
        "Runner.Worker",
        "Runner.Listener",
        "hosted-compute-agent",
        "bash",
        "launchd",
    ]);
    assert!(packaged::nobody_can_agree(true, &runner));
    assert!(packaged::nobody_can_agree(
        true,
        &chain(&["cargo", "-zsh", "launchd"])
    ));
    assert!(!packaged::nobody_can_agree(false, &runner));
    for person_or_agent in [
        &["cargo", "-zsh", "login", "Terminal", "launchd"][..],
        &["cargo", "zsh", "claude", "Claude", "launchd"],
        &["cargo", "bash"],
        &["launchd"],
        &[],
    ] {
        let above = chain(person_or_agent);
        assert!(!packaged::nobody_can_agree(true, &above), "{above:?}");
    }
    assert!(!packaged::nobody_can_agree(true, &runner[..6]));
}

#[test]
fn a_median_over_its_limit_fails_and_one_at_the_limit_passes() {
    let ms = Duration::from_millis;
    let samples = [ms(30), ms(12), ms(11), ms(40), ms(13)];
    let error = packaged::within(ms(12), &samples).unwrap_err();
    assert!(
        error.starts_with("took 13 ms (median of 5), over the limit of 12 ms"),
        "{error}"
    );
    assert_eq!(
        packaged::within(ms(13), &samples).unwrap(),
        "13 ms (median), limit 13 ms"
    );
    assert!(packaged::within(ms(13), &[]).is_err());
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn a_candidate_that_starts_or_replays_too_slowly_fails_at_that_step() {
    for (time, step) in [(21, "startup-time"), (11, "replay-time")] {
        let slow = timed_smoke(Candidate::Binary(candidate()), Duration::from_millis(time));
        let (failed, detail) = failed_step(&slow);
        assert_eq!(failed, step, "{:#?}", slow.steps);
        assert!(detail.contains("over the limit"), "{detail}");
        let _ = std::fs::remove_dir_all(&slow.base);
    }
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn an_intact_release_directory_passes_and_a_stripped_tarball_fails() {
    let (dir, tarball) = release_dir("intact", Damage::Intact);
    let intact = smoke(Candidate::Release {
        dir: dir.clone(),
        tarball: Some(tarball.clone()),
    });
    assert_eq!(intact.error, None, "{:#?}", intact.steps);
    let stripped = smoke(Candidate::Release {
        dir: dir.clone(),
        tarball: Some(strip(&tarball, "package/install.js")),
    });
    assert_eq!(
        failed_step(&stripped).0,
        "tarball-contents",
        "{:#?}",
        stripped.steps
    );
    assert!(
        failed_step(&stripped)
            .1
            .contains("lacks package/install.js"),
        "{:#?}",
        stripped.steps
    );
    let _ = std::fs::remove_dir_all(&stripped.base);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn a_release_archive_without_its_notices_fails_before_install() {
    let (dir, _) = release_dir("no-notice", Damage::Omit("NOTICE"));
    let outcome = smoke(Candidate::Release {
        dir: dir.clone(),
        tarball: None,
    });
    let (step, detail) = failed_step(&outcome);
    assert_eq!(step, "stage", "{:#?}", outcome.steps);
    assert!(detail.contains("/NOTICE"), "{detail}");
    let _ = std::fs::remove_dir_all(&outcome.base);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn a_release_archive_whose_binary_is_not_executable_fails_before_install() {
    let (dir, _) = release_dir("mode-644", Damage::BinaryNotExecutable);
    let outcome = smoke(Candidate::Release {
        dir: dir.clone(),
        tarball: None,
    });
    let (step, detail) = failed_step(&outcome);
    assert_eq!(step, "stage", "{:#?}", outcome.steps);
    assert!(
        detail.contains("/langspan with mode -rw-r--r--"),
        "{detail}"
    );
    let _ = std::fs::remove_dir_all(&outcome.base);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn an_npm_tarball_with_a_file_outside_its_allowlist_fails_before_install() {
    let (dir, tarball) = release_dir("npm-extra", Damage::Intact);
    let outcome = smoke(Candidate::Release {
        dir: dir.clone(),
        tarball: Some(add(&tarball, "package/install.js.map")),
    });
    let (step, detail) = failed_step(&outcome);
    assert_eq!(step, "tarball-contents", "{:#?}", outcome.steps);
    assert!(detail.contains("package/install.js.map"), "{detail}");
    let _ = std::fs::remove_dir_all(&outcome.base);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "builds and installs a package; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn a_release_archive_with_a_file_outside_its_allowlist_fails_before_install() {
    let (dir, _) = release_dir("archive-extra", Damage::Extra("langspan.d"));
    let outcome = smoke(Candidate::Release {
        dir: dir.clone(),
        tarball: None,
    });
    let (step, detail) = failed_step(&outcome);
    assert_eq!(step, "stage", "{:#?}", outcome.steps);
    assert!(detail.contains("/langspan.d"), "{detail}");
    let _ = std::fs::remove_dir_all(&outcome.base);
    let _ = std::fs::remove_dir_all(&dir);
}
