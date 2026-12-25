//! Stand-ins that macOS need not check at their first run, which takes from
//! 0.2 s to over 20 s: each is a symlink to one launcher, already checked,
//! which sources the text beside it in the same process. No hard link: macOS
//! checks a file with two names again whenever it dropped it from memory.

use std::{
    fs,
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Read-only, so that writing over a shared file fails.
const SHARED_MODE: u32 = 0o555;

const LAUNCH: &str = r#"case $0 in */*) ;; *) set -- "./$0" "$@"; exec "$@" ;; esac
. "${0%/*}/.${0##*/}.text"
"#;

pub(crate) fn text_of(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap().to_str().unwrap();
    path.with_file_name(format!(".{name}.text"))
}

/// False, leaving nothing at `path`, when no link can be made there.
#[track_caller]
pub(crate) fn link_script(path: &Path, body: &str) -> bool {
    let shebang = match body.lines().next() {
        Some(line) if line.starts_with("#!") => line,
        _ => "#!/bin/sh",
    };
    assert!(
        ["#!/bin/sh", "#!/bin/bash", "#!/usr/bin/env bash"].contains(&shebang),
        "{}: a stand-in is a shell script with no interpreter options, so that it can run without a new executable file",
        path.display()
    );
    let launcher = launcher(shebang);
    let text = text_of(path);
    let part = text.with_extension("part");
    fs::write(&part, body).unwrap();
    fs::rename(&part, &text).unwrap();
    clear(path);
    if std::os::unix::fs::symlink(&launcher, path).is_err() {
        fs::remove_file(&text).unwrap();
        return false;
    }
    let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode,
        SHARED_MODE,
        "a test changed the mode of the shared launcher {}",
        launcher.display()
    );
    true
}

#[track_caller]
pub(crate) fn write_script(path: &Path, body: &str) {
    if !link_script(path, body) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[track_caller]
pub(crate) fn clear(path: &Path) {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("replace {}: {error}", path.display())
        }
        _ => {}
    }
}

fn launcher(shebang: &str) -> PathBuf {
    let text = format!("{shebang}\n{LAUNCH}");
    let name = shebang.rsplit(['/', ' ']).next().unwrap();
    let version = BuildHasherDefault::<DefaultHasher>::default().hash_one(&text);
    prepared(&format!("one-name-{name}-{version:x}"), |fresh| {
        fs::write(fresh, &text).unwrap();
        fs::set_permissions(fresh, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(text_of(fresh), "exit 0\n").unwrap();
        let ran = std::process::Command::new(fresh).status().unwrap();
        assert!(ran.success(), "{}: {ran}", fresh.display());
    })
}

pub(crate) fn shared_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .find(|dir| dir.join("CACHEDIR.TAG").exists())
        .unwrap_or_else(|| exe.parent().unwrap())
        .join("tmp/stand-in")
}

pub(crate) fn prepared(name: &str, make: impl FnOnce(&Path)) -> PathBuf {
    made_once(name, |fresh| {
        make(fresh);
        fs::set_permissions(fresh, fs::Permissions::from_mode(SHARED_MODE)).unwrap();
    })
}

pub(crate) fn made_once(name: &str, make: impl FnOnce(&Path)) -> PathBuf {
    let dir = shared_dir();
    let shared = dir.join(name);
    if shared.exists() {
        return shared;
    }
    fs::create_dir_all(&dir).unwrap();
    let lock = fs::File::create(dir.join("lock")).unwrap();
    lock.lock().unwrap();
    if !shared.exists() {
        let fresh = dir.join("fresh");
        let _ = fs::remove_file(&fresh).or_else(|_| fs::remove_dir_all(&fresh));
        make(&fresh);
        fs::rename(&fresh, &shared).unwrap();
    }
    shared
}
