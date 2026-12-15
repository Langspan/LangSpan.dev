mod clear;
mod engine;
pub(crate) mod filters;
mod git;
mod json;
mod literals;
mod model;
mod reviewers;

use crate::py;
use engine::{Evaluation, Finding};
use json::J;
use std::path::Path;
use std::time::Instant;

const USAGE: &str = "Check that a green test result is real.

  gate-checks test-integrity counts FILE [--summaries N]
      Read the saved output of cargo nextest or cargo test. Green means a
      summary is present, at least one test ran, every test that ran passed
      (none failed or timed out), and no line reports an error such as a
      failed build. With --summaries N, the output must hold N summaries,
      one per shard or per test binary, so a missing shard is caught.
      Anything else is inconclusive or failed, never green.

  gate-checks test-integrity diff [--base REV] [--json PATH]
      List what the change from the merge base with REV (default
      origin/main) to the working tree does to the checks: removed test
      functions, removed assertions, new ignore markers, deleted or renamed
      test files, changed golden files, and changed CI workflows or test
      selection. With --json PATH, write the structured findings to PATH as
      JSON without changing stdout or exit codes. Exit 1 when any finding remains.

      A modified golden is cleared when its crate has an unchanged reader
      and all its readers and golden comparators are unchanged. Deleted tests
      and their assertions can be cleared when all their subjects were deleted.
      An assertion whose string literals alone changed under the same guards is
      cleared when the old text is absent from production, added production strings
      account for the new text, and the file kept its assertion count or gained assertions.
      The optional JSON key `cleared` lists each cleared item and its reason.

      Rust is read by the parse engine (tree-sitter, linked in), named on the
      last line of stdout. It compares functions by file, module and name, then
      by name across files; ignores strings, comments, nested functions, code
      after a statement that always leaves the block (return, panic!,
      todo!, unreachable!, unimplemented!, process::exit, panic_any,
      resume_unwind, or a block, `if true` or `let` holding one), `if false` and cfgs that cannot hold; and counts a
      file only when a crate root reaches it through `mod` declarations. At
      the merge base an undeclared cfg name may hold; in the working tree it
      does not. An assertion or helper call counts as kept only under no
      condition it lacked before: a new `if`, `else`, `match` arm, loop or
      right side of `&&`/`||`, a closure not known to run, or an earlier `if c { return; }` or
      `let ... else { return }` flags it. A test that stops calling a helper
      that asserts (in any file of its crate directory) flags, unless the
      helper's assertions moved into the test under the call's conditions;
      an assertion moved into a function the test calls, or edited, flags.
      Closures run only through standard invokers no function in the
      repository could stand in for; an assertion inside a macro other than
      the assert family and a few that evaluate their input (vec!, format!,
      println!, write!, matches!, dbg!, ...) that the repository does not
      define or import itself (nor the assert macros) is under that macro,
      as is one in a listed macro's argument that is not a whole listed
      macro call, or in an assertion's message.
      A cfg newly gating a test that does not always hold flags
      (`new_cfg_gate`). A test renamed with an unchanged body is listed as
      renamed, not as a finding, unless a `::`-suffix of its full nextest
      name matches a `test(...)` filter in .config/nextest.toml or an
      entry of the landing quarantine (its full name, in its binary), at
      the base or head, or either file cannot be read
      (`renamed_into_filter`, or `renamed_into_quarantine`). If a `git
      grep` lookup fails, what it was for is flagged and `engine_warning`
      says so.

      A parse engine that times out or fails leaves only the file-level
      findings, and stdout and --json `engine_warning` say so.
      --require-parse (or LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE=1) fails
      closed instead: a `parse_engine_incomplete` finding and exit 1.
      Tier 1 must never pass it. --json also holds `engine` (\"parse\"),
      `parse_verdict` (the parse engine's findings, null when it did not
      finish) and `renamed_tests`. --deadline SECONDS stops the parse
      engine in time to finish within SECONDS (default 60; Tier 1 passes
      3.0). --engine stays accepted for one release: auto, both and parse
      mean the parse engine; text, the retired engine, exits 2.

  gate-checks test-integrity sample OUT [--count N] [--rev REV] [--deadline SECONDS] [--labels FILE]
      Run the parse engine over the last N (default 50) first-parent
      commits of REV (default origin/main) that touch Rust, each with the
      gate's parse deadline (default 3.0 s), and write per-commit and total
      counts to OUT as JSON: parse_verdict and renamed_tests. Commits whose
      parse engine timed out or failed are counted in `parse_incomplete`,
      never as clean, and are left out of `denominator` and
      `parse_flag_rate`. FILE labels commits genuine, benign or noise (JSON
      {COMMIT: LABEL or {\"label\": LABEL}}, or TSV COMMIT, LABEL; a third
      column is ignored); stdout and OUT give the raw flag rate, the noise
      rate, the flagged commits still unlabelled and `criterion_4` (noise
      under 5% of the denominator and nothing unlabelled).

  gate-checks test-integrity fence FILE
      Print FILE wrapped in a Markdown text fence longer than any backtick
      run in FILE.

  gate-checks test-integrity approval --head-sha SHA --author LOGIN --reviews-json FILE
      [--findings-json FILE] [--policy-root DIR]
      Exit 0 when the reviews contain an active APPROVED review on SHA from a
      GitHub User other than LOGIN with OWNER, MEMBER or COLLABORATOR
      association. An allowlisted reviewer app other than LOGIN can also approve
      findings only for modified (not deleted) golden files. The findings head
      must be the approved head, its merge ref, or a one-parent commit whose
      parent is the findings base and whose tree is that head merged onto the
      base (a squash). The diff must leave hosted policy untouched.
      Findings default to $RUNNER_TEMP/test-integrity-findings.json and the
      policy root defaults to $LANGSPAN_GATE_CHECKS_POLICY. Exit 1 if uncleared.

  gate-checks test-integrity merge-group-pr REF [--base REV] [--head REV]
      Print the pull request number from a GitHub merge-queue head ref
      (gh-readonly-queue/<base>/pr-<N>-<sha>) and exit 0. With --base REV,
      also verify that REV..HEAD (or REV..--head) contains at least one
      first-parent commit; exit 1 otherwise. A batched merge group holds one
      first-parent commit per queued pull request, and the named pull request
      is the last. Test integrity scans the whole group from its base.
";

const DEFAULT_DEADLINE: f64 = 60.0;
const LABELS: [&str; 3] = ["genuine", "benign", "noise"];

#[derive(Default)]
struct Io {
    out: String,
    err: String,
}

impl Io {
    fn say(&mut self, line: &str) {
        self.out.push_str(line);
        self.out.push('\n');
    }

    fn warn(&mut self, line: &str) {
        self.err.push_str(line);
        self.err.push('\n');
    }

    fn usage(&mut self) -> i32 {
        self.err.push_str(USAGE);
        self.err.push('\n');
        2
    }

    fn crash(&mut self, error: &git::Fail) -> i32 {
        let message = match error {
            git::Fail::Timeout(m) | git::Fail::Failed(m) => m,
        };
        self.warn(&format!("test-integrity: error: {message}"));
        1
    }
}

fn universal(text: String) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    }
}

fn py_int(s: &str) -> Option<i64> {
    let t = py::strip(s);
    let digits = t.trim_start_matches(['+', '-']);
    if digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    t.replace('_', "").parse().ok()
}

fn counts(io: &mut Io, path: &str, summaries: Option<i64>) -> i32 {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            io.warn(&format!(
                "test-integrity: error: {}",
                py::os_error(&e, Path::new(path))
            ));
            return 1;
        }
    };
    let text = universal(String::from_utf8_lossy(&bytes).into_owned());
    let (mut run, mut passed, mut found) = (0u64, 0u64, 0i64);
    let mut invalid = false;
    let number = |s: &str| s.parse::<u64>().unwrap_or(0);
    for m in py::finds(
        crate::re!(r"Summary \[[^\]]*\]\s+(\d+) tests? run: (.*)"),
        &text,
        0,
    ) {
        found += 1;
        let n = number(&m[1]);
        invalid |= n == 0;
        run += n;
        match crate::re!(r"^(\d+) passed(?: \([^)]+\))?(?:,|$)").captures(&m[2]) {
            Some(t) => passed += number(&t[1]),
            None => invalid = true,
        }
    }
    for m in py::finds(
        crate::re!(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored"),
        &text,
        0,
    ) {
        found += 1;
        let observed = number(&m[2]) + number(&m[3]);
        invalid |= &m[1] != "ok" || observed == 0;
        run += observed;
        passed += number(&m[2]);
    }
    if found == 0 {
        io.say("test-integrity: inconclusive: no test summary in the output");
        return 1;
    }
    io.say(&format!(
        "test-integrity: {found} summaries, {run} run, {passed} passed, {} not passed",
        run as i64 - passed as i64
    ));
    if let Some(want) = summaries
        && found != want
    {
        io.say(&format!(
            "test-integrity: inconclusive: expected {want} summaries, found {found}"
        ));
        return 1;
    }
    if invalid {
        io.say("test-integrity: a summary failed or ran zero tests");
        return 1;
    }
    if crate::re!(r"(?m)^error(\[|:)").is_match(&text) {
        io.say("test-integrity: failed: the output reports an error");
        return 1;
    }
    i32::from(passed != run)
}

