use std::io::{Read, Write};
use std::path::Path;

pub const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;
const TITLE: &str = "### Tests that passed only on retry\n\n";

pub struct Case {
    pub time: Option<String>,
    pub classname: String,
    pub name: String,
    pub flaky: bool,
}

fn attribute(node: roxmltree::Node, name: &str) -> String {
    node.attribute(name).unwrap_or("None").to_string()
}

fn is_tag(node: &roxmltree::Node, tag: &str) -> bool {
    node.is_element() && node.tag_name().namespace().is_none() && node.tag_name().name() == tag
}

pub fn read_report(path: &str, size: u64) -> Result<Vec<Case>, String> {
    if size > MAX_REPORT_BYTES {
        return Err(format!(
            "{path} is {size} bytes, over the {MAX_REPORT_BYTES}-byte bound; check what wrote it"
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| crate::py::os_error(&e, Path::new(path)))?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{path}: {e}"))?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(&text, options)
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(doc
        .descendants()
        .filter(|node| is_tag(node, "testcase"))
        .map(|case| {
            let child = |tag: &str| case.children().any(|c| is_tag(&c, tag));
            Case {
                time: case.attribute("time").map(str::to_string),
                classname: attribute(case, "classname"),
                name: attribute(case, "name"),
                flaky: child("flakyFailure") && !child("failure"),
            }
        })
        .collect())
}

fn flaky_tests(path: &str) -> Result<Option<Vec<String>>, String> {
    let size = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(crate::py::os_error(&e, Path::new(path))),
    };
    Ok(Some(
        read_report(path, size)?
            .into_iter()
            .filter(|case| case.flaky)
            .map(|case| format!("{} {}", case.classname, case.name))
            .collect(),
    ))
}

pub fn append(variable: &str, text: &str) -> Result<(), String> {
    let Some(path) = std::env::var_os(variable).filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .and_then(|mut out| out.write_all(text.as_bytes()))
        .map_err(|e| crate::py::os_error(&e, Path::new(&path)))
}

pub fn token_hex() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn run(path: &str) -> Result<(), String> {
    let found = flaky_tests(path)?;
    let (names, summary) = match found {
        None => (
            Vec::new(),
            format!(
                "{TITLE}No JUnit report at `{path}`: the tests did not run, so this run names no flaky test.\n"
            ),
        ),
        Some(names) if !names.is_empty() => {
            let lines: String = names.iter().map(|n| format!("- `{n}`\n")).collect();
            let summary = format!(
                "{TITLE}{} test(s) failed a try and then passed, so the run passed. Each needs a deterministic fix the same day (docs/development-process.md).\n\n{lines}",
                names.len()
            );
            (names, summary)
        }
        Some(names) => (names, format!("{TITLE}No test passed only on retry.\n")),
    };
    let listed: String = names.iter().map(|n| format!("{n}\n")).collect();
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(listed.as_bytes());
    let _ = stdout.flush();
    append("GITHUB_STEP_SUMMARY", &summary)?;
    let delimiter = format!("FLAKY_{}", token_hex()?);
    append(
        "GITHUB_OUTPUT",
        &format!("flaky<<{delimiter}\n{listed}{delimiter}\n"),
    )
}

pub fn main(args: &[String]) -> i32 {
    let [path] = args else {
        eprintln!("usage: gate-checks flaky-tests JUNIT");
        return 1;
    };
    match run(path) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
