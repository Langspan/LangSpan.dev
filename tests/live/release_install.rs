#![cfg(unix)]
//! Issue #85, against a real published release: the release carries every
//! asset and each archive's attestation verifies, the release's own
//! `install.sh` installs it and writes nothing else, and the npm launcher
//! staged from its `SHA256SUMS` runs the verified binary unchanged.
//!
//! The owner runs it; it downloads from GitHub and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_RELEASE=1 cargo nextest run --test release_install --run-ignored only
//! ```
//!
//! `LANGSPAN_RELEASE=vX.Y.Z` picks a release; the default is the latest.
//! It needs `gh` signed in to github.com, `node` and `npm`. Each test runs
//! in a temporary `HOME`, except `gh`, which a wrapper runs with the real
//! `HOME` so that its own sign-in applies; the test never reads it.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REPO: &str = "Langspan/LangSpan.dev";
const SIGNER: &str = "Langspan/LangSpan.dev/.github/workflows/release.yml";
const TARGETS: [&str; 4] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
];

fn live() -> bool {
    let on = std::env::var_os("LANGSPAN_LIVE_RELEASE").is_some();
    if !on {
        println!("skipped: LANGSPAN_LIVE_RELEASE is not set");
    }
    on
}

fn run(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    output
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The release under test, as `vX.Y.Z`.
fn tag() -> String {
    std::env::var("LANGSPAN_RELEASE").unwrap_or_else(|_| {
        let out = run(Command::new("gh").args([
            "release", "view", "-R", REPO, "--json", "tagName", "--jq", ".tagName",
        ]));
        text(&out.stdout).trim().to_owned()
    })
}

/// A fresh folder with an empty `home` and a `gh` that keeps its sign-in.
struct Scratch {
    base: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "langspan-live-release-{name}-{}",
                std::process::id()
            ));
        let _ = fs::remove_dir_all(&base);
        for dir in ["home", "work", "bin"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        // The real gh, run with the real HOME: on macOS its sign-in is in
        // the login keychain, which gh finds through HOME. The test never
        // reads the sign-in; everything else runs in the temporary home.
        let found = run(Command::new("sh").args(["-c", "command -v gh"]));
        let gh = text(&found.stdout).trim().to_owned();
        let real_home = std::env::var("HOME").unwrap();
        assert!(
            !format!("{gh}{real_home}").contains('\''),
            "a quote in a path"
        );
        let wrapper = base.join("bin/gh");
        fs::write(
            &wrapper,
            format!("#!/bin/sh\nHOME='{real_home}' exec '{gh}' \"$@\"\n"),
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        Self { base }
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    /// A command in the temporary home, with the `gh` wrapper first on PATH.
    fn command(&self, program: &str) -> Command {
        let bin = self.base.join("bin");
        let mut command = if program == "gh" {
            Command::new(bin.join("gh"))
        } else {
            Command::new(program)
        };
        let path = std::env::var("PATH").unwrap();
        command
            .env("HOME", self.home())
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("npm_config_cache", self.base.join("npm-cache"))
            .env_remove("GH_HOST")
            .env_remove("LANGSPAN_STATE_DIR")
            .current_dir(self.work());
        command
    }

    fn download(&self, tag: &str, patterns: &[&str]) {
        let mut gh = self.command("gh");
        gh.args(["release", "download", tag, "-R", REPO, "-D"])
            .arg(self.work());
        for pattern in patterns {
            gh.args(["-p", pattern]);
        }
        run(&mut gh);
    }

    /// Every file under `home`, relative to it.
    fn home_files(&self) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut pending = vec![self.home()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let relative = path.strip_prefix(self.home()).unwrap();
                    found.insert(relative.display().to_string());
                }
            }
        }
        found
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
#[ignore = "downloads a real release from GitHub; run with LANGSPAN_LIVE_RELEASE=1"]
fn the_release_carries_every_asset_and_each_archive_attestation_verifies() {
    if !live() {
        return;
    }
    let tag = tag();
    let scratch = Scratch::new("assets");
    scratch.download(&tag, &[]);

    let mut want: BTreeSet<String> = ["SHA256SUMS", "install.sh"]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    want.insert(format!("langspan-{tag}.sigstore.json"));
    for target in TARGETS {
        want.insert(format!("langspan-{tag}-{target}.tar.gz"));
        want.insert(format!("langspan-{tag}-{target}.cdx.json"));
    }
    let have: BTreeSet<String> = fs::read_dir(scratch.work())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(have, want, "the release assets of {tag}");

    // Every listed digest matches its file, and every asset but the bundle
    // and the list itself is listed.
    let check = run(scratch
        .command("shasum")
        .args(["-a", "256", "-c", "SHA256SUMS"]));
    let checked = text(&check.stdout);
    for name in &want {
        if name == "SHA256SUMS" || name.ends_with(".sigstore.json") {
            continue;
        }
        assert!(
            checked.contains(&format!("{name}: OK")),
            "{name} is not checked by SHA256SUMS: {checked}"
        );
    }

    let bundle = format!("langspan-{tag}.sigstore.json");
    for target in TARGETS {
        let archive = format!("langspan-{tag}-{target}.tar.gz");
        for offline in [false, true] {
            let mut gh = scratch.command("gh");
            gh.args(["attestation", "verify", &archive, "-R", REPO])
                .args(["--signer-workflow", SIGNER, "--hostname", "github.com"]);
            if offline {
                gh.args(["--bundle", &bundle]);
            }
            run(&mut gh);
        }
    }
}

