mod cmd;
mod content;
mod hosted;
mod lex;
mod nextest;
mod paths;
mod py;
mod pylex;
mod ratchets;
mod rules;
mod source;
mod tables;
mod ws;

const USAGE: &str = "usage: gate-checks (ratchets ARGS... | content ARGS... | comment-lines FILE... | tier1 | land-target | gen-docs ARGS... | claims | knowledge-check ARGS... | model-refs | skill-size | fixed-sleeps DIR | stray-followers ARGS... | test-budgets DIR... | test-deadlines ARGS... | advisory-ignores ARGS... | wire-fields ARGS... | doc-read-set ARGS... | experiment-ledger ARGS... | github-drift ARGS... | coverage-report ARGS... | pr-title ARGS... | incident-guard)";

fn comment_lines(files: &[String]) -> i32 {
    let mut out = String::new();
    for path in files {
        let listed = py::read_text(std::path::Path::new(path))
            .and_then(|text| rules::comments::comment_lines(path, &text));
        match listed {
            Ok(lines) => {
                for (line, kind) in lines {
                    out.push_str(&format!("{path}:{line}:{kind}\n"));
                }
            }
            Err(e) => out.push_str(&format!("{path}: error: {e}\n")),
        }
    }
    print!("{out}");
    0
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match argv.first().map(String::as_str) {
        Some(name) if let Some(run) = hosted::find(name) => run(&argv[1..]),
        Some("ratchets") => ratchets::main(&argv),
        Some("content") => content::main(&argv),
        Some("comment-lines") => comment_lines(&argv[1..]),
        Some(name) if let Some(run) = cmd::find(name) => run(&argv[1..]),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}