fn as_json(found: &[Finding]) -> J {
    J::List(
        found
            .iter()
            .map(|f| {
                J::Obj(vec![
                    ("kind".into(), J::str(&f.kind)),
                    ("path".into(), J::str(&f.path)),
                    ("detail".into(), J::str(&f.detail)),
                ])
            })
            .collect(),
    )
}

struct DiffArgs {
    base: String,
    json_path: Option<String>,
    engine: String,
    deadline: f64,
    require_parse: bool,
}

fn parse_diff_args(args: &[String]) -> Option<DiffArgs> {
    let mut parsed = DiffArgs {
        base: "origin/main".into(),
        json_path: None,
        engine: "auto".into(),
        deadline: DEFAULT_DEADLINE,
        require_parse: std::env::var("LANGSPAN_TEST_INTEGRITY_REQUIRE_PARSE").as_deref() == Ok("1"),
    };
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = args.get(index + 1);
        match (flag, value) {
            ("--base", Some(v)) => parsed.base.clone_from(v),
            ("--json", Some(v)) => parsed.json_path = Some(v.clone()),
            ("--engine", Some(v)) if ["auto", "parse", "both", "text"].contains(&v.as_str()) => {
                parsed.engine.clone_from(v);
            }
            ("--deadline", Some(v))
                if v.split_once('.').map_or(py::is_digits(v), |(a, b)| {
                    py::is_digits(a) && py::is_digits(b)
                }) =>
            {
                parsed.deadline = v.parse().ok()?;
            }
            ("--require-parse", _) => {
                parsed.require_parse = true;
                index += 1;
                continue;
            }
            _ => return None,
        }
        index += 2;
    }
    Some(parsed)
}

fn write_file(path: &str, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| py::os_error(&e, Path::new(path)))
}

fn diff(io: &mut Io, args: &DiffArgs) -> i32 {
    let start = Instant::now();
    let since = match git::git(&["merge-base", &args.base, "HEAD"]) {
        Ok(s) => py::strip(&s).to_string(),
        Err(e) => return io.crash(&e),
    };
    let head = match git::git(&["rev-parse", "HEAD"]) {
        Ok(s) => py::strip(&s).to_string(),
        Err(e) => return io.crash(&e),
    };
    let result =
        match engine::evaluate(&since, None, Some(args.deadline), args.require_parse, start) {
            Ok(r) => r,
            Err(e) => return io.crash(&e),
        };
    let Evaluation {
        findings,
        parse,
        warning,
        renamed,
    } = result;
    let report = clear::partition(&since, findings);
    let findings = report.kept;
    if let Some(json_path) = &args.json_path {
        let renamed_json: Vec<J> = renamed
            .iter()
            .map(|(path, from, to)| {
                J::Obj(vec![
                    ("path".into(), J::str(path)),
                    ("from".into(), J::str(from)),
                    ("to".into(), J::str(to)),
                ])
            })
            .collect();
        let mut payload = vec![
            ("base".into(), J::str(&since)),
            ("head".into(), J::str(&head)),
            ("findings".into(), as_json(&findings)),
            ("engine".into(), J::str("parse")),
            (
                "parse_verdict".into(),
                parse.as_deref().map_or(J::Null, as_json),
            ),
            ("renamed_tests".into(), J::List(renamed_json)),
        ];
        if !report.cleared.is_empty() {
            payload.push((
                "cleared".into(),
                J::List(report.cleared.iter().map(clear::Cleared::json).collect()),
            ));
        }
        if let Some(w) = warning.as_ref().filter(|w| !w.is_empty()) {
            payload.push(("engine_warning".into(), J::str(w)));
        }
        if let Err(e) = write_file(json_path, &(json::dumps(&J::Obj(payload)) + "\n")) {
            io.warn(&format!("test-integrity: error: {e}"));
            return 1;
        }
    }
    for f in &findings {
        io.say(&format!("test-integrity: {}", f.line));
    }
    for message in report.diagnostics {
        io.say(&message);
    }
    for item in report.cleared {
        io.say(&item.line());
    }
    if findings.is_empty() {
        io.say(&format!(
            "test-integrity: no test, assertion, golden file or test selection removed or weakened since {}",
            since.chars().take(10).collect::<String>()
        ));
    }
    for (path, from, to) in &renamed {
        io.say(&format!(
            "test-integrity: renamed test in {path}: {from} -> {to} (same body; not a finding)"
        ));
    }
    let suffix = warning
        .filter(|w| !w.is_empty())
        .map_or_else(String::new, |w| format!(" ({w})"));
    io.say(&format!("test-integrity: engine: parse{suffix}"));
    i32::from(!findings.is_empty())
}

enum LabelError {
    Bad(String),
    Crash(String),
}

fn load_labels(path: &str) -> Result<Vec<(String, String)>, LabelError> {
    let text = py::read_text(Path::new(path)).map_err(LabelError::Bad)?;
    let is_json = py::lstrip(&text).starts_with('{');
    let rows: Vec<Vec<J>> = if is_json {
        let data = json::loads(&text).map_err(LabelError::Bad)?;
        let J::Obj(items) = data else {
            return Err(LabelError::Crash("the labels are not a JSON object".into()));
        };
        items
            .into_iter()
            .map(|(k, v)| {
                let label = match &v {
                    J::Obj(_) => v.get("label").cloned().unwrap_or(J::Null),
                    _ => v.clone(),
                };
                vec![J::Str(k), label]
            })
            .collect()
    } else {
        py::splitlines(&text)
            .into_iter()
            .filter(|line| !py::strip(line).is_empty() && !line.starts_with('#'))
            .map(|line| line.split('\t').map(J::str).collect())
            .collect()
    };
    let mut labels: Vec<(String, String)> = Vec::new();
    for row in rows {
        let commit = row.first().cloned().unwrap_or(J::Null);
        let label = row.get(1).cloned().unwrap_or(J::Null);
        let label_ok = matches!(&label, J::Str(s) if LABELS.contains(&s.as_str()));
        if !commit.truthy() || !label_ok {
            let parts: Vec<String> = row.iter().map(json::repr).collect();
            let shown = if is_json {
                format!("({})", parts.join(", "))
            } else {
                format!("[{}]", parts.join(", "))
            };
            return Err(LabelError::Bad(format!(
                "{path}: {shown} needs a commit and a label in {}",
                LABELS.join(", ")
            )));
        }
        let (J::Str(commit), J::Str(label)) = (commit, label) else {
            return Err(LabelError::Crash("a label commit is not text".into()));
        };
        let key = py::strip(&commit).to_string();
        match labels.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = label,
            None => labels.push((key, label)),
        }
    }
    Ok(labels)
}

