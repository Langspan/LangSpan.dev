//! Stand-in programs that are not new executables. macOS checks an
//! executable file at its first run, one at a time for the whole machine:
//! 200 ms on a quiet Mac and over 12 s behind a queue, against 4 ms for one
//! it has already run. A hard link or symlink shares the checked file; a
//! copy or an APFS clone is checked again. So every stand-in is a hard link
//! to one launcher per target directory, which sources the stand-in's text
//! from a data file beside it, in the same process: `$0`, `$$`, arguments,
//! environment, stdin, signals and exit codes are the stand-in's own.

use std::{
    fs,
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Read-only, so a test that writes over a stand-in instead of replacing it
/// fails rather than changing every other test's.
const SHARED_MODE: u32 = 0o555;

const LAUNCH: &str = r#"case $0 in */*) ;; *) set -- "./$0" "$@"; exec "$@" ;; esac
if [ -L "$0" ] && [ ! -e "${0%/*}/.${0##*/}.text" ]; then
  LANGSPAN_STAND_IN_AT=$(/usr/bin/readlink "$0")
  . "${LANGSPAN_STAND_IN_AT%/*}/.${LANGSPAN_STAND_IN_AT##*/}.text"
else
  . "${0%/*}/.${0##*/}.text"
fi
"#;

/// Where the text of the stand-in at `path` is.
pub(crate) fn text_of(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap().to_str().unwrap();
    path.with_file_name(format!(".{name}.text"))
}

/// Puts a stand-in running the shell script `body` at `path`, replacing any
/// file there. Returns false, having done nothing, when the launcher can't
/// be linked there because it is on another volume.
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
    if !link(&launcher, path) {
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

/// As [`link_script`], writing a new executable file across volumes.
#[track_caller]
pub(crate) fn write_script(path: &Path, body: &str) {
    if !link_script(path, body) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[track_caller]
pub(crate) fn link(from: &Path, to: &Path) -> bool {
    match fs::remove_file(to) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("replace {}: {error}", to.display())
        }
        _ => {}
    }
    match fs::hard_link(from, to) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => false,
        Err(error) => panic!("link {}: {error}", to.display()),
    }
}

/// The launcher for `shebang`, run once so that macOS has checked it before
/// a test with a time limit uses it.
fn launcher(shebang: &str) -> PathBuf {
    let text = format!("{shebang}\n{LAUNCH}");
    let name = shebang.rsplit(['/', ' ']).next().unwrap();
    let version = BuildHasherDefault::<DefaultHasher>::default().hash_one(&text);
    prepared(&format!("{name}-{version:x}"), |fresh| {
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

/// The shared file `name`, made by the first test to need it, under a lock
/// so that later ones wait for a finished file.
pub(crate) fn prepared(name: &str, make: impl FnOnce(&Path)) -> PathBuf {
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
        let _ = fs::remove_file(&fresh);
        make(&fresh);
        fs::set_permissions(&fresh, fs::Permissions::from_mode(SHARED_MODE)).unwrap();
        fs::rename(&fresh, &shared).unwrap();
    }
    shared
}
