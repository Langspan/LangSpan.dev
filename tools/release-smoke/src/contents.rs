pub const NPM_REQUIRED: &[&str] = &[
    "package/package.json",
    "package/bin/langspan.js",
    "package/install.js",
    "package/SHA256SUMS",
    "package/LICENSE",
    "package/NOTICE",
    "package/README.md",
];

pub const ARCHIVE_REQUIRED: &[&str] = &[
    "langspan",
    "LICENSE",
    "NOTICE",
    "README.md",
    "CHANGELOG.md",
    "THIRD-PARTY-LICENSES.html",
];

pub const TARGETS: &[(&str, &str, &str)] = &[
    ("macos", "aarch64", "aarch64-apple-darwin"),
    ("macos", "x86_64", "x86_64-apple-darwin"),
    ("linux", "aarch64", "aarch64-unknown-linux-gnu"),
    ("linux", "x86_64", "x86_64-unknown-linux-gnu"),
];

pub fn host_target() -> Option<&'static str> {
    TARGETS
        .iter()
        .find(|(os, arch, _)| *os == std::env::consts::OS && *arch == std::env::consts::ARCH)
        .map(|(_, _, target)| *target)
}

pub fn archive_stem(version: &str, target: &str) -> String {
    format!("langspan-v{version}-{target}")
}

pub fn missing(listing: &str, prefix: &str, required: &[&str]) -> Vec<String> {
    let present: Vec<&str> = listing
        .lines()
        .map(|line| line.trim().trim_start_matches("./"))
        .collect();
    required
        .iter()
        .map(|name| format!("{prefix}{name}"))
        .filter(|wanted| !present.contains(&wanted.as_str()))
        .collect()
}

pub fn unexpected(listing: &str, prefix: &str, allowed: &[&str]) -> Vec<String> {
    listing
        .lines()
        .map(|line| line.trim().trim_start_matches("./"))
        .filter(|name| !name.is_empty() && !name.ends_with('/'))
        .filter(|name| {
            name.strip_prefix(prefix)
                .is_none_or(|rest| !allowed.contains(&rest))
        })
        .map(str::to_owned)
        .collect()
}

pub fn sums_line<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (digest, rest) = line.split_once(' ')?;
        let file = rest.trim_start_matches([' ', '*']);
        (file == name).then_some(digest)
    })
}

pub fn version_of(sums: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let file = line.split_once(' ')?.1.trim_start_matches([' ', '*']);
        let rest = file.strip_prefix("langspan-v")?.strip_suffix(".tar.gz")?;
        TARGETS.iter().find_map(|(_, _, target)| {
            rest.strip_suffix(target)?
                .strip_suffix('-')
                .map(str::to_owned)
        })
    })
}

pub fn verbose_entries(verbose: &str) -> Vec<(String, String)> {
    verbose
        .lines()
        .filter_map(|line| {
            let mode = line.split_whitespace().next()?;
            let name = line.split_whitespace().last()?;
            Some((mode.to_owned(), name.trim_start_matches("./").to_owned()))
        })
        .collect()
}

pub fn names(entries: &[(String, String)]) -> String {
    entries
        .iter()
        .map(|(_, name)| format!("{name}\n"))
        .collect()
}

pub fn not_executable_by_all(entries: &[(String, String)], name: &str) -> Option<String> {
    let (mode, _) = entries.iter().find(|(_, entry)| entry == name)?;
    let bits: Vec<char> = mode.chars().collect();
    let executable = bits.len() == 10
        && bits[0] == '-'
        && [3, 6, 9]
            .iter()
            .all(|&i| matches!(bits[i], 'x' | 's' | 't'));
    (!executable).then(|| mode.clone())
}
