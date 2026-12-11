use std::fmt::Write as _;
use std::io::Write as _;

const USAGE: &str = "usage: gate-checks experiment-ledger {add,show} ...";

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c.is_ascii() && (c as u32) >= 0x20 => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
    out
}

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn now_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (year, month, day) = civil(secs.div_euclid(86_400));
    let rest = secs.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Text(String),
    Other(String),
    Object(Vec<(String, Json)>),
    List(Vec<Json>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn shown(&self) -> String {
        match self {
            Json::Text(s) | Json::Other(s) => s.clone(),
            other => format!("{other:?}"),
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        self.at += self.text[self.at..].len() - self.text[self.at..].trim_start().len();
    }

    fn value(&mut self) -> Option<Json> {
        self.skip();
        let rest = &self.text[self.at..];
        match rest.chars().next()? {
            '{' => {
                self.at += 1;
                let mut fields = Vec::new();
                self.skip();
                if self.text[self.at..].starts_with('}') {
                    self.at += 1;
                    return Some(Json::Object(fields));
                }
                loop {
                    self.skip();
                    let Json::Text(key) = self.value()? else {
                        return None;
                    };
                    self.skip();
                    self.at += self.text[self.at..].starts_with(':').then_some(1)?;
                    let value = self.value()?;
                    if let Some(slot) = fields.iter_mut().find(|(k, _)| *k == key) {
                        slot.1 = value;
                    } else {
                        fields.push((key, value));
                    }
                    self.skip();
                    match self.text[self.at..].chars().next()? {
                        ',' => self.at += 1,
                        '}' => {
                            self.at += 1;
                            return Some(Json::Object(fields));
                        }
                        _ => return None,
                    }
                }
            }
            '[' => {
                self.at += 1;
                let mut items = Vec::new();
                self.skip();
                if self.text[self.at..].starts_with(']') {
                    self.at += 1;
                    return Some(Json::List(items));
                }
                loop {
                    items.push(self.value()?);
                    self.skip();
                    match self.text[self.at..].chars().next()? {
                        ',' => self.at += 1,
                        ']' => {
                            self.at += 1;
                            return Some(Json::List(items));
                        }
                        _ => return None,
                    }
                }
            }
            '"' => {
                let mut de =
                    serde_json::Deserializer::from_str(rest).into_iter::<serde_json::Value>();
                let parsed = de.next()?.ok()?;
                self.at += de.byte_offset();
                parsed.as_str().map(|s| Json::Text(s.to_string()))
            }
            _ => {
                let mut de =
                    serde_json::Deserializer::from_str(rest).into_iter::<serde_json::Value>();
                let parsed = de.next()?.ok()?;
                self.at += de.byte_offset();
                Some(Json::Other(parsed.to_string()))
            }
        }
    }
}

fn parse(line: &str) -> Option<Json> {
    let mut reader = Reader { text: line, at: 0 };
    let value = reader.value()?;
    reader.skip();
    (reader.at == line.len()).then_some(value)
}

fn usage_error(sub: &str, message: &str) -> i32 {
    eprintln!("{USAGE}");
    eprintln!("gate-checks experiment-ledger{sub}: error: {message}");
    2
}

fn options(args: &[String], sub: &str, known: &[&str]) -> Result<Vec<(String, String)>, i32> {
    let mut found = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (arg.clone(), None),
        };
        if !known.contains(&flag.as_str()) {
            return Err(usage_error(sub, &format!("unrecognized arguments: {arg}")));
        }
        let Some(value) = inline.or_else(|| words.next().cloned()) else {
            return Err(usage_error(
                sub,
                &format!("argument {flag}: expected one argument"),
            ));
        };
        found.push((flag, value));
    }
    Ok(found)
}

fn last<'o>(options: &'o [(String, String)], flag: &str) -> Option<&'o str> {
    options
        .iter()
        .rev()
        .find(|(f, _)| f == flag)
        .map(|(_, v)| v.as_str())
}