struct SampleArgs {
    out: String,
    count: i64,
    rev: String,
    deadline: f64,
    labels: Option<String>,
}

fn parse_sample_args(args: &[String]) -> Option<SampleArgs> {
    let first = args.first()?;
    if first.starts_with("--") {
        return None;
    }
    let mut parsed = SampleArgs {
        out: first.clone(),
        count: 50,
        rev: "origin/main".into(),
        deadline: 3.0,
        labels: None,
    };
    let mut index = 1;
    while index < args.len() {
        let value = args.get(index + 1)?;
        match args[index].as_str() {
            "--count" => parsed.count = py_int(value)?,
            "--rev" => parsed.rev.clone_from(value),
            "--deadline" => parsed.deadline = py::strip(value).parse().ok()?,
            "--labels" => parsed.labels = Some(value.clone()),
            _ => return None,
        }
        index += 2;
    }
    Some(parsed)
}

fn round4(x: f64) -> f64 {
    format!("{x:.4}").parse().unwrap_or(x)
}

fn py_opt_float(v: Option<f64>) -> String {
    v.map_or_else(|| "None".into(), json::float_repr)
}

struct Row {
    commit: String,
    subject: String,
    verdict: Option<usize>,
    renamed: usize,
    warning: Option<String>,
    label: Option<String>,
}

fn row_json(r: &Row) -> J {
    J::Obj(vec![
        ("commit".into(), J::str(&r.commit)),
        ("subject".into(), J::str(&r.subject)),
        ("parse_verdict".into(), r.verdict.map_or(J::Null, J::int)),
        ("renamed_tests".into(), J::int(r.renamed)),
        ("parse_incomplete".into(), J::Bool(r.verdict.is_none())),
        ("engine_warning".into(), J::opt_str(r.warning.as_deref())),
        ("label".into(), J::opt_str(r.label.as_deref())),
    ])
}

fn sample_rows(io: &mut Io, args: &SampleArgs, labels: &[(String, String)]) -> Option<Vec<Row>> {
    let count = args.count.to_string();
    let listing = match git::git(&[
        "log",
        "--first-parent",
        "--format=%H",
        "-n",
        &count,
        &args.rev,
        "--",
        "*.rs",
    ]) {
        Ok(s) => s,
        Err(e) => {
            io.crash(&e);
            return None;
        }
    };
    let mut rows: Vec<Row> = Vec::new();
    for commit in listing.split_whitespace() {
        let step = (|| {
            let parents = git::git(&["rev-list", "--parents", "-n", "1", commit])?;
            let parents: Vec<&str> = parents.split_whitespace().collect();
            if parents.len() < 2 {
                return Ok(None);
            }
            let result = engine::evaluate(
                parents[1],
                Some(commit),
                Some(args.deadline),
                false,
                Instant::now(),
            )?;
            let subject = git::git(&["log", "-1", "--format=%s", commit])?;
            Ok(Some(Row {
                commit: commit.to_string(),
                subject: py::strip(&subject).to_string(),
                verdict: result.parse.as_ref().map(Vec::len),
                renamed: result.renamed.len(),
                warning: result.warning,
                label: labels
                    .iter()
                    .find(|(k, _)| commit.starts_with(k.as_str()))
                    .map(|(_, v)| v.clone()),
            }))
        })();
        match step {
            Ok(Some(row)) => rows.push(row),
            Ok(None) => {}
            Err(e) => {
                io.crash(&e);
                return None;
            }
        }
    }
    Some(rows)
}

fn sample(io: &mut Io, args: &SampleArgs, labels: &[(String, String)]) -> i32 {
    let Some(rows) = sample_rows(io, args, labels) else {
        return 1;
    };
    let measured: Vec<&Row> = rows.iter().filter(|r| r.verdict.is_some()).collect();
    let flagged: Vec<&Row> = measured
        .iter()
        .copied()
        .filter(|r| r.verdict.unwrap_or(0) > 0)
        .collect();
    let rate = |n: usize| (!measured.is_empty()).then(|| round4(n as f64 / measured.len() as f64));
    let opt_float = |v: Option<f64>| v.map_or(J::Null, J::Float);
    let parse_rate = rate(flagged.len());
    let noise = flagged
        .iter()
        .filter(|r| r.label.as_deref() == Some("noise"))
        .count();
    let noise_rate = rate(noise);
    let unlabelled: Vec<&Row> = flagged
        .iter()
        .copied()
        .filter(|r| r.label.is_none())
        .collect();
    let incomplete = rows.len() - measured.len();
    let criterion = if noise_rate.unwrap_or(0.0) >= 0.05 || measured.is_empty() {
        "not met"
    } else if !unlabelled.is_empty() || incomplete > 0 {
        "undetermined"
    } else {
        "met"
    };
    let labelled = LABELS
        .iter()
        .map(|l| {
            let n = flagged
                .iter()
                .filter(|r| r.label.as_deref() == Some(*l))
                .count();
            ((*l).to_string(), J::int(n))
        })
        .collect();
    let unlabelled_json = unlabelled
        .iter()
        .map(|r| {
            J::Obj(vec![
                ("commit".into(), J::str(&r.commit)),
                ("subject".into(), J::str(&r.subject)),
            ])
        })
        .collect();
    let summary = J::Obj(vec![
        ("rev".into(), J::str(&args.rev)),
        ("commits".into(), J::int(rows.len())),
        ("deadline_seconds".into(), J::Float(args.deadline)),
        ("parse_incomplete".into(), J::int(incomplete)),
        ("denominator".into(), J::int(measured.len())),
        ("flagged".into(), J::int(flagged.len())),
        (
            "findings".into(),
            J::Obj(vec![
                (
                    "parse_verdict".into(),
                    J::int(measured.iter().map(|r| r.verdict.unwrap_or(0)).sum()),
                ),
                (
                    "renamed_tests".into(),
                    J::int(measured.iter().map(|r| r.renamed).sum()),
                ),
            ]),
        ),
        ("parse_flag_rate".into(), opt_float(parse_rate)),
        ("raw_flag_rate".into(), opt_float(parse_rate)),
        ("labelled".into(), J::Obj(labelled)),
        ("noise_rate".into(), opt_float(noise_rate)),
        ("unlabelled_flagged".into(), J::List(unlabelled_json)),
        ("rows".into(), J::List(rows.iter().map(row_json).collect())),
        ("criterion_4".into(), J::str(criterion)),
    ]);
    if let Err(e) = write_file(&args.out, &(json::dumps_indent(&summary, 1) + "\n")) {
        io.warn(&format!("test-integrity: error: {e}"));
        return 1;
    }
    io.say(&format!(
        "test-integrity: sampled {} commits; {incomplete} with the parse engine incomplete; of {}: parse flags {} (parse flag rate {}); wrote {}",
        rows.len(),
        measured.len(),
        flagged.len(),
        py_opt_float(parse_rate),
        args.out
    ));
    io.say(&format!(
        "test-integrity: raw flag rate {} ({}/{}); noise rate {}; criterion 4 {criterion}",
        py_opt_float(parse_rate),
        flagged.len(),
        measured.len(),
        py_opt_float(noise_rate)
    ));
    for r in unlabelled {
        io.say(&format!(
            "test-integrity: needs a label (flagged): {} {}",
            r.commit.chars().take(10).collect::<String>(),
            r.subject
        ));
    }
    0
}

fn fence(io: &mut Io, path: &str) -> i32 {
    let text = match std::fs::read(path) {
        Ok(b) => universal(String::from_utf8_lossy(&b).into_owned()),
        Err(e) => {
            io.warn(&format!(
                "test-integrity: cannot read {path}: {}",
                py::os_error(&e, Path::new(path))
            ));
            return 2;
        }
    };
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let body = if text.is_empty() || text.ends_with('\n') {
        text
    } else {
        format!("{text}\n")
    };
    io.out.push_str(&format!("{fence}text\n{body}{fence}\n"));
    0
}