#[test]
#[ignore = "downloads a real release from GitHub; run with LANGSPAN_LIVE_RELEASE=1"]
fn the_release_install_script_installs_the_release_and_writes_nothing_else() {
    if !live() {
        return;
    }
    let tag = tag();
    let scratch = Scratch::new("script");
    scratch.download(&tag, &["install.sh"]);

    let out = run(scratch.command("sh").args(["install.sh", &tag]));
    let stdout = text(&out.stdout);
    assert!(stdout.contains("SHA-256 matches SHA256SUMS"), "{stdout}");
    assert!(
        stdout.contains(&format!(
            "Provenance verified by gh attestation verify: built by {SIGNER}"
        )),
        "{stdout}"
    );

    // The binary is the only file the script left in the home: no host
    // configuration, no shell startup file, no LangSpan state.
    assert_eq!(
        scratch.home_files(),
        BTreeSet::from([".local/bin/langspan".to_owned()])
    );
    let binary = scratch.home().join(".local/bin/langspan");
    let version = run(scratch.command(binary.to_str().unwrap()).arg("--version"));
    let version = text(&version.stdout);
    assert!(
        version.contains(tag.trim_start_matches('v')),
        "--version of the installed binary names {tag}: {version}"
    );
}

#[test]
#[ignore = "downloads a real release from GitHub; run with LANGSPAN_LIVE_RELEASE=1"]
fn the_npm_launcher_runs_the_verified_binary_and_passes_arguments_and_exit_codes_through() {
    if !live() {
        return;
    }
    let tag = tag();
    let scratch = Scratch::new("npm");
    scratch.download(&tag, &["SHA256SUMS"]);
    let staged = scratch.work().join("staged");
    let stage = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/npm/stage.js");
    run(scratch
        .command("node")
        .arg(stage)
        .arg("SHA256SUMS")
        .arg(&staged));
    let pack = run(scratch
        .command("npm")
        .args(["pack", "--silent", "--pack-destination"])
        .arg(scratch.work())
        .arg(&staged));
    let tarball = scratch.work().join(text(&pack.stdout).trim());

    // A real install: the install step downloads the release archive and
    // checks it against the digest the staged package pins.
    let app = scratch.work().join("app");
    fs::create_dir_all(&app).unwrap();
    run(scratch
        .command("npm")
        .args(["install", "--no-audit", "--no-fund", "--prefix"])
        .arg(&app)
        .arg(&tarball));
    let vendor = app.join("node_modules/langspan/vendor/langspan");
    assert!(
        vendor.is_file(),
        "the install step put no binary in vendor/"
    );

    // One success and two usage errors, so a failing status is passed
    // through as well as a zero one.
    for (args, succeeds) in [
        (vec!["--version"], true),
        (vec!["no-such-command", "--with", "two words"], false),
        (vec!["status", "--no-such-flag"], false),
    ] {
        let direct = scratch
            .command(vendor.to_str().unwrap())
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(direct.status.success(), succeeds, "{args:?}: {direct:?}");
        let launched = scratch
            .command("npx")
            .current_dir(&app)
            .args(["--no", "--"])
            .arg("langspan")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(launched.status.code(), direct.status.code(), "{args:?}");
        assert_eq!(text(&launched.stdout), text(&direct.stdout), "{args:?}");
        assert_eq!(text(&launched.stderr), text(&direct.stderr), "{args:?}");
    }
    let version = scratch
        .command(vendor.to_str().unwrap())
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        text(&version.stdout).contains(tag.trim_start_matches('v')),
        "the npm binary names {tag}"
    );
}