fn add(args: &[String]) -> i32 {
    let known = [
        "--file",
        "--hypothesis",
        "--revision",
        "--command",
        "--metric",
        "--verdict",
        "--note",
    ];
    let options = match options(args, " add", &known) {
        Ok(options) => options,
        Err(code) => return code,
    };
    let missing: Vec<&str> = [
        "--file",
        "--hypothesis",
        "--revision",
        "--command",
        "--verdict",
    ]
    .into_iter()
    .filter(|flag| last(&options, flag).is_none())
    .collect();
    if !missing.is_empty() {
        return usage_error(
            " add",
            &format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        );
    }
    let verdict = last(&options, "--verdict").unwrap_or_default();
    if !["kept", "rejected", "crashed"].contains(&verdict) {
        return usage_error(
            " add",
            &format!(
                "argument --verdict: invalid choice: '{verdict}' (choose from 'kept', 'rejected', 'crashed')"
            ),
        );
    }
    let mut metrics: Vec<(String, String)> = Vec::new();
    for (_, metric) in options.iter().filter(|(f, _)| f == "--metric") {
        let Some((name, value)) = metric.split_once('=') else {
            return usage_error("", &format!("--metric takes NAME=VALUE: {metric}"));
        };
        match metrics.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value.to_string(),
            None => metrics.push((name.to_string(), value.to_string())),
        }
    }
    if metrics.is_empty() {
        return usage_error("", "record at least one --metric");
    }
    let field = |flag: &str| quote(last(&options, flag).unwrap_or_default());
    let metrics: Vec<String> = metrics
        .iter()
        .map(|(name, value)| format!("{}: {}", quote(name), quote(value)))
        .collect();
    let row = format!(
        "{{\"at\": {}, \"hypothesis\": {}, \"revision\": {}, \"command\": {}, \"metrics\": {{{}}}, \"verdict\": {}, \"note\": {}}}\n",
        quote(&now_utc()),
        field("--hypothesis"),
        field("--revision"),
        field("--command"),
        metrics.join(", "),
        field("--verdict"),
        field("--note"),
    );
    let file = last(&options, "--file").unwrap_or_default();
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut f| f.write_all(row.as_bytes()));
    match written {
        Ok(()) => 0,
        Err(e) => {
            eprintln!(
                "experiment-ledger: {}",
                crate::py::os_error(&e, std::path::Path::new(file))
            );
            1
        }
    }
}

fn pad(s: &str, width: usize) -> String {
    format!("{s:<width$}")
}

pub fn render(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let (mut total, mut kept) = (0, 0);
    for line in text.split('\n').filter(|l| !crate::py::strip(l).is_empty()) {
        let row = parse(line).ok_or_else(|| format!("not a JSON row: {line}"))?;
        let text_of = |key: &str| {
            row.get(key)
                .map(Json::shown)
                .ok_or_else(|| format!("a row has no {key}"))
        };
        let verdict = text_of("verdict")?;
        let revision: String = text_of("revision")?.chars().take(10).collect();
        let metrics = match row.get("metrics") {
            Some(Json::Object(fields)) => fields
                .iter()
                .map(|(k, v)| format!("{k}={}", v.shown()))
                .collect::<Vec<_>>()
                .join(" "),
            _ => return Err("a row has no metrics".to_string()),
        };
        total += 1;
        if verdict == "kept" {
            kept += 1;
        }
        let _ = writeln!(
            out,
            "{total:3} {} {} {metrics}  {}",
            pad(&verdict, 8),
            pad(&revision, 10),
            text_of("hypothesis")?
        );
    }
    let _ = writeln!(
        out,
        "{total} trials, {kept} kept, {} rejected or crashed",
        total - kept
    );
    Ok(out)
}

fn show(args: &[String]) -> i32 {
    let options = match options(args, " show", &["--file"]) {
        Ok(options) => options,
        Err(code) => return code,
    };
    let Some(file) = last(&options, "--file") else {
        return usage_error(" show", "the following arguments are required: --file");
    };
    match crate::py::read_text(std::path::Path::new(file)).and_then(|text| render(&text)) {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(e) => {
            eprintln!("experiment-ledger: {e}");
            1
        }
    }
}

pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("add") => add(&args[1..]),
        Some("show") => show(&args[1..]),
        Some(other) => usage_error(
            "",
            &format!("argument cmd: invalid choice: '{other}' (choose from 'add', 'show')"),
        ),
        None => usage_error("", "the following arguments are required: cmd"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_print_in_recorded_metric_order_and_count_rejected_trials() {
        let ledger = concat!(
            "{\"at\": \"2026-12-11T00:00:00+00:00\", \"hypothesis\": \"one connection\", \"revision\": \"abcdef0123456789\", \"command\": \"bench\", \"metrics\": {\"z_ms\": \"2\", \"a_ms\": \"1\"}, \"verdict\": \"kept\", \"note\": \"\"}\n",
            "\n",
            "{\"at\": \"2026-12-11T00:00:01+00:00\", \"hypothesis\": \"caf\\u00e9\", \"revision\": \"abc\", \"command\": \"bench\", \"metrics\": {\"p99\": \"1.0\"}, \"verdict\": \"crashed\", \"note\": \"\"}\n",
        );
        assert_eq!(
            render(ledger).unwrap(),
            "  1 kept     abcdef0123 z_ms=2 a_ms=1  one connection\n  2 crashed  abc        p99=1.0  café\n2 trials, 1 kept, 1 rejected or crashed\n"
        );
    }

    #[test]
    fn rows_are_written_as_python_json_writes_them() {
        assert_eq!(
            quote("a\"b\\c\nd\u{1}é😀"),
            "\"a\\\"b\\\\c\\nd\\u0001\\u00e9\\ud83d\\ude00\""
        );
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_798), (2026, 12, 11));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }
}
