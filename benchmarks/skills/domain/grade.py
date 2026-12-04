"""Replay the retained, reviewed Rust answers against the controller's committed oracle."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent
DRIVER = """
mod candidate;
fn main() {
    use std::io::{self, BufRead};
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let words: Vec<_> = line.split_whitespace().collect();
        let answer = candidate::window(words[0].parse().unwrap(), words[1].parse().unwrap(),
            words[2].parse().unwrap(), match words[3] {
                "-" => None, value => Some(value.parse().unwrap()),
            });
        match answer {
            Some((start, finish)) => println!("[{start},{finish}]"),
            None => println!("null"),
        }
    }
}
"""


def evaluate(candidate, windows):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        shutil.copyfile(candidate, root / "candidate.rs")
        (root / "main.rs").write_text(DRIVER)
        subprocess.run(["rustc", "--edition=2024", "-F", "unsafe_code", root / "main.rs", "-o", root / "run"],
                       cwd=ROOT, check=True, timeout=30)
        inputs = "".join(f"{now} {ran} {age} {'-' if anchor is None else anchor}\n"
                         for now, ran, age, anchor, _ in windows)
        result = subprocess.run([root / "run"], input=inputs, text=True, capture_output=True,
                                cwd=root, check=True, timeout=5)
    observed = [json.loads(line) for line in result.stdout.splitlines()]
    if len(observed) != len(windows):
        raise ValueError("expected exactly one output per input")
    return dict(candidate=candidate.name, sha256=hashlib.sha256(candidate.read_bytes()).hexdigest(),
                executed=len(windows), mismatches=[i for i, (row, value) in
                                                  enumerate(zip(windows, observed)) if row[-1] != value])


if __name__ == "__main__":
    data = (ROOT / "oracle.json").read_bytes()
    if hashlib.sha256(data).hexdigest() != (ROOT / "oracle.sha256").read_text().strip():
        raise ValueError("oracle differs from the pre-enrollment commitment")
    windows = json.loads(data)["windows"]
    for participant in ["A", "B"]:
        print(json.dumps(evaluate(ROOT / f"{participant}.rs", windows), sort_keys=True))
