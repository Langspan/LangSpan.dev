use super::common::{Outcome, has_embedded_line_break};
use crate::lex::{self, block_end, matching_brace, strip};
use crate::py::{self, char_before, finds, finds_where, is_word, read_text, repr, write_text};
use crate::re;
use crate::source::Source;
use std::collections::{BTreeMap, HashSet};

pub const REGISTRIES: &str = "scripts/ratchets/registries.tsv";
const METRICS: [&str; 5] = [
    "mcp_tool_names",
    "host_literals",
    "vendor_match_arms",
    "role_and_allow_rows",
    "non_blank_lines",
];

fn label(metric: &str) -> &'static str {
    match metric {
        "mcp_tool_names" => "`\"langspan_` MCP tool name occurrences",
        "host_literals" => "production `Host {` struct literals",
        "vendor_match_arms" => "`Vendor` match-arm occurrences",
        "role_and_allow_rows" => "`role` and `allow` rows",
        _ => "non-blank lines",
    }
}

fn host_literals(text: &str) -> usize {
    let clean = Source::new(text).text;
    let open = re!(r"Host\s*\{");
    finds_where(open, &clean, 0, |c| {
        !char_before(&clean, c.get(0).map_or(0, |m| m.start())).is_some_and(is_word)
    })
    .iter()
    .filter(|m| {
        let before = py::strip_end(&clean[..m.get(0).map_or(0, |x| x.start())]);
        let word = re!(r"\b(\w+)\z").captures(before).map(|c| c[1].to_string());
        !word.is_some_and(|w| ["struct", "impl", "for"].contains(&w.as_str()))
    })
    .count()
}

fn match_keyword(body: &str) -> Vec<usize> {
    finds_where(re!(r"\bmatch\b"), body, 0, |c| {
        let at = c.get(0).map_or(0, |m| m.start());
        let before = &body[..at];
        !(before.ends_with('.') || before.ends_with("::") || before.ends_with('#'))
    })
    .iter()
    .map(|m| m.get(0).map_or(0, |x| x.end()))
    .collect()
}

fn vendor_match_arms(text: &str) -> usize {
    let clean = strip(text, lex::PLAIN);
    let mut total = 0;
    let variant = re!(r"\b(?:Vendor|Self)\s*::\s*[A-Z]\w*\b");
    for imp in finds(re!(r"\bimpl\s+Vendor\s*\{"), &clean, 0) {
        let open = imp.get(0).map_or(0, |m| m.end()) - 1;
        let body = &clean[open..matching_brace(clean.as_bytes(), open)];
        let b = body.as_bytes();
        for after in match_keyword(body) {
            let Some(brace) = block_end(b, after) else {
                continue;
            };
            if b[brace] != b'{' {
                continue;
            }
            let end = matching_brace(b, brace);
            let (mut i, mut arm, mut depth, mut rhs, mut rhs_block) =
                (brace + 1, brace + 1, 0i64, false, false);
            while i < end {
                let c = b[i];
                if b"([{".contains(&c) {
                    if depth == 0 && rhs && c == b'{' && py::strip(&body[arm..i]).is_empty() {
                        rhs_block = true;
                    }
                    depth += 1;
                } else if b")]}".contains(&c) {
                    depth -= 1;
                    if depth == 0 && rhs && rhs_block && c == b'}' {
                        (rhs, rhs_block, arm) = (false, false, i + 1);
                    }
                } else if depth == 0 && !rhs && b[i..].starts_with(b"=>") {
                    total += finds(variant, &body[arm..i], 0).len();
                    (rhs, rhs_block, arm) = (true, false, i + 2);
                    i += 1;
                } else if depth == 0 && c == b',' {
                    (rhs, rhs_block, arm) = (false, false, i + 1);
                }
                i += 1;
            }
        }
    }
    total
}

fn count(metric: &str, text: &str) -> Result<usize, String> {
    Ok(match metric {
        "mcp_tool_names" => text.matches("\"langspan_").count(),
        "host_literals" => host_literals(text),
        "vendor_match_arms" => vendor_match_arms(text),
        "role_and_allow_rows" => text
            .split('\n')
            .filter(|line| {
                let row = py::words(line);
                !row.is_empty()
                    && !row[0].starts_with('#')
                    && (row[0] == "role" || row[0] == "allow")
            })
            .count(),
        _ => py::splitlines(text)
            .iter()
            .filter(|l| !py::strip(l).is_empty())
            .count(),
    })
}

fn bad_row(line_number: usize, line: &str) -> String {
    format!(
        "{REGISTRIES}:{line_number}: expected `PATH\\tMETRIC\\tN`, tab-separated (use tabs, not spaces) with metric in ({}); got {}",
        METRICS.join(", "),
        repr(py::strip_end(line))
    )
}

type Row = (String, String, i64);

