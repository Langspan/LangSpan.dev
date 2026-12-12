use release_smoke::contents::{self, ARCHIVE_REQUIRED, NPM_REQUIRED};

fn listing(names: &[&str]) -> String {
    names.iter().map(|name| format!("{name}\n")).collect()
}

#[test]
fn an_intact_npm_tarball_lacks_nothing() {
    let mut names = NPM_REQUIRED.to_vec();
    names.push("package/extra.txt");
    assert!(contents::missing(&listing(&names), "", NPM_REQUIRED).is_empty());
}

#[test]
fn each_file_stripped_from_the_npm_tarball_is_named() {
    for stripped in NPM_REQUIRED {
        let names: Vec<&str> = NPM_REQUIRED
            .iter()
            .copied()
            .filter(|name| name != stripped)
            .collect();
        assert_eq!(
            contents::missing(&listing(&names), "", NPM_REQUIRED),
            [stripped.to_string()]
        );
    }
}

#[test]
fn each_file_stripped_from_a_release_archive_is_named_under_its_folder() {
    let stem = contents::archive_stem("1.2.3", "x86_64-unknown-linux-gnu");
    let full: Vec<String> = std::iter::once(format!("{stem}/"))
        .chain(
            ARCHIVE_REQUIRED
                .iter()
                .map(|name| format!("./{stem}/{name}")),
        )
        .collect();
    let prefix = format!("{stem}/");
    let all: Vec<&str> = full.iter().map(String::as_str).collect();
    assert!(contents::missing(&listing(&all), &prefix, ARCHIVE_REQUIRED).is_empty());
    let without_binary: Vec<&str> = all
        .iter()
        .copied()
        .filter(|name| !name.ends_with("/langspan"))
        .collect();
    assert_eq!(
        contents::missing(&listing(&without_binary), &prefix, ARCHIVE_REQUIRED),
        [format!("{stem}/langspan")]
    );
}

#[test]
fn the_version_and_a_pinned_digest_come_from_sha256sums() {
    let digest = "0f".repeat(32);
    let sums = format!(
        "{}  install.sh\n{digest} *langspan-v0.57.0-aarch64-apple-darwin.tar.gz\n",
        "1".repeat(64)
    );
    assert_eq!(contents::version_of(&sums).as_deref(), Some("0.57.0"));
    assert_eq!(
        contents::sums_line(&sums, "langspan-v0.57.0-aarch64-apple-darwin.tar.gz"),
        Some(digest.as_str())
    );
    assert_eq!(contents::sums_line(&sums, "missing.tar.gz"), None);
}

#[cfg(unix)]
#[test]
fn only_paths_inside_the_scratch_directory_count_as_contained() {
    let base = std::path::Path::new("/tmp/rs-1-0");
    let text = "ok at /tmp/rs-1-0/h/.local/state/langspan: fine\n\
                {\"detail\":\"/tmp/rs-1-0x/h\"} and /home/user/.claude, then /tmp/rs-1-0.";
    assert_eq!(
        release_smoke::packaged::outside(text, base),
        ["/tmp/rs-1-0x/h", "/home/user/.claude"]
    );
}

#[test]
fn a_binary_packed_without_every_execute_bit_is_reported_from_bsd_and_gnu_listings() {
    let bsd = "drwxr-xr-x  0 u  g        0 Dec 10 13:00 langspan-v1-x/\n\
               -rw-r--r--  0 u  g 62860112 Dec 10 13:00 langspan-v1-x/langspan\n\
               -rw-r--r--  0 u  g     1000 Dec 10 13:00 langspan-v1-x/NOTICE\n";
    let gnu = "-rwxr--r-- u/g 62860112 2026-12-10 13:00 ./langspan-v1-x/langspan\n";
    let fine = "-rwxr-xr-x u/g 62860112 2026-12-10 13:00 langspan-v1-x/langspan\n";
    let name = "langspan-v1-x/langspan";
    let entries = contents::verbose_entries(bsd);
    assert_eq!(
        contents::names(&entries),
        "langspan-v1-x/\nlangspan-v1-x/langspan\nlangspan-v1-x/NOTICE\n"
    );
    assert_eq!(
        contents::not_executable_by_all(&entries, name).as_deref(),
        Some("-rw-r--r--")
    );
    assert_eq!(
        contents::not_executable_by_all(&contents::verbose_entries(gnu), name).as_deref(),
        Some("-rwxr--r--")
    );
    assert_eq!(
        contents::not_executable_by_all(&contents::verbose_entries(fine), name),
        None
    );
}

