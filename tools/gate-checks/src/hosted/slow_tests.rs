use std::path::Path;

use super::flaky_tests::read_report;

const LIMIT_S: f64 = 10.0;
const SHOWN: usize = 10;

struct Found {
    seconds: f64,
    binary: String,
    name: String,
}

fn python_float(text: &str) -> Result<f64, String> {
    let trimmed = text.trim_matches(crate::py::is_space);
    let bytes = trimmed.as_bytes();
    let joined = bytes.iter().enumerate().all(|(i, &b)| {
        b != b'_'
            || (i > 0
                && bytes[i - 1].is_ascii_digit()
                && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
    });
    let digits = trimmed.replace('_', "");
    let lower = digits.to_ascii_lowercase();
    let word = lower.trim_start_matches(['+', '-']);
    let named = matches!(word, "inf" | "infinity" | "nan");
    let numeric = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'+' | b'-'));
    match digits.parse::<f64>() {
        Ok(value) if joined && (named || numeric) => Ok(value),
        _ => Err(format!(
            "could not convert string to float: {}",
            crate::py::repr(text)
        )),
    }
}

fn cases(path: &str) -> Result<Vec<Found>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| crate::py::os_error(&e, Path::new(path)))?
        .len();
    read_report(path, size)?
        .into_iter()
        .map(|case| {
            let seconds = match case.time.as_deref() {
                None | Some("") => 0.0,
                Some(text) => python_float(text)?,
            };
            Ok(Found {
                seconds,
                binary: case.classname,
                name: case.name,
            })
        })
        .collect()
}

fn tagged(name: &str) -> bool {
    name.rsplit("::")
        .next()
        .unwrap_or(name)
        .starts_with("slow_")
}

fn summed(values: impl Iterator<Item = f64>) -> f64 {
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

fn run(path: &str) -> Result<i32, String> {
    let mut found = cases(path)?;
    found.sort_by(|a, b| {
        b.seconds
            .partial_cmp(&a.seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.binary.cmp(&a.binary))
            .then_with(|| b.name.cmp(&a.name))
    });
    let total = summed(found.iter().map(|f| f.seconds));
    let mut out = format!(
        "slow-tests: {} tests, {total:.1} s summed; the slowest:\n",
        found.len()
    );
    for f in found.iter().take(SHOWN) {
        out.push_str(&format!("  {:6.1} s  {} {}\n", f.seconds, f.binary, f.name));
    }
    let mut err = String::new();
    let over: Vec<&Found> = found
        .iter()
        .filter(|f| f.seconds > LIMIT_S && !tagged(&f.name))
        .collect();
    for f in &over {
        err.push_str(&format!(
            "slow-tests: {} {} took {:.1} s, over {LIMIT_S:.0} s; wait on the condition (tests/support/waits.rs) or shorten the delay it tests, or name it slow_… with a comment saying why\n",
            f.binary, f.name, f.seconds
        ));
    }
    crate::py::emit(&out, &err);
    Ok(if over.is_empty() { 0 } else { 1 })
}

pub fn main(args: &[String]) -> i32 {
    let [path] = args else {
        eprintln!("usage: gate-checks slow-tests JUNIT");
        return 1;
    };
    run(path).unwrap_or_else(|e| {
        eprintln!("{e}");
        1
    })
}
