use super::{clone::fed, line::run};
use crate::Error;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, Metadata},
    io,
    os::unix::fs::MetadataExt,
    path::Path,
};

const COPIERS: usize = 4;
const PLAIN_INDEX: [&str; 6] = [
    "-c",
    "index.version=2",
    "-c",
    "core.splitIndex=false",
    "-c",
    "index.sparse=false",
];

fn stamp(file: &Metadata) -> [i64; 6] {
    let inode = file.ino().cast_signed();
    let size = file.size().cast_signed();
    let (modified, changed) = (file.mtime(), file.ctime());
    [
        inode,
        size,
        modified,
        file.mtime_nsec(),
        changed,
        file.ctime_nsec(),
    ]
}

fn by_some<T: Sync, R: Send>(all: &[T], each: impl Fn(&T) -> R + Sync) -> Result<Vec<R>, Error> {
    let part = all.len().div_ceil(COPIERS).max(1);
    let each = &each;
    let done = std::thread::scope(|scope| {
        let work = |part: &'_ [T]| part.iter().map(each).collect::<Vec<_>>();
        let parts: Vec<_> = all
            .chunks(part)
            .map(|part| scope.spawn(move || work(part)))
            .collect();
        parts
            .into_iter()
            .map(|one| one.join())
            .collect::<Result<Vec<_>, _>>()
    });
    let done = done.map_err(|_| "a copy was cut off")?;
    Ok(done.into_iter().flatten().collect())
}

pub(super) fn above(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').filter_map(|(at, _)| path.get(..at))
}

#[cfg(target_vendor = "apple")]
fn share_directory(from: &Path, to: &Path) -> io::Result<()> {
    let (from, above) = (fs::File::open(from)?, to.parent().unwrap_or(to));
    let name = to.file_name().unwrap_or_default();
    let none = rustix::fs::CloneFlags::empty();
    Ok(rustix::fs::fclonefileat(
        from,
        fs::File::open(above)?,
        name,
        none,
    )?)
}

#[cfg(not(target_vendor = "apple"))]
fn share_directory(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) fn share_unchanged_files(person: &Path, at: &Path, tip: &str) -> Result<(), Error> {
    run(at, &[PLAIN_INDEX.as_slice(), &["read-tree", tip]].concat())?;
    let known = run(person, &["ls-files", "-v", "-z", "--full-name", ":/"])?;
    let known: Vec<_> = known
        .split_terminator('\0')
        .filter_map(|one| one.split_at_checked(2))
        .collect();
    let before = by_some(&known, |(_, name)| {
        person.join(name).symlink_metadata().ok()
    })?;
    let others = run(person, &["ls-files", "--others", "--directory", "-z"])?;
    let changed = run(person, &["diff-index", "--name-only", "-z", tip])?;
    let changed: BTreeSet<_> = changed.split_terminator('\0').collect();
    let is_same = |((flag, name), file): &(&(&str, &str), Option<Metadata>)| {
        let is_file = file.as_ref().is_some_and(|file| !file.is_dir());
        *flag == "H " && is_file && !changed.contains(name)
    };
    let (same, rest): (Vec<_>, Vec<_>) = known.iter().zip(before).partition(is_same);
    let below: BTreeSet<_> = same.iter().flat_map(|((_, name), _)| above(name)).collect();
    let is_repository = |above: &&str| person.join(above).join(".git").symlink_metadata().is_ok();
    let repositories = below.into_iter().filter(is_repository);
    let repositories: Vec<_> = repositories.map(|above| format!("{above}/.git")).collect();
    let rest = rest.iter().map(|((_, name), _)| *name);
    let rest = rest
        .chain(changed.iter().copied())
        .chain(repositories.iter().map(String::as_str))
        .chain(others.split_terminator('\0'));
    let mixed: BTreeSet<_> = rest.flat_map(above).collect();
    let whole = |name| above(name).find(|above| !mixed.contains(above));
    let whole: BTreeSet<_> = same
        .iter()
        .filter_map(|((_, name), _)| whole(name))
        .collect();
    let whole: Vec<_> = whole.into_iter().collect();
    for name in &whole {
        fs::create_dir_all(at.join(name).parent().unwrap_or(at))?;
    }
    by_some(&whole, |name| {
        share_directory(&person.join(name), &at.join(name))
    })?;
    let copied = by_some(&same, |((_, name), before)| {
        let (from, to) = (person.join(name), at.join(name));
        if to.symlink_metadata().is_err() && !before.as_ref()?.is_symlink() {
            fs::create_dir_all(to.parent()?).ok()?;
            fs::copy(&from, &to).ok()?;
        }
        let is_still = stamp(before.as_ref()?) == stamp(&from.symlink_metadata().ok()?);
        Some((*name, to.symlink_metadata().ok().filter(|_| is_still)?))
    })?;
    run(at, &["clean", "-ffdxq"])?;
    let others_differ = others.contains(".gitattributes\0");
    if !others_differ && !changed.iter().any(|name| name.ends_with(".gitattributes")) {
        let mut copied: BTreeMap<_, _> = copied.into_iter().flatten().collect();
        for name in rewritten(at, copied.keys())? {
            copied.remove(&*name);
        }
        let index = at.join(".git/index");
        if let Some(settled) = settled(fs::read(&index)?, tip.len() / 2, &copied) {
            fs::write(index, settled)?;
        }
    }
    let _ = run(at, &["update-index", "--refresh", "-q"]);
    Ok(())
}