#[cfg(unix)]
mod installed {
    use release_smoke::packaged::{executable, host_home_leak, resolves_inside};
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("release-smoke-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn an_installed_file_without_an_execute_bit_fails() {
        let dir = scratch("exec");
        let plain = dir.join("langspan");
        std::fs::write(&plain, "not a program\n").unwrap();
        let error = executable(&plain).unwrap_err();
        assert!(
            error.contains("is not an executable file (mode 100644)"),
            "{error}"
        );
        let runnable = dir.join("sh");
        std::fs::copy("/bin/sh", &runnable).unwrap();
        assert_eq!(executable(&runnable), Ok(()));
        let missing = executable(&dir.join("absent")).unwrap_err();
        assert!(missing.contains("is missing after install"), "{missing}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_installed_command_that_resolves_outside_home_fails() {
        let dir = scratch("resolve");
        let home = dir.join("home");
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::write(dir.join("elsewhere.js"), "").unwrap();
        std::fs::write(home.join("inside.js"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("elsewhere.js"), home.join("bin/out")).unwrap();
        std::os::unix::fs::symlink(home.join("inside.js"), home.join("bin/in")).unwrap();
        let error = resolves_inside(&home.join("bin/out"), &home).unwrap_err();
        assert!(error.contains("outside the isolated HOME"), "{error}");
        assert_eq!(resolves_inside(&home.join("bin/in"), &home), Ok(()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_host_home_in_output_fails_unless_it_is_a_path_entry_the_harness_passed_in() {
        let home = "/Users/owner";
        let node_dir = PathBuf::from("/Users/owner/.nvm/versions/node/v22/bin");
        let passed_in = [node_dir, Path::new("/usr/bin").to_owned()];
        assert!(host_home_leak(
            "state at /Users/owner/.local/state/langspan",
            home,
            &passed_in
        ));
        assert!(!host_home_leak(
            "npm warn: /Users/owner/.nvm/versions/node/v22/bin/node is old",
            home,
            &passed_in
        ));
        assert!(host_home_leak(
            "/Users/owner/.nvm/versions/node/v22/bin/node read /Users/owner/.npmrc",
            home,
            &passed_in
        ));
        assert!(!host_home_leak("nothing personal here", home, &[]));
    }
}

fn put(block: &mut [u8], at: usize, text: &str) {
    block[at..at + text.len()].copy_from_slice(text.as_bytes());
}

fn tar_entry(name: &str, kind: u8, uname: &str, gname: &str, data: &[u8]) -> Vec<u8> {
    let mut block = vec![0u8; 512];
    put(&mut block, 0, name);
    put(&mut block, 108, "0000000");
    put(&mut block, 116, "0000000");
    put(&mut block, 124, &format!("{:011o}", data.len()));
    block[156] = kind;
    put(&mut block, 257, "ustar");
    put(&mut block, 265, uname);
    put(&mut block, 297, gname);
    let mut padded = data.to_vec();
    padded.resize(data.len().div_ceil(512) * 512, 0);
    block.extend(padded);
    block
}

fn tar_of(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut tar: Vec<u8> = entries.concat();
    tar.extend([0u8; 1024]);
    tar
}

fn pax(key: &str, value: &str) -> Vec<u8> {
    let body = format!(" {key}={value}\n");
    let mut length = body.len() + 1;
    while format!("{length}{body}").len() != length {
        length += 1;
    }
    format!("{length}{body}").into_bytes()
}

#[test]
fn a_tar_with_numeric_or_empty_owners_has_no_owner_problem() {
    let tar = tar_of(&[
        tar_entry("state.sqlite3", b'0', "", "", &[1; 700]),
        tar_entry("config.json", b'0', "0", "0", b"{}"),
    ]);
    assert_eq!(
        contents::tar_owner_problems(&tar, "someone"),
        Vec::<String>::new()
    );
}

#[test]
fn a_tar_naming_an_owner_or_group_is_reported() {
    let tar = tar_of(&[
        tar_entry("a", b'0', "", "", &[1; 600]),
        tar_entry("b", b'0', "someone", "", b""),
        tar_entry("c", b'0', "", "somegroup", b""),
    ]);
    let problems = contents::tar_owner_problems(&tar, "");
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].starts_with("b: owner name"));
    assert!(problems[1].starts_with("c: group name"));
}

#[test]
fn a_pax_header_naming_an_owner_or_holding_the_login_is_reported() {
    let named = tar_of(&[
        tar_entry("PaxHeader/a", b'x', "", "", &pax("uname", "someone")),
        tar_entry("a", b'0', "", "", b""),
    ]);
    let problems = contents::tar_owner_problems(&named, "");
    assert!(problems[0].contains("extended owner name"), "{problems:?}");
    let login = tar_of(&[
        tar_entry("PaxHeader/a", b'x', "", "", &pax("comment", "someone")),
        tar_entry("a", b'0', "", "", b""),
    ]);
    assert_eq!(contents::tar_owner_problems(&login, "").len(), 0);
    assert!(
        contents::tar_owner_problems(&login, "someone")[0].contains("equals the current login")
    );
}

#[test]
fn a_header_field_equal_to_the_login_is_reported_even_when_numeric() {
    let tar = tar_of(&[tar_entry("1234", b'0', "1234", "", b"")]);
    assert_eq!(contents::tar_owner_problems(&tar, "").len(), 0);
    let problems = contents::tar_owner_problems(&tar, "1234");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("equals the current login"));
}

#[test]
fn an_empty_archive_is_reported() {
    assert_eq!(
        contents::tar_owner_problems(&[0u8; 1024], ""),
        vec!["the archive holds no tar header".to_owned()]
    );
}

#[test]
fn owner_flags_follow_the_tar_flavour() {
    let bsd = contents::anonymous_owner_flags("bsdtar 3.5.3 - libarchive 3.7.4").unwrap();
    assert!(bsd.windows(2).any(|pair| pair == ["--uname", ""]));
    assert!(bsd.windows(2).any(|pair| pair == ["--uid", "0"]));
    let gnu = contents::anonymous_owner_flags("tar (GNU tar) 1.35\nCopyright").unwrap();
    assert!(gnu.contains(&"--numeric-owner") && gnu.contains(&"--owner=0"));
    assert!(contents::anonymous_owner_flags("busybox tar").is_err());
}

#[test]
fn an_npm_tarball_holding_exactly_its_allowlist_has_nothing_unexpected() {
    assert!(contents::unexpected(&listing(NPM_REQUIRED), "", NPM_REQUIRED).is_empty());
}

#[test]
fn each_file_outside_the_npm_allowlist_is_named() {
    let mut names = NPM_REQUIRED.to_vec();
    names.extend(["package/install.js.map", "package/src/index.ts", "stray"]);
    assert_eq!(
        contents::unexpected(&listing(&names), "", NPM_REQUIRED),
        ["package/install.js.map", "package/src/index.ts", "stray"]
    );
}

#[test]
fn a_release_archive_outside_its_folder_or_allowlist_is_named_and_folders_are_not() {
    let stem = contents::archive_stem("1.2.3", "x86_64-unknown-linux-gnu");
    let mut names: Vec<String> = vec![format!("{stem}/"), format!("./{stem}/")];
    names.extend(
        ARCHIVE_REQUIRED
            .iter()
            .map(|name| format!("./{stem}/{name}")),
    );
    names.push(format!("{stem}/langspan.d"));
    names.push("elsewhere/LICENSE".to_owned());
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(
        contents::unexpected(&listing(&all), &format!("{stem}/"), ARCHIVE_REQUIRED),
        [format!("{stem}/langspan.d"), "elsewhere/LICENSE".to_owned()]
    );
}
