"""Reproduce the calendar ownership defect on the two trusted historical revisions."""
import datetime as dt
import json
from pathlib import Path
import re
import subprocess
import tempfile

BEFORE = "e683d54d798882c0067b699ce86946a657d138e4"
AFTER = "93681a159d502e69dcbe661c166d33251794e9ef"


def source(revision, name):
    return subprocess.check_output(["git", "show", f"{revision}:src/{name}.rs"], text=True)


def function(text, name):
    match = re.search(rf"^(?:pub )?fn {name}\(.*?^\}}", text, re.M | re.S)
    if not match:
        raise ValueError(f"historical function missing: {name}")
    return match.group()


def measure(rev, mutate, tmp, timestamps):
    today, reader = source(rev, "today"), source(rev, "git_trouble")
    owner = function(today, "civil_from_days")
    if mutate:
        owner = owner.replace("{", "{\n    let days = days + 1;", 1)
    parts = ["mod today {", function(today, "days_from_civil"), owner, "}"]
    parts.extend([re.search(r"^const DAY_S:.*?;", reader, re.M).group(),
                  function(reader, "week_start"), function(reader, "week_label"), function(reader, "day")])
    for name in ("civil_year", "days_from_civil"):
        if re.search(rf"^fn {name}\(", reader, re.M):
            parts.append(function(reader, name))
    parts.append("""
use std::io::{self, BufRead};
fn main() {
    for line in io::stdin().lock().lines() {
        let second: i64 = line.unwrap().parse().unwrap();
        println!("{} {}", day(second), week_label(week_start(second)));
    }
}
""")
    src, exe = tmp / "probe.rs", tmp / "probe"
    src.write_text("\n".join(parts))
    subprocess.run(["rustc", "--edition=2021", "-A", "dead_code", src, "-o", exe], check=True)
    proc = subprocess.run([exe], input="".join(f"{s}\n" for s in timestamps), text=True,
                          capture_output=True, check=True, timeout=30)
    return [line.split() for line in proc.stdout.splitlines()]


def main():
    epoch = dt.date(1970, 1, 1)
    start = (dt.date(1899, 12, 25) - epoch).days
    end = (dt.date(2101, 1, 7) - epoch).days
    seconds = [i * 86400 - 1 for i in range(start, end)]
    truth = []
    for s in seconds:
        day = epoch + dt.timedelta(days=s // 86400)
        year, week, _ = day.isocalendar()
        truth.append([str(day), f"{year}-W{week:02}"])
    with tempfile.TemporaryDirectory() as directory:
        for rev in (BEFORE, AFTER):
            original = measure(rev, False, Path(directory), seconds)
            mutated = measure(rev, True, Path(directory), seconds)
            if len(original) != len(truth) or len(mutated) != len(truth):
                raise ValueError("incomplete calendar result")
            changes = [sum(a[i] != b[i] for a, b in zip(original, mutated)) for i in range(2)]
            match = sum(a == b for a, b in zip(original, truth))
            satisfies = match == len(truth) and all(changes)
            print(json.dumps(dict(revision=rev, cases=len(truth), behavior_matches=match,
                                  day_changes=changes[0], week_changes=changes[1],
                                  shared_calendar_and_contract=bool(satisfies)), sort_keys=True))
            if match != len(truth) or bool(satisfies) != (rev == AFTER):
                raise ValueError("historical controls no longer discriminate")


if __name__ == "__main__":
    main()