fn load_caps(root: &str) -> Result<Option<Vec<Row>>, String> {
    let full = py::join(root, REGISTRIES);
    if !full.exists() {
        return Ok(None);
    }
    let (mut rows, mut seen) = (Vec::new(), HashSet::new());
    for (number, line) in read_text(&full)?.split_inclusive('\n').enumerate() {
        let stripped = py::strip(line);
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        let body = line.strip_suffix('\n').unwrap_or(line);
        let fields: Vec<&str> = body.split('\t').collect();
        let at = format!("{REGISTRIES}:{}", number + 1);
        if fields.len() != 3
            || !METRICS.contains(&fields[1])
            || !py::is_digits(fields[2])
            || has_embedded_line_break(body)
        {
            return Err(bad_row(number + 1, line));
        }
        let key = (fields[0].to_string(), fields[1].to_string());
        if !seen.insert(key) {
            return Err(format!(
                "{at}: duplicate registry row {} {}",
                repr(fields[0]),
                repr(fields[1])
            ));
        }
        rows.push((
            fields[0].to_string(),
            fields[1].to_string(),
            fields[2].parse().unwrap_or(0),
        ));
    }
    Ok(Some(rows))
}

fn actual(root: &str, path: &str, metric: &str) -> Result<Option<i64>, String> {
    let full = py::join(root, path);
    if !full.is_file() {
        return Ok(None);
    }
    Ok(Some(count(metric, &read_text(&full)?)? as i64))
}

pub fn check(root: &str) -> Outcome {
    let Some(rows) = load_caps(root)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for (path, metric, cap) in rows {
        let Some(actual) = actual(root, &path, &metric)? else {
            failures.push(format!(
                "{REGISTRIES}: watched file {path} is missing (metric {metric}, ceiling {cap}); restore {path} or update {REGISTRIES}"
            ));
            continue;
        };
        let what = label(&metric);
        if actual > cap {
            failures.push(format!(
                "{path}: {actual} {what}, ceiling {cap}; put the new item in its own file/module instead of growing this catch-all registry"
            ));
        } else if actual < cap {
            improvements.push(format!(
                "{path}: {actual} {what}, ceiling {cap}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {REGISTRIES}`"
            ));
        }
    }
    Ok((failures, improvements))
}

fn rewrite_table(text: &str, counts: &BTreeMap<(String, String), i64>) -> Result<String, String> {
    let mut lines = Vec::new();
    for (number, line) in text.split('\n').enumerate() {
        let stripped = py::strip(line);
        if stripped.is_empty() || stripped.starts_with('#') {
            lines.push(line.to_string());
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [path, metric, cap] = fields[..] else {
            return Err(bad_row(number + 1, line));
        };
        if !METRICS.contains(&metric) || !py::is_digits(cap) || has_embedded_line_break(line) {
            return Err(bad_row(number + 1, line));
        }
        let n = counts
            .get(&(path.to_string(), metric.to_string()))
            .copied()
            .unwrap_or(0);
        lines.push(format!("{path}\t{metric}\t{n}"));
    }
    Ok(lines.join("\n"))
}

pub fn tighten(root: &str) -> Result<(), String> {
    let Some(rows) = load_caps(root)? else {
        return Err(format!("{REGISTRIES}: file not found"));
    };
    let mut counts = BTreeMap::new();
    for (path, metric, cap) in rows {
        let Some(actual) = actual(root, &path, &metric)? else {
            return Err(format!(
                "{REGISTRIES}: watched file {path} is missing; cannot tighten"
            ));
        };
        counts.insert((path, metric), cap.min(actual));
    }
    let table = py::join(root, REGISTRIES);
    let text = read_text(&table)?;
    let out = rewrite_table(&text, &counts)?;
    write_text(&table, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_table_rejects_malformed_rows_with_file_line_shape_and_tab_hint() {
        let err =
            rewrite_table("# header\nsrc/mcp.rs mcp_tool_names 2\n", &BTreeMap::new()).unwrap_err();
        assert_eq!(
            err,
            "scripts/ratchets/registries.tsv:2: expected `PATH\\tMETRIC\\tN`, tab-separated (use tabs, not spaces) with metric in (mcp_tool_names, host_literals, vendor_match_arms, role_and_allow_rows, non_blank_lines); got 'src/mcp.rs mcp_tool_names 2'"
        );
        let extra =
            rewrite_table("src/mcp.rs\tmcp_tool_names\t2\textra\n", &BTreeMap::new()).unwrap_err();
        assert_eq!(
            extra,
            "scripts/ratchets/registries.tsv:1: expected `PATH\\tMETRIC\\tN`, tab-separated (use tabs, not spaces) with metric in (mcp_tool_names, host_literals, vendor_match_arms, role_and_allow_rows, non_blank_lines); got 'src/mcp.rs\\tmcp_tool_names\\t2\\textra'"
        );
    }
}
