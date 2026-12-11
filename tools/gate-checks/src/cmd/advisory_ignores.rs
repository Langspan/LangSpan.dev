use crate::{py, re};
use std::path::Path;

fn ignores(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut section: Option<&str> = None;
    let mut inside = false;
    for (index, line) in py::splitlines(text).into_iter().enumerate() {
        let stripped = py::strip(line);
        if inside {
            if stripped.starts_with(']') {
                return found;
            }
            if !stripped.is_empty() && !stripped.starts_with('#') {
                found.push((index + 1, stripped));
            }
        } else if stripped.starts_with('[') {
            section = Some(stripped);
        } else if section == Some("[advisories]") && re!(r"^ignore\s*=\s*\[").is_match(stripped) {
            if stripped.ends_with(']') {
                if stripped.replace(' ', "") != "ignore=[]" {
                    found.push((index + 1, stripped));
                }
                return found;
            }
            inside = true;
        }
    }
    found
}

pub fn check(root: &str, today: &str) -> (Vec<String>, Vec<String>) {
    let path = Path::new(root).join("deny.toml");
    let text = match py::read_text(&path) {
        Ok(text) => text,
        Err(e) => {
            return (
                Vec::new(),
                vec![format!("can't read {}: {e}", path.display())],
            );
        }
    };
    let (mut ids, mut errors): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (number, line) in ignores(&text) {
        let entry = re!(r#"^\{\s*id\s*=\s*"(RUSTSEC-\d{4}-\d{4})"\s*,\s*reason\s*=\s*"((?:[^"\\]|\\.)*)"\s*\},?\z"#)
            .captures(line);
        let Some(entry) = entry else {
            errors.push(format!(
                "deny.toml:{number}: can't read this ignore; write it as {{ id = \"RUSTSEC-...\", reason = \"Why. Review by YYYY-MM-DD.\" }}"
            ));
            continue;
        };
        let id = entry.get(1).map_or("", |m| m.as_str()).to_string();
        let reason = entry.get(2).map_or("", |m| m.as_str());
        let review = re!(r"Review by (\d{4}-\d{2}-\d{2})")
            .captures(reason)
            .and_then(|c| c.get(1).map(|m| m.as_str().to_string()));
        if ids.contains(&id) {
            errors.push(format!(
                "deny.toml:{number}: {id} is listed twice; keep one entry"
            ));
        } else if py::strip(reason).is_empty() {
            errors.push(format!(
                "deny.toml:{number}: {id} has no reason; say why it is ignored"
            ));
        } else if let Some(date) = &review {
            if date.as_str() < today {
                errors.push(format!(
                    "deny.toml:{number}: {id} was due for review on {date}; check for a fix, then upgrade and drop the ignore, or set a new date with the reason it still stands"
                ));
            }
        } else {
            errors.push(format!(
                "deny.toml:{number}: {id} has no review date; end its reason with \"Review by YYYY-MM-DD.\""
            ));
        }
        ids.push(id);
    }
    let audit = Path::new(root).join(".cargo/audit.toml");
    if audit.exists() {
        match py::read_text(&audit) {
            Ok(text) if re!(r"(?m)^\s*ignore\s*=").is_match(&text) => errors.push(
                ".cargo/audit.toml lists advisories to ignore; remove that list and add each ignore to deny.toml, which cargo-audit reads through scripts/check.sh".to_string(),
            ),
            Ok(_) => {}
            Err(e) => errors.push(e),
        }
    }
    (ids, errors)
}

fn today() -> Result<String, String> {
    let output = std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .map_err(|e| format!("date: {e}"))?;
    let date = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || date.len() != 10 {
        return Err(format!("date printed {date:?}"));
    }
    Ok(date)
}

pub fn main(args: &[String]) -> i32 {
    let flags = args.iter().any(|a| a == "--audit-flags");
    let rest: Vec<&String> = args.iter().filter(|a| *a != "--audit-flags").collect();
    if rest.len() > 1 || rest.iter().any(|a| a.starts_with('-')) {
        eprintln!("usage: gate-checks advisory-ignores [--audit-flags] [ROOT]");
        return 2;
    }
    let root = rest.first().map_or(".", |r| r.as_str());
    let today = match today() {
        Ok(today) => today,
        Err(e) => {
            eprintln!("advisory-ignores: {e}");
            return 1;
        }
    };
    let (ids, errors) = check(root, &today);
    for error in &errors {
        eprintln!("advisory-ignores: {error}");
    }
    if !errors.is_empty() {
        return 1;
    }
    if flags {
        for id in &ids {
            println!("--ignore {id}");
        }
    } else {
        println!(
            "{} advisory ignores in deny.toml, each with a reason and a review date still ahead; cargo-audit gets the same list",
            ids.len()
        );
    }
    0
}