fn rewritten<'a>(
    at: &Path,
    names: impl Iterator<Item = &'a &'a str>,
) -> Result<Vec<String>, Error> {
    let ask = [
        "check-attr",
        "--cached",
        "-z",
        "--stdin",
        "filter",
        "working-tree-encoding",
    ];
    let told = fed(at, &ask, names.flat_map(|name| [name, "\0"]).collect())?;
    let told: Vec<_> = told.split('\0').collect();
    let of = told.as_chunks::<3>().0.iter().filter_map(|one| match one {
        [_, _, "unspecified" | "unset"] => None,
        [name, ..] => Some((*name).to_owned()),
    });
    Ok(of.collect())
}

fn settled(mut index: Vec<u8>, id: usize, copied: &BTreeMap<&str, Metadata>) -> Option<Vec<u8>> {
    const TIMES_TO_SIZE: usize = 40;
    let number = |at: &[u8]| Some(u32::from_be_bytes(at.try_into().ok()?));
    if index.get(..4)? != b"DIRC" || number(index.get(4..8)?)? != 2 {
        return None;
    }
    let count = number(index.get(8..12)?)?;
    let mut at = 12;
    for _ in 0..count {
        let entry = index.get_mut(at..)?;
        let (stats, rest) = entry.split_at_mut_checked(TIMES_TO_SIZE)?;
        let name = rest.get(id + 2..)?.split(|byte| *byte == 0).next()?;
        if let Some(file) = std::str::from_utf8(name)
            .ok()
            .and_then(|name| copied.get(name))
        {
            let mode = number(stats.get(24..28)?)?;
            let low = |[.., a, b, c, d]: [u8; 8]| [a, b, c, d];
            let values = [
                low(file.ctime().to_be_bytes()),
                low(file.ctime_nsec().to_be_bytes()),
                low(file.mtime().to_be_bytes()),
                low(file.mtime_nsec().to_be_bytes()),
                low(file.dev().to_be_bytes()),
                low(file.ino().to_be_bytes()),
                mode.to_be_bytes(),
                file.uid().to_be_bytes(),
                file.gid().to_be_bytes(),
                low(file.size().to_be_bytes()),
            ];
            stats.copy_from_slice(values.as_flattened());
        }
        at += ((TIMES_TO_SIZE + id + 2 + name.len()) / 8 + 1) * 8;
    }
    Some(index)
}