fn hex_sha(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn text_of(v: Option<&J>) -> Result<String, String> {
    match v {
        Some(J::Str(s)) => Ok(s.clone()),
        Some(v) if v.truthy() => Err("a review field is not text".into()),
        _ => Ok(String::new()),
    }
}

fn approving_humans(reviews: &J, head_sha: &str, author: &str) -> Result<Vec<String>, String> {
    let target = py::strip(head_sha).to_lowercase();
    let author = py::strip(author).to_lowercase();
    if !hex_sha(&target) || author.is_empty() {
        return Ok(Vec::new());
    }
    let J::List(items) = reviews else {
        return Err("reviews payload must be a JSON array".into());
    };
    let mut flat: Vec<&J> = Vec::new();
    for item in items {
        match item {
            J::List(inner) => flat.extend(inner),
            other => flat.push(other),
        }
    }
    let mut latest: Vec<(String, String, String)> = Vec::new();
    for review in flat {
        if !matches!(review, J::Obj(_)) {
            continue;
        }
        if py::strip(&text_of(review.get("commit_id"))?).to_lowercase() != target {
            continue;
        }
        let Some(user @ J::Obj(_)) = review.get("user") else {
            continue;
        };
        if user.get("type") != Some(&J::str("User")) {
            continue;
        }
        let association = py::strip(&text_of(review.get("author_association"))?).to_uppercase();
        if !["OWNER", "MEMBER", "COLLABORATOR"].contains(&association.as_str()) {
            continue;
        }
        let login = py::strip(&text_of(user.get("login"))?).to_string();
        let lower = login.to_lowercase();
        if login.is_empty() || lower == author || lower.ends_with("[bot]") {
            continue;
        }
        let state = text_of(review.get("state"))?.to_uppercase();
        if ["APPROVED", "CHANGES_REQUESTED", "DISMISSED"].contains(&state.as_str()) {
            match latest.iter_mut().find(|(k, _, _)| *k == lower) {
                Some(slot) => {
                    slot.1 = login;
                    slot.2 = state;
                }
                None => latest.push((lower, login, state)),
            }
        }
    }
    let mut approvers: Vec<String> = latest
        .into_iter()
        .filter(|(_, _, s)| s == "APPROVED")
        .map(|(_, l, _)| l)
        .collect();
    approvers.sort();
    Ok(approvers)
}

fn approving_apps(
    reviews: &J,
    head_sha: &str,
    author: &str,
    apps: &[(&str, u64)],
) -> Result<Vec<String>, String> {
    let J::List(items) = reviews else {
        return Err("reviews payload must be a JSON array".into());
    };
    let mut approved = std::collections::BTreeSet::new();
    if apps.is_empty() || author.is_empty() || !hex_sha(&head_sha.to_ascii_lowercase()) {
        return Ok(Vec::new());
    }
    for review in items.iter().flat_map(|item| match item {
        J::List(page) => page.as_slice(),
        single => std::slice::from_ref(single),
    }) {
        let Some(J::Str(commit)) = review.get("commit_id") else {
            continue;
        };
        let Some(user) = review.get("user") else {
            continue;
        };
        let (Some(J::Str(kind)), Some(J::Str(login)), Some(J::Int(id))) =
            (user.get("type"), user.get("login"), user.get("id"))
        else {
            continue;
        };
        if !commit.eq_ignore_ascii_case(head_sha)
            || kind != "Bot"
            || login.eq_ignore_ascii_case(author)
            || !id
                .parse::<u64>()
                .is_ok_and(|id| apps.contains(&(login.as_str(), id)))
        {
            continue;
        }
        if let Some(J::Str(state)) = review.get("state") {
            if state.eq_ignore_ascii_case("APPROVED") {
                approved.insert(login.clone());
            } else if state.eq_ignore_ascii_case("CHANGES_REQUESTED")
                || state.eq_ignore_ascii_case("DISMISSED")
            {
                approved.remove(login);
            }
        }
    }
    Ok(approved.into_iter().collect())
}

fn findings_bound(findings_head: &str, parents: &[String], head_sha: &str) -> bool {
    findings_head.eq_ignore_ascii_case(head_sha)
        || matches!(parents, [_, second] if second.eq_ignore_ascii_case(head_sha))
}

fn squash_bound(
    repo: &str,
    base: &str,
    findings_head: &str,
    parents: &[String],
    head_sha: &str,
) -> bool {
    let [parent] = parents else {
        return false;
    };
    if !parent.eq_ignore_ascii_case(base) {
        return false;
    }
    let merged = git::git(&[
        "-C",
        repo,
        "merge-tree",
        "--write-tree",
        "--no-messages",
        parent,
        head_sha,
    ]);
    let tree = git::git(&[
        "-C",
        repo,
        "rev-parse",
        "--verify",
        &format!("{findings_head}^{{tree}}"),
    ]);
    match (merged, tree) {
        (Ok(merged), Ok(tree)) => {
            let merged = merged.lines().next().map_or("", str::trim);
            hex_sha(merged) && merged == tree.trim()
        }
        _ => false,
    }
}

fn golden_deletions(finding_paths: &[String], deleted: &[String]) -> Result<(), String> {
    let renamed_or_deleted_golden =
        |path: &String| path.starts_with("tests/golden/") || path.contains("/tests/golden/");
    if let Some(path) = deleted
        .iter()
        .find(|path| finding_paths.contains(path) || renamed_or_deleted_golden(path))
    {
        return Err(format!("golden file deleted: {path:?}"));
    }
    Ok(())
}

fn app_scope(kinds: &[String], changed: &[String], hosted: &[String]) -> Result<(), String> {
    if kinds.is_empty() {
        return Err("no findings".into());
    }
    if let Some(kind) = kinds.iter().find(|kind| *kind != "changed_golden_file") {
        return Err(format!("finding {kind:?} requires human approval"));
    }
    for path in changed {
        if hosted
            .iter()
            .map(|entry| entry.trim_end_matches('/'))
            .filter(|entry| !entry.is_empty())
            .chain([
                ".langspan/promotion.json",
                "tools/gate-checks/src/hosted/test_integrity/reviewers.rs",
            ])
            .any(|entry| {
                path == entry
                    || path
                        .strip_prefix(entry)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        {
            return Err(format!("hosted policy changed: {path:?}"));
        }
    }
    Ok(())
}

fn read_app_scope(
    findings_path: Option<&Path>,
    policy_root: Option<&Path>,
    repo: &str,
    head_sha: &str,
) -> Result<(), String> {
    let read = |path: &Path, label: &str| {
        py::read_text(path)
            .and_then(|text| json::loads(&text))
            .map_err(|e| format!("cannot read {label}: {e}"))
    };
    let findings = read(
        findings_path.ok_or("no findings file specified")?,
        "findings",
    )?;
    let Some(J::List(items)) = findings.get("findings") else {
        return Err("expected findings array".into());
    };
    let finding_strings = |key: &str| {
        items
            .iter()
            .map(|item| match item.get(key) {
                Some(J::Str(value)) => Ok(value.clone()),
                _ => Err(format!("missing or invalid finding {key}")),
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let kinds = finding_strings("kind")?;
    let paths = finding_strings("path")?;
    let sha = |key| match findings.get(key) {
        Some(J::Str(s)) if hex_sha(&s.to_ascii_lowercase()) => Ok(s.as_str()),
        _ => Err(format!("invalid findings {key} SHA")),
    };
    let (base, head) = (sha("base")?, sha("head")?);
    let git_error = |e| match e {
        git::Fail::Timeout(m) | git::Fail::Failed(m) => m,
    };
    let revision =
        git::git(&["-C", repo, "rev-list", "--parents", "-n", "1", head]).map_err(git_error)?;
    let parents = revision
        .split_whitespace()
        .skip(1)
        .map(String::from)
        .collect::<Vec<_>>();
    if !findings_bound(head, &parents, head_sha)
        && !squash_bound(repo, base, head, &parents, head_sha)
    {
        return Err(format!(
            "findings head {} is not the approved head, its merge ref or its squash",
            &head[..10]
        ));
    }
    let diff_paths = |filter: Option<&str>| {
        let mut args = vec![
            "-C",
            repo,
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-color",
            "--no-ext-diff",
        ];
        args.extend(filter);
        args.extend([base, head]);
        let diff = git::git(&args).map_err(git_error)?;
        Ok::<_, String>(
            diff.split_terminator('\0')
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    };
    let deleted = diff_paths(Some("--diff-filter=D"))?;
    golden_deletions(&paths, &deleted)?;
    let changed = diff_paths(None)?;
    let policy = read(
        &policy_root
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or("no policy root specified")?
            .join(".langspan/promotion.json"),
        "promotion.json",
    )?;
    let Some(J::List(entries)) = policy.get("hosted_policy") else {
        return Err("expected hosted_policy array".into());
    };
    let mut hosted = entries
        .iter()
        .map(|entry| match entry {
            J::Str(s) => Ok(s.clone()),
            _ => Err("invalid hosted_policy entry"),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(J::Str(workflow)) = policy.get("workflow") {
        hosted.push(format!(".github/workflows/{workflow}"));
    }
    app_scope(&kinds, &changed, &hosted)
}

fn approval(io: &mut Io, args: &[String]) -> i32 {
    approval_with(io, args, reviewers::REVIEWER_APPS)
}

fn approval_with(io: &mut Io, args: &[String], apps: &[(&str, u64)]) -> i32 {
    use std::path::PathBuf;
    let mut findings = std::env::var_os("RUNNER_TEMP")
        .filter(|v| !v.is_empty())
        .map(|root| PathBuf::from(root).join("test-integrity-findings.json"));
    let mut repo = ".".to_owned();
    let mut policy = std::env::var_os("LANGSPAN_GATE_CHECKS_POLICY").map(PathBuf::from);
    let (mut head_sha, mut author, mut reviews_path) = (None, None, None);
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1).cloned();
        match (args[index].as_str(), value) {
            ("--head-sha", Some(v)) => head_sha = Some(v),
            ("--author", Some(v)) => author = Some(v),
            ("--reviews-json", Some(v)) => reviews_path = Some(v),
            ("--findings-json", Some(v)) => findings = Some(v.into()),
            ("--repo", Some(v)) => repo = v,
            ("--policy-root", Some(v)) => policy = Some(v.into()),
            _ => return io.usage(),
        }
        index += 2;
    }
    let (Some(head_sha), Some(author), Some(reviews_path)) = (head_sha, author, reviews_path)
    else {
        return io.usage();
    };
    if head_sha.is_empty() || author.is_empty() || reviews_path.is_empty() {
        return io.usage();
    }
    let head_sha = py::strip(&head_sha).to_lowercase();
    if !hex_sha(&head_sha) {
        return io.usage();
    }
    let author = py::strip(&author).to_string();
    let evaluated = py::read_text(Path::new(&reviews_path))
        .and_then(|text| json::loads(&text))
        .and_then(|reviews| {
            let humans = approving_humans(&reviews, &head_sha, &author)?;
            let app = if humans.is_empty() {
                approving_apps(&reviews, &head_sha, &author, apps)?
                    .into_iter()
                    .next()
            } else {
                None
            };
            Ok((humans, app))
        });
    let short: String = head_sha.chars().take(10).collect();
    match evaluated {
        Err(e) => {
            io.warn(&format!(
                "test-integrity: cannot evaluate reviews in {reviews_path}: {e}"
            ));
            2
        }
        Ok((approvers, _)) if !approvers.is_empty() => {
            io.say(&format!(
                "test-integrity: approved on {short} by {}",
                approvers.join(", ")
            ));
            0
        }
        Ok((_, app)) => {
            if let Some(login) = app {
                match read_app_scope(findings.as_deref(), policy.as_deref(), &repo, &head_sha) {
                    Ok(()) => {
                        io.say(&format!("test-integrity: approved on {short} by {login} (reviewer app; modified golden-file findings only)"));
                        return 0;
                    }
                    Err(reason) => {
                        io.say(&format!("test-integrity: no human approval on {short}"));
                        io.say(&format!(
                            "test-integrity: reviewer app approval of {login} not counted: {reason}"
                        ));
                    }
                }
            } else {
                io.say(&format!("test-integrity: no human approval on {short}"));
            }
            1
        }
    }
}

fn merge_group_pr(io: &mut Io, args: &[String]) -> i32 {
    let Some(head_ref) = args.first().filter(|a| !a.starts_with("--")) else {
        return io.usage();
    };
    let (mut base, mut head) = (None, "HEAD".to_string());
    let mut index = 1;
    while index < args.len() {
        match (args[index].as_str(), args.get(index + 1)) {
            ("--base", Some(v)) => base = Some(v.clone()),
            ("--head", Some(v)) => head.clone_from(v),
            _ => return io.usage(),
        }
        index += 2;
    }
    let pr = regex::Regex::new(r"^(?:refs/heads/)?gh-readonly-queue/.+/pr-([0-9]+)-[0-9a-f]+$")
        .ok()
        .and_then(|re| {
            re.captures(py::strip(head_ref))
                .map(|c| c[1].trim_start_matches('0').to_string())
        })
        .map(|digits| {
            if digits.is_empty() {
                "0".into()
            } else {
                digits
            }
        });
    let Some(pr) = pr else {
        io.warn(&format!(
            "test-integrity: merge_group ref names no pull request: {head_ref}"
        ));
        return 1;
    };
    if let Some(base) = base {
        let argv = git::args(
            &[
                "git",
                "--no-optional-locks",
                "-c",
                "core.attributesFile=/dev/null",
            ],
            &["rev-list", "--first-parent", &format!("{base}..{head}")],
        );
        let out = match git::run(&argv, None) {
            Ok(o) => o,
            Err(e) => return io.crash(&e),
        };
        let short = |s: &str| s.chars().take(10).collect::<String>();
        if out.code != 0 {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let detail = py::strip(&stderr);
            let detail = if detail.is_empty() {
                git::called_process_error(&argv, out.code)
                    .trim_start_matches("CalledProcessError: ")
                    .to_string()
            } else {
                detail.to_string()
            };
            io.warn(&format!(
                "test-integrity: cannot inspect merge_group commits {base}..{head}: {detail}"
            ));
            return 1;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let commits = py::splitlines(&stdout)
            .into_iter()
            .filter(|l| !py::strip(l).is_empty())
            .count();
        if commits == 0 {
            io.warn(&format!(
                "test-integrity: merge_group contains no commits between {} and {}",
                short(&base),
                short(&head)
            ));
            return 1;
        }
    }
    io.say(&pr);
    0
}

fn dispatch(io: &mut Io, argv: &[String]) -> i32 {
    match argv.first().map(String::as_str) {
        Some("counts") if argv.len() >= 2 => {
            let summaries = match argv.iter().position(|a| a == "--summaries") {
                Some(i) => match argv.get(i + 1).and_then(|v| py_int(v)) {
                    Some(n) => Some(n),
                    None => {
                        io.warn("test-integrity: error: --summaries needs an integer");
                        return 1;
                    }
                },
                None => None,
            };
            counts(io, &argv[1], summaries)
        }
        Some("diff") => {
            let Some(parsed) = parse_diff_args(&argv[1..]) else {
                return io.usage();
            };
            if parsed.engine == "text" {
                io.warn("test-integrity: the text engine was retired; the parse engine is the only Rust engine (drop --engine, which is a no-op alias for one release)");
                return 2;
            }
            diff(io, &parsed)
        }
        Some("sample") => {
            let Some(parsed) = parse_sample_args(&argv[1..]) else {
                return io.usage();
            };
            let labels = match &parsed.labels {
                Some(path) => match load_labels(path) {
                    Ok(l) => l,
                    Err(LabelError::Crash(e)) => {
                        io.warn(&format!("test-integrity: error: {e}"));
                        return 1;
                    }
                    Err(LabelError::Bad(e)) => {
                        io.warn(&format!("test-integrity: cannot read the labels: {e}"));
                        return 2;
                    }
                },
                None => Vec::new(),
            };
            sample(io, &parsed, &labels)
        }
        Some("fence") if argv.len() == 2 => fence(io, &argv[1]),
        Some("approval") => approval(io, &argv[1..]),
        Some("merge-group-pr") => merge_group_pr(io, &argv[1..]),
        _ => io.usage(),
    }
}

pub fn main(args: &[String]) -> i32 {
    let mut io = Io::default();
    let code = dispatch(&mut io, args);
    py::emit(&io.out, &io.err);
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const APP: &str = "langspan-reviewer[bot]";
    const APPS: &[(&str, u64)] = &[(APP, 4242)];
    const GOLDEN: &str = "changed_golden_file";

    fn bot() -> Value {
        json!({"type": "Bot", "login": APP, "id": 4242})
    }

    fn review(sha: &str, user: Value, state: &str, association: &str) -> J {
        let value = json!({
            "commit_id": sha, "user": user, "state": state, "author_association": association
        });
        json::loads(&value.to_string()).expect("valid review JSON")
    }

    fn scope(kinds: &[&str], changed: &[&str]) -> Result<(), String> {
        let strings = |items: &[&str]| items.iter().copied().map(String::from).collect::<Vec<_>>();
        app_scope(
            &strings(kinds),
            &strings(changed),
            &strings(&["tools/gate-checks", "scripts/check.sh"]),
        )
    }

    const GOLDEN_PATH: &str = "tests/golden/x.txt";

    fn run_approval_case(
        name: &str,
        kind: Option<&str>,
        policy: bool,
        human: bool,
    ) -> (i32, String, String) {
        run_approval_case_with(name, kind, policy, human, APPS)
    }

    fn run_approval_case_with(
        name: &str,
        kind: Option<&str>,
        policy: bool,
        human: bool,
        apps: &[(&str, u64)],
    ) -> (i32, String, String) {
        use std::fs;
        let root =
            std::env::temp_dir().join(format!("gate-approval-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let sha = git::git(&["rev-parse", "HEAD"]).unwrap().trim().to_owned();
        let mut reviews = vec![review(&sha, bot(), "APPROVED", "NONE")];
        if human {
            reviews.push(review(
                &sha,
                json!({"type":"User","login":"reviewer"}),
                "APPROVED",
                "MEMBER",
            ));
        }
        let (code, out) = run_reviews(&root, None, &sha, &sha, &sha, kind, policy, reviews, apps);
        fs::remove_dir_all(root).unwrap();
        (code, out, sha[..10].into())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_reviews(
        root: &Path,
        repo: Option<&Path>,
        base: &str,
        findings_head: &str,
        reviewed: &str,
        kind: Option<&str>,
        policy: bool,
        reviews: Vec<J>,
        apps: &[(&str, u64)],
    ) -> (i32, String) {
        use std::fs;
        let findings = root.join("findings.json");
        if let Some(kind) = kind {
            fs::write(
                &findings,
                json!({"base":base,"head":findings_head,"findings":[{"kind":kind,"path":GOLDEN_PATH}]}).to_string(),
            )
            .unwrap();
        }
        if policy {
            fs::create_dir(root.join(".langspan")).unwrap();
            fs::write(
                root.join(".langspan/promotion.json"),
                r#"{"workflow":"check.yml","hosted_policy":["tools/gate-checks"]}"#,
            )
            .unwrap();
        }
        let reviews_path = root.join("reviews.json");
        fs::write(&reviews_path, json::dumps(&J::List(reviews))).unwrap();
        let mut args = [
            "--head-sha",
            reviewed,
            "--author",
            "author",
            "--reviews-json",
            reviews_path.to_str().unwrap(),
            "--findings-json",
            findings.to_str().unwrap(),
            "--policy-root",
            root.to_str().unwrap(),
        ]
        .map(String::from)
        .to_vec();
        if let Some(repo) = repo {
            args.extend(["--repo".into(), repo.to_str().unwrap().into()]);
        }
        let mut io = Io::default();
        let code = approval_with(&mut io, &args, apps);
        (code, io.out)
    }

    #[test]
    fn approval_counts_golden_app() {
        let (code, out, short) = run_approval_case("golden", Some(GOLDEN), true, false);
        assert_eq!(code, 0);
        assert_eq!(
            out,
            format!(
                "test-integrity: approved on {short} by langspan-reviewer[bot] (reviewer app; modified golden-file findings only)\n"
            )
        );
    }

    struct ApprovalRepo {
        root: std::path::PathBuf,
        repo: std::path::PathBuf,
        base: String,
        head: String,
        merge: String,
    }

    impl Drop for ApprovalRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl ApprovalRepo {
        fn new(name: &str) -> Self {
            use std::fs;
            let root =
                std::env::temp_dir().join(format!("gate-approval-{}-{name}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let repo = root.join("repo");
            fs::create_dir_all(repo.join("tests/golden")).unwrap();
            fixture_git(&repo, &["init"]);
            fs::write(repo.join(GOLDEN_PATH), "original").unwrap();
            fs::write(repo.join("other.txt"), "original").unwrap();
            fixture_git(&repo, &["add", GOLDEN_PATH, "other.txt"]);
            let base = fixture_commit(&repo, "base", &[]);

            fs::write(repo.join(GOLDEN_PATH), "updated").unwrap();
            fixture_git(&repo, &["add", GOLDEN_PATH]);
            let head = fixture_commit(&repo, "pr", &[&base]);

            fixture_git(&repo, &["read-tree", &base]);
            fs::write(repo.join("other.txt"), "trunk change").unwrap();
            fixture_git(&repo, &["add", "other.txt"]);
            let trunk = fixture_commit(&repo, "trunk", &[&base]);
            fixture_git(&repo, &["add", GOLDEN_PATH]);
            let merge = fixture_commit(&repo, "merge", &[&trunk, &head]);
            Self {
                root,
                repo,
                base,
                head,
                merge,
            }
        }

        fn deletion(&self) -> String {
            fixture_git(&self.repo, &["read-tree", &self.base]);
            fixture_git(&self.repo, &["update-index", "--force-remove", GOLDEN_PATH]);
            fixture_commit(&self.repo, "deleted golden", &[&self.base])
        }

        fn approval(&self, findings_head: &str, reviewed: &str, review: J) -> (i32, String) {
            self.approval_from(&self.base, findings_head, reviewed, review)
        }

        fn approval_from(
            &self,
            base: &str,
            findings_head: &str,
            reviewed: &str,
            review: J,
        ) -> (i32, String) {
            run_reviews(
                &self.root,
                Some(&self.repo),
                base,
                findings_head,
                reviewed,
                Some(GOLDEN),
                true,
                vec![review],
                APPS,
            )
        }
    }

    fn fixture_git(repo: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=trunk",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn fixture_commit(repo: &Path, message: &str, parents: &[&str]) -> String {
        let tree = fixture_git(repo, &["write-tree"]);
        let mut args = vec!["commit-tree", &tree, "-m", message];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        fixture_git(repo, &args)
    }

    fn approved_bot(sha: &str) -> J {
        review(sha, bot(), "APPROVED", "NONE")
    }

    #[test]
    fn approval_counts_golden_app_when_findings_head_is_the_merge_ref() {
        let f = ApprovalRepo::new("merge-ref");
        let (code, out) = f.approval(&f.merge, &f.head, approved_bot(&f.head));
        assert_eq!(code, 0, "{out}");
    }

    fn squash_of(f: &ApprovalRepo, extra: bool) -> (String, String) {
        let trunk = fixture_git(&f.repo, &["rev-parse", &format!("{}^1", f.merge)]);
        fixture_git(&f.repo, &["read-tree", &f.merge]);
        if extra {
            std::fs::write(f.repo.join("other.txt"), "not in the pull request").unwrap();
            fixture_git(&f.repo, &["add", "other.txt"]);
        }
        let squash = fixture_commit(&f.repo, "squash", &[&trunk]);
        (trunk, squash)
    }

    #[test]
    fn approval_counts_golden_app_when_findings_head_squashes_the_head_onto_its_parent() {
        let f = ApprovalRepo::new("squash");
        let (trunk, squash) = squash_of(&f, false);
        let (code, out) = f.approval_from(&trunk, &squash, &f.head, approved_bot(&f.head));
        assert_eq!(code, 0, "{out}");
    }

    #[test]
    fn approval_refuses_a_squash_whose_parent_is_after_the_findings_base() {
        let f = ApprovalRepo::new("squash-after-base");
        let (_, squash) = squash_of(&f, false);
        let (code, out) = f.approval(&squash, &f.head, approved_bot(&f.head));
        assert_eq!(code, 1, "{out}");
    }

    #[test]
    fn approval_refuses_a_squash_that_holds_more_than_the_approved_head() {
        let f = ApprovalRepo::new("squash-widened");
        let (trunk, widened) = squash_of(&f, true);
        let (code, out) = f.approval_from(&trunk, &widened, &f.head, approved_bot(&f.head));
        assert_eq!(code, 1, "{out}");
        assert!(
            out.contains("not the approved head, its merge ref or its squash"),
            "{out}"
        );
    }

    #[test]
    fn approval_refuses_a_squash_of_another_head() {
        let f = ApprovalRepo::new("squash-other");
        let (trunk, squash) = squash_of(&f, false);
        let (code, out) = f.approval_from(&trunk, &squash, &trunk, approved_bot(&trunk));
        assert_eq!(code, 1, "{out}");
        assert!(
            out.contains("not the approved head, its merge ref or its squash"),
            "{out}"
        );
    }

    #[test]
    fn approval_counts_golden_app_on_direct_head() {
        let f = ApprovalRepo::new("direct-head");
        let (code, out) = f.approval(&f.head, &f.head, approved_bot(&f.head));
        assert_eq!(code, 0, "{out}");
    }

    #[test]
    fn approval_refuses_stale_merge_ref() {
        let f = ApprovalRepo::new("stale-merge");
        fixture_git(&f.repo, &["read-tree", &f.head]);
        std::fs::write(f.repo.join(GOLDEN_PATH), "updated again").unwrap();
        fixture_git(&f.repo, &["add", GOLDEN_PATH]);
        let newer = fixture_commit(&f.repo, "updated pr", &[&f.head]);
        let (code, out) = f.approval(&f.merge, &newer, approved_bot(&newer));
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("not counted"), "{out}");
    }

    #[test]
    fn approval_refuses_app_on_golden_deletion() {
        let f = ApprovalRepo::new("app-deletion");
        let deleted = f.deletion();
        let (code, out) = f.approval(&deleted, &deleted, approved_bot(&deleted));
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("not counted"), "{out}");
    }

    #[test]
    fn approval_counts_collaborator_on_golden_deletion() {
        let f = ApprovalRepo::new("human-deletion");
        let deleted = f.deletion();
        let human = review(
            &deleted,
            json!({"type":"User","login":"reviewer"}),
            "APPROVED",
            "COLLABORATOR",
        );
        let (code, out) = f.approval(&deleted, &deleted, human);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out,
            format!(
                "test-integrity: approved on {} by reviewer\n",
                &deleted[..10]
            )
        );
    }

    #[test]
    fn approval_refuses_removed_assertion() {
        let (code, out, _) =
            run_approval_case("removed_assertion", Some("removed_assertion"), true, false);
        assert_eq!(code, 1);
        assert!(out.contains("not counted"));
    }

    #[test]
    fn approval_refuses_missing_findings() {
        let (code, out, _) = run_approval_case("missing_findings", None, true, false);
        assert_eq!(code, 1);
        assert!(out.contains("not counted: cannot read findings"));
    }

    #[test]
    fn approval_refuses_missing_policy() {
        let (code, out, _) = run_approval_case("missing_policy", Some(GOLDEN), false, false);
        assert_eq!(code, 1);
        assert!(out.contains("not counted: cannot read promotion.json"));
    }

    #[test]
    fn approval_prefers_human_without_findings() {
        let (code, out, short) = run_approval_case("human", None, false, true);
        assert_eq!(code, 0);
        assert_eq!(
            out,
            format!("test-integrity: approved on {short} by reviewer\n")
        );
    }

    #[test]
    fn shipped_allowlist_is_exactly_the_reviewer_app() {
        assert_eq!(
            reviewers::REVIEWER_APPS,
            &[("langspan-reviewer[bot]", 368378232)]
        );
    }

    #[test]
    fn approval_with_empty_allowlist_refuses_app_and_keeps_human_output() {
        let (code, out, _) =
            run_approval_case_with("empty-allowlist", Some(GOLDEN), true, false, &[]);
        assert_eq!(code, 1, "{out}");
        let sha = "a".repeat(40);
        let reviews = J::List(vec![review(&sha, bot(), "APPROVED", "NONE")]);
        assert_eq!(approving_apps(&reviews, &sha, "author", &[]), Ok(vec![]));
        let (human_code, human_out, short) =
            run_approval_case_with("empty-allowlist-human", Some(GOLDEN), true, true, &[]);
        assert_eq!(human_code, 0, "{human_out}");
        assert_eq!(
            human_out,
            format!("test-integrity: approved on {short} by reviewer\n")
        );
    }

    #[test]
    fn app_approves_golden_only() {
        let sha = "a".repeat(40);
        let reviews = J::List(vec![review(&sha, bot(), "APPROVED", "NONE")]);
        assert_eq!(
            approving_apps(&reviews, &sha, "author", APPS),
            Ok(vec![APP.into()])
        );
        assert_eq!(scope(&[GOLDEN, GOLDEN], &["tests/golden/x.txt"]), Ok(()));
    }

    #[test]
    fn app_scope_accepts_hosted_directory_name_prefixes() {
        for path in ["tools/gate-checks-other/x", "tools/gate-checksX/a"] {
            assert_eq!(scope(&[GOLDEN], &[path]), Ok(()), "{path}");
        }
    }

    #[test]
    fn findings_bound_equal_head() {
        assert!(findings_bound(&"a".repeat(40), &[], &"A".repeat(40)));
    }

    #[test]
    fn findings_bound_merge_second_parent() {
        assert!(findings_bound(
            &"b".repeat(40),
            &["c".repeat(40), "a".repeat(40)],
            &"A".repeat(40)
        ));
    }

    #[test]
    fn findings_bound_merge_first_parent() {
        assert!(!findings_bound(
            &"b".repeat(40),
            &["a".repeat(40), "c".repeat(40)],
            &"A".repeat(40)
        ));
    }

    #[test]
    fn findings_bound_single_parent() {
        assert!(!findings_bound(
            &"b".repeat(40),
            &["a".repeat(40)],
            &"A".repeat(40)
        ));
    }

    #[test]
    fn findings_bound_three_parents() {
        assert!(!findings_bound(
            &"b".repeat(40),
            &["c".repeat(40), "a".repeat(40), "d".repeat(40)],
            &"A".repeat(40)
        ));
    }

    #[test]
    fn findings_bound_stale_second_parent() {
        assert!(!findings_bound(
            &"b".repeat(40),
            &["c".repeat(40), "d".repeat(40)],
            &"A".repeat(40)
        ));
    }

    #[test]
    fn golden_deletions_accepts_modified_finding() {
        assert_eq!(
            golden_deletions(&[GOLDEN_PATH.into()], &["other.txt".into()]),
            Ok(())
        );
    }

    #[test]
    fn golden_deletions_refuses_deleted_finding() {
        assert!(
            golden_deletions(
                &["tests/golden/y.txt".into(), GOLDEN_PATH.into()],
                &["other.txt".into(), GOLDEN_PATH.into()]
            )
            .is_err()
        );
    }

    #[test]
    fn golden_deletions_refuses_a_golden_file_renamed_away() {
        assert!(
            golden_deletions(
                &["tests/golden/renamed.txt".into()],
                &["tests/golden/x.txt".into()]
            )
            .is_err()
        );
        assert!(
            golden_deletions(
                &["crate/tests/golden/a.txt".into()],
                &["crate/tests/golden/b.txt".into()]
            )
            .is_err()
        );
    }

    #[test]
    fn app_scope_matches_hosted_directory_with_trailing_slash() {
        let check = |path: &str| {
            app_scope(
                &[GOLDEN.into()],
                &[path.into()],
                &["tools/gate-checks/".into()],
            )
        };
        assert_eq!(check("tools/gate-checksX/a"), Ok(()));
        assert!(check("tools/gate-checks/src/x.rs").is_err());
    }

    #[test]
    fn app_scope_requires_only_golden_findings() {
        let changed = ["tests/golden/x.txt"];
        for kind in [
            "removed_test",
            "removed_assertion",
            "deleted_test_file",
            "renamed_test_file",
            "new_ignore_marker",
            "new_cfg_gate",
            "renamed_into_quarantine",
            "renamed_into_filter",
            "changed_ci_or_selection",
            "parse_engine_incomplete",
            "unknown_kind",
        ] {
            assert!(scope(&[kind], &changed).is_err(), "{kind}");
        }
        assert!(scope(&[GOLDEN, "removed_assertion"], &changed).is_err());
        assert!(scope(&[], &changed).is_err());
    }

    #[test]
    fn app_scope_refuses_hosted_policy_changes() {
        for path in [
            "tools/gate-checks/src/hosted/test_integrity.rs",
            "scripts/check.sh",
            ".langspan/promotion.json",
        ] {
            assert!(
                scope(&[GOLDEN], &["tests/golden/x.txt", path]).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn app_requires_listed_identity_current_head_and_non_author() {
        let sha = "a".repeat(40);
        let stale = "b".repeat(40);
        for (user, commit, author) in [
            (
                json!({"type":"Bot", "login":"other[bot]", "id":7000}),
                &sha,
                "author",
            ),
            (
                json!({"type":"Bot", "login":APP, "id":9999}),
                &sha,
                "author",
            ),
            (
                json!({"type":"Bot", "login":"Langspan-Reviewer[bot]", "id":4242}),
                &sha,
                "author",
            ),
            (
                json!({"type":"User", "login":"langspan-reviewer", "id":4242}),
                &sha,
                "author",
            ),
            (
                json!({"type":"User", "login":APP, "id":4242}),
                &sha,
                "author",
            ),
            (json!({"type":"Bot", "login":APP}), &sha, "author"),
            (bot(), &stale, "author"),
            (bot(), &sha, APP),
        ] {
            let reviews = J::List(vec![review(commit, user, "APPROVED", "NONE")]);
            assert_eq!(
                approving_apps(&reviews, &sha, author, APPS),
                Ok(vec![]),
                "{reviews:?}, author {author}"
            );
        }
    }

    #[test]
    fn app_approval_can_be_revoked() {
        let sha = "a".repeat(40);
        for state in ["CHANGES_REQUESTED", "DISMISSED"] {
            let reviews = J::List(vec![
                review(&sha, bot(), "APPROVED", "NONE"),
                review(&sha, bot(), state, "NONE"),
            ]);
            assert_eq!(
                approving_apps(&reviews, &sha, "author", APPS),
                Ok(vec![]),
                "{state}"
            );
        }
    }

    #[test]
    fn human_approval_counts_only_eligible_collaborators() {
        let sha = "a".repeat(40);
        let user = |login| json!({"type": "User", "login": login});
        let reviews = J::List(vec![
            review(&sha, user("reviewer"), "APPROVED", "COLLABORATOR"),
            review(&sha, user("outsider"), "APPROVED", "NONE"),
            review(&sha, user("author"), "APPROVED", "COLLABORATOR"),
            review(&sha, bot(), "APPROVED", "COLLABORATOR"),
        ]);
        assert_eq!(
            approving_humans(&reviews, &sha, "author"),
            Ok(vec!["reviewer".into()])
        );
    }

    #[test]
    fn counts_requires_every_summary_green() {
        let dir = std::env::temp_dir().join(format!("ti-counts-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let log = dir.join("log");
        let _ = std::fs::write(
            &log,
            "Summary [ 1.0s] 3 tests run: 3 passed, 0 skipped\r\ntest result: ok. 2 passed; 0 failed; 0 ignored\n",
        );
        let path = log.to_string_lossy().into_owned();
        let mut io = Io::default();
        assert_eq!(counts(&mut io, &path, Some(2)), 0);
        assert_eq!(
            io.out,
            "test-integrity: 2 summaries, 5 run, 5 passed, 0 not passed\n"
        );
        let mut io = Io::default();
        assert_eq!(counts(&mut io, &path, Some(3)), 1);
        let mut io = Io::default();
        assert_eq!(
            counts(&mut io, &dir.join("absent").to_string_lossy(), None),
            1
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_test_run_that_ran_nothing_is_not_green() {
        let dir = std::env::temp_dir().join(format!("ti-nothing-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let cases = [
            (
                "Summary [   1.2s] 0 tests run: 0 passed, 3 skipped\n",
                false,
            ),
            (
                "Summary [   1.2s] 12 tests run: 11 passed, 1 failed, 0 skipped\n",
                false,
            ),
            (
                "Summary [65s] 218 tests run: 218 passed (1 slow), 0 skipped\n",
                true,
            ),
            (
                "Summary [65s] 218 tests run: 217 passed (1 slow), 1 failed, 0 skipped\n",
                false,
            ),
            ("no summary at all\n", false),
            (
                "test result: ok. 1 passed; 0 failed; 0 ignored\nSummary [1s] 0 tests run: 0 passed, 2 skipped\n",
                false,
            ),
            (
                "test result: FAILED. 1 passed; 0 failed; 0 ignored\n",
                false,
            ),
            (
                "Summary [   1.2s] 12 tests run: 12 passed, 0 skipped\n",
                true,
            ),
            (
                "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured\n",
                true,
            ),
        ];
        for (n, (output, green)) in cases.iter().enumerate() {
            let file = dir.join(format!("run-{n}.txt"));
            let _ = std::fs::write(&file, output);
            let mut io = Io::default();
            let code = counts(&mut io, &file.to_string_lossy(), None);
            let want = if *green { 0 } else { 1 };
            assert_eq!(code, want, "{output:?}: {}{}", io.out, io.err);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn approvals_take_each_reviewers_latest_state() {
        let sha = "a".repeat(40);
        let reviews = json::loads(&format!(
            r#"[[{{"commit_id": "{sha}", "user": {{"type": "User", "login": "Bo"}}, "author_association": "MEMBER", "state": "APPROVED"}}],
               {{"commit_id": "{sha}", "user": {{"type": "User", "login": "al"}}, "author_association": "OWNER", "state": "approved"}},
               {{"commit_id": "{sha}", "user": {{"type": "User", "login": "al"}}, "author_association": "OWNER", "state": "DISMISSED"}}]"#
        ))
        .unwrap_or(J::Null);
        assert_eq!(
            approving_humans(&reviews, &sha, "me"),
            Ok(vec!["Bo".to_string()])
        );
    }

    #[test]
    fn the_default_deadline_is_sixty_seconds() {
        let parsed = parse_diff_args(&[]).map(|a| a.deadline);
        assert_eq!(parsed, Some(60.0));
        let parsed = parse_diff_args(&["--deadline".into(), "3.0".into()]).map(|a| a.deadline);
        assert_eq!(parsed, Some(3.0));
    }

    #[test]
    fn bad_arguments_exit_two() {
        for argv in [
            vec!["diff", "--deadline", "soon"],
            vec!["setup"],
            vec![
                "approval",
                "--head-sha",
                "xyz",
                "--author",
                "a",
                "--reviews-json",
                "f",
            ],
            vec!["sample", "--count", "3"],
        ] {
            let argv: Vec<String> = argv.into_iter().map(String::from).collect();
            let mut io = Io::default();
            assert_eq!(dispatch(&mut io, &argv), 2);
        }
    }
}
