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

pub fn anonymous_owner_flags(tar_version: &str) -> Result<&'static [&'static str], String> {
    if tar_version.contains("bsdtar") {
        Ok(&[
            "--uid",
            "0",
            "--gid",
            "0",
            "--uname",
            "",
            "--gname",
            "",
            "--no-xattrs",
            "--no-mac-metadata",
        ])
    } else if tar_version.contains("GNU tar") {
        Ok(&["--owner=0", "--group=0", "--numeric-owner", "--no-xattrs"])
    } else {
        Err(format!(
            "tar is neither bsdtar nor GNU tar, so its archive could carry this machine's user and group names: {}",
            tar_version.lines().next().unwrap_or("")
        ))
    }
}

fn field(block: &[u8], from: usize, to: usize) -> String {
    let bytes = &block[from..to];
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

fn numeric_or_empty(value: &str) -> bool {
    value.chars().all(|c| c.is_ascii_digit())
}

fn pax_records(data: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(data);
    let mut records = Vec::new();
    let mut rest: &str = &text;
    while let Some((length, after)) = rest.split_once(' ') {
        let Ok(length) = length.parse::<usize>() else {
            break;
        };
        let record_len = length.saturating_sub(length.to_string().len() + 1);
        if record_len == 0 || record_len > after.len() {
            break;
        }
        let record = after[..record_len].trim_end_matches('\n');
        if let Some((key, value)) = record.split_once('=') {
            records.push((key.to_owned(), value.to_owned()));
        }
        rest = &after[record_len..];
    }
    records
}

pub fn tar_owner_problems(tar: &[u8], login: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut offset = 0;
    let mut headers = 0;
    while offset + 512 <= tar.len() {
        let block = &tar[offset..offset + 512];
        if block.iter().all(|&b| b == 0) {
            break;
        }
        headers += 1;
        let name = field(block, 0, 100);
        let size_text = field(block, 124, 136);
        let Ok(size) = usize::from_str_radix(&size_text, 8) else {
            problems.push(format!("{name}: unreadable size field {size_text:?}"));
            break;
        };
        let mut owner = vec![
            ("owner name", field(block, 265, 297)),
            ("group name", field(block, 297, 329)),
        ];
        let data_start = offset + 512;
        let data_end = (data_start + size).min(tar.len());
        if matches!(block[156], b'x' | b'g') {
            for (key, value) in pax_records(&tar[data_start..data_end]) {
                match key.as_str() {
                    "uname" => owner.push(("extended owner name", value)),
                    "gname" => owner.push(("extended group name", value)),
                    _ if !login.is_empty() && value == login => {
                        problems.push(format!(
                            "{name}: extended field {key} equals the current login"
                        ));
                    }
                    _ => {}
                }
            }
        }
        for (label, value) in owner {
            if !numeric_or_empty(&value) {
                problems.push(format!("{name}: {label} is a name, not a number"));
            }
        }
        let plain = [
            name.clone(),
            field(block, 108, 116),
            field(block, 116, 124),
            field(block, 265, 297),
            field(block, 297, 329),
        ];
        if !login.is_empty() && plain.iter().any(|value| value == login) {
            problems.push(format!("{name}: a header field equals the current login"));
        }
        offset = data_start + size.div_ceil(512) * 512;
    }
    if headers == 0 {
        problems.push("the archive holds no tar header".to_owned());
    }
    problems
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
