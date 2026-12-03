# Independent check of the semantic audit

The first pass examined the matrix at `f9dcc748` against the v0.2 living collection, the supplied review-video transcript, and repository files at `54cc8c8d`. The check considered a counterexample for each kind of claim: a missing ID, a reversed denominator, a documented method without a matching exercise, an exercise that measured another behavior, and a judgment that requires a person.

## Counterexamples and resulting corrections

| Claim challenged | What an independent reader can establish |
| --- | --- |
| Every principle is individually accounted for | The original pair of matrices had 80 directly indexable rows. STO-001 appeared inside a differently headed row; EXE-011 lacked its own row. There are now 82 unique principle rows across the two matrices. EXE-011 comes from repository practice. STO-001 comes from five named narrative stages in prose. Neither is an additional numbered row in the living Page's principle tables. |
| Every source quantity is already preserved | The compiler example reversed the direction of the real-request comparison in one operative skill. The review video's ~2,500 to >30,000 **changes/day** describes a broader repo and different dates than its change in merged Claude Code PRs. The 600-line/40-read opener is an illustration. The narrated >50-round case is an observation about a single PR. The matrix now preserves these distinctions; none is a measured adoption result here. |
| A native regression test establishes instant Escape | The retained Rust PTY test sends a partial multibyte key, resizes, observes `Lanes`, completes the key and checks terminal hangup. This establishes progress through a partial key and resize, and exit on hangup. It does not time Escape dismissal or measure where keyboard focus lands afterwards. The matrix now identifies the missing observation. [Test](../../tests/live_terminal.rs) · [PTY driver](../../tests/live_terminal/hangup.py) |
| A 30 fps capture establishes target-device responsiveness | Device rendering and capture sampling are different rates. A 30 fps recording cannot resolve a 10 ms input-to-frame claim. Inspect the device workload and renderer separately, and retain the input timestamp, capture rate, display rate if known, and next accepted input. The source's 150 ms transition sample at 40 ms and ~11% vs ~80% progress is a reported example, not a measurement on the LangSpan TUI. |
| All protected changes require a second GitHub identity today | The sole owner can approve intentional contract changes now. Requiring an independent, separately authorized reviewer with server enforcement is deferred. Reading the live rule and checking the accepted exact tree answer different questions. [Owner decision](https://github.com/Langspan/LangSpan.dev/issues/1118) |
| Every playbook graded F has demonstrated agent efficacy | All 13 named Page playbooks have an audit row. The local test-integrity skill provides additional implementation guidance. A route, a procedure, a retained negative control, a native host run, and a representative human result are distinct observations. For example, the 48 engineering pilot cells all passed the same task oracle across all four conditions. They cannot distinguish a quality advantage even though baseline-before-edit conduct differed. [Pilot results](../../benchmarks/skills/outcomes/results/2026-12-03/README.md) |
| The teaching matrix has a single grade for production UI quality | The operational rule for targeted web transitions is auditable. Whether the accepted composition looks appropriate, whether first-time users infer a path without hints, and whether human reviewers prefer the same-data variant remain open until people perform the tasks. A documented frequency model, simulated long label, or technically correct animation cannot settle them. |

The owner-supplied review narrative also contrasts a kernel reviewer finding a race with a team operating without pull requests. These anecdotes illustrate correlated reviewer weaknesses and different organizational controls. Neither supports eliminating local review. Checking user intent, sensitive or precedent-setting changes, architectural quality, adequacy of evidence, and accountability remain human judgments. A reviewer should state which failure the observed check could miss. No general gain in delivery quality follows from the adoption of a named source method.

## Reproduce the inventory

From the repository root, run the following with the December 3 canonical Page Markdown as its argument. The expected digest identifies the UTF-8 Markdown returned by the Page connector, after normalizing the optional final line feed. The assertions compare sets of table-row identifiers, independent of the catalog generator. They will fail if a catalog ID is silently omitted, replaced, or repeated in these matrices. Semantic judgments still require reading the examples above.

```sh
python3 -IB - /path/to/canonical-page.md <<'PY'
from collections import Counter
import hashlib
from pathlib import Path
import re
import sys

page = Path(sys.argv[1]).read_bytes()
assert hashlib.sha256(page.removesuffix(b"\n")).hexdigest() == "f54e6c87d26f3eb1f3ba97bed82da0a96368e9a21d79c0bbcbbecf31adaf2df7"
folder = Path("docs/engineering")
main = (folder / "semantic-audit.md").read_text()
methods = (folder / "audit-methods.md").read_text()
pattern = r"^\|\s*((?:DES|EXE|VER|PAR|TUI|SYS|REV|UX|STO)-\d{3})\b"

def rows(text):
    return re.findall(pattern, text, flags=re.MULTILINE)

catalog = rows((folder / "catalog.md").read_text())
coverage = rows((folder / "coverage.md").read_text())
audited = rows(main) + rows(methods)
assert len(set(catalog)) == 82
assert Counter(catalog) == Counter(coverage) == Counter(audited)
assert all(n == 1 for n in Counter(audited).values())
page_rows = set(rows(page.decode()))
assert len(page_rows) == 80
assert set(catalog) - page_rows == {"EXE-011", "STO-001"}
source_books = set(re.findall(r"^### (PB-[A-Z]+)\b", page.decode(), re.MULTILINE))
audit_books = re.findall(r"^\| (PB-[A-Z]+)\b", main, re.MULTILINE)
assert len(source_books) == len(audit_books) == 13 and set(audit_books) == source_books
print("82 distinct catalog and coverage rows, 82 distinct audit rows, 13 source playbooks")
PY
python3 -IB scripts/knowledge-check.py --check .
```

Both checks were executed during the review. These are structural completeness checks. They cannot verify an unavailable primary source, prove an external study causal, grade aesthetic preference, establish who actually read a diff, or prove behavior beyond the tested schedules. The 91-term design vocabulary is reported as a resource with only some definitions supplied. SRC-007 still lacks retrievable content; the audit cannot grade its unknown concepts.

The interface-hold model was also executed on the audited checkout. The single Rust test reported 56,216 states checked to depth three, with 1,312 distinct states below that depth. It checked the admission invariant over three sessions, two workspaces and three files in this model. Scheduler fairness and unbounded progress remain outside that result. To recover the state counts, pass `-- --nocapture` to `cargo test --locked -p langspan-core --test interface_hold_model`.

For context consumption, the shared entry files retained exactly 4,876 bytes (`AGENTS.md`) and 790 bytes (`CLAUDE.md`) from the baseline. The initial inline additions brought the concurrency and scaling playbooks together to 9,444 bytes; moving their worked examples to on-demand references reduced that to 8,266 bytes (baseline 7,814). These are UTF-8 source bytes. Actual loaded tokens depend on the host, task and references selected.
