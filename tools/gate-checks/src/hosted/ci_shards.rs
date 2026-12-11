mod args;
mod select;
mod shards;

use std::io::Read;
use std::path::Path;

pub const PLATFORMS: [&str; 2] = ["linux", "macos"];
pub const MAX_LIST_BYTES: u64 = 64 << 20;

pub struct Refused(pub String);

pub enum Failure {
    Refused(String),
    Crashed(String),
}

impl From<Refused> for Failure {
    fn from(refused: Refused) -> Self {
        Failure::Refused(refused.0)
    }
}

pub fn read_bounded(path: &str, limit: u64) -> Result<Vec<u8>, Refused> {
    let size = std::fs::metadata(path)
        .map_err(|e| Refused(format!("can't read {path}: {}", strerror(&e))))?
        .len();
    if size > limit {
        return Err(Refused(format!(
            "{path} is {size} bytes, over the {limit}-byte bound"
        )));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| Refused(format!("can't read {path}: {}", strerror(&e))))?;
    Ok(bytes)
}

fn strerror(e: &std::io::Error) -> String {
    let text = e.to_string();
    text.rsplit_once(" (os error")
        .map_or(text.as_str(), |p| p.0)
        .to_string()
}

pub fn name_ok(name: &str) -> bool {
    let body = name.strip_suffix('\n').unwrap_or(name);
    !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
}

pub fn checked<'a>(name: &'a str, what: &str) -> Result<&'a str, Refused> {
    if name_ok(name) {
        Ok(name)
    } else {
        Err(Refused(format!(
            "the {what} {} has a character a nextest filterset can't hold unquoted",
            crate::py::repr(name)
        )))
    }
}

pub fn fsum(values: impl IntoIterator<Item = f64>) -> f64 {
    let (mut total, mut carry) = (0.0f64, 0.0f64);
    for x in values {
        let t = total + x;
        if total.abs() >= x.abs() {
            carry += (total - t) + x;
        } else {
            carry += (x - t) + total;
        }
        total = t;
    }
    if carry != 0.0 && carry.is_finite() {
        total += carry;
    }
    total
}

pub fn fixed1(x: f64) -> String {
    if x.is_nan() {
        "nan".into()
    } else {
        format!("{x:.1}")
    }
}

pub fn default_times() -> String {
    match std::env::var("LANGSPAN_GATE_CHECKS_POLICY") {
        Ok(root) if !root.is_empty() => Path::new(&root)
            .join("scripts/ci-test-times.tsv")
            .to_string_lossy()
            .into_owned(),
        _ => "scripts/ci-test-times.tsv".into(),
    }
}

pub fn here() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some("linux")
    } else if cfg!(target_os = "macos") {
        Some("macos")
    } else {
        None
    }
}

pub fn main(argv: &[String]) -> i32 {
    let parsed = match args::parse(argv) {
        Ok(parsed) => parsed,
        Err(args::Exit { code, text }) => {
            if code == 0 {
                print!("{text}");
            } else {
                eprint!("{text}");
            }
            return code;
        }
    };
    let result = match parsed.command.as_str() {
        "record" => shards::record(&parsed).map(|()| String::new()),
        "count" => shards::count(&parsed),
        "assign" => shards::assign_cmd(&parsed),
        "balance" => shards::balance_cmd(&parsed),
        _ => select::run(&parsed),
    };
    match result {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(Failure::Refused(message)) => {
            eprintln!("ci-shards: {message}");
            2
        }
        Err(Failure::Crashed(message)) => {
            eprintln!("ci-shards: {message}");
            1
        }
    }
}
