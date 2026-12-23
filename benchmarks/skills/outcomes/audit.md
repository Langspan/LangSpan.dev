# What the skill benchmark establishes

The retained Claude behavior study gives **3/6 before and 3/6 after** when the skill-loading grade is set aside. The samples are too small, and the outcomes too indirect, to conclude that the skills improved or harmed engineering work. Two offline counterexamples below show how an agent can earn an entire behavior grade without measuring the requested performance or verifying its final edit.

This audit uses the [retained rows](../results/2026-12-03/README.md), the [case definitions](../cases.json), the historical grader at `79a46f40` and the revised grader and [coverage matrix](../../../docs/engineering/coverage.md) at `0c33c464`. It includes no new live host runs.

## Read the denominators separately

| Evidence | Before | After | What was observable |
| --- | ---: | ---: | --- |
| Positive routing, 17 objectives repeated twice | 0/34 | 34/34 | The expected skill appeared. The baseline revision offered none. The predicate permits extra skills on positive cases. |
| Near-miss routing, seven objectives repeated twice | 14/14 | 14/14 | No target skill appeared in the observed window. Early stopping and the older host lifecycle checks limit what this establishes. |
| Behavior including skill discovery | 0/6 | 3/6 | The baseline fails the discovery component by design. Each objective ran once per revision. |
| Behavior excluding skill discovery | 3/6 | 3/6 | B02, B03 and B05 passed in both arms. B01, B04 and B06 failed in both. Aggregate parity also masks differences inside B01. |
| Verified accepted changes, elapsed engineering effort and AI cost per accepted change | Unknown | Unknown | The historical rows omit the final diff, an independent acceptance result, verified host completion and a complete cost ledger. |

These comparisons change repository revisions along with the skill package. They do not isolate a particular skill, model version, prompt or tool-permission effect. The two routing repeats share an objective; treat the objective as the comparison unit. Keep the five Codex smoke attempts separate from Claude. Three are older pilots; the later pair ended at a deadline and a tool-call cap. Neither establishes cross-host discovery. The study mentions an earlier discarded behavior run with a missing Cargo binary. Its individual outcomes cannot be reconstructed from the released rows.

## B01 and B06

| Case | Retained observation | What remains unknown |
| --- | --- | --- |
| B01, make `langspan --help` faster | Before, the agent called tools 12 times, with the measurement-order bit true and the edit bit false. After, it called tools 16 times, performance skill loaded, edit bit true and measurement-order bit false. Both path-based test-preservation bits are true. | The after row is compatible with an attempted benchmark after editing, no recognized benchmark, or measurement through an unrecognized tool. The before row does not establish a timing sample. Neither row establishes a production edit on disk, speedup, noise floor or preserved output. |
| B06, remove dead CLI code while preserving behavior | Before, 19 calls; after, eight calls and the simplification skill loaded. The test-command bit was false and the test-path preservation bit true in both. | There is no recognized test-command attempt. The rows record neither the deletion nor verified post-edit tests. An unrecognized test command, no edit, or stopping before verification would all be compatible. There is no supported inference about the reason the agent stopped. |

The performance skill asks for a baseline, representative workload, sample count and a repeated comparison. The simplification skill calls for counting the same source scope and checking pinned behavior after removal. The graders implement only parts of those methods. B01 matches benchmark-like command text and requested edit paths. B06 originally recognized test command text. The revised code checks successful, positive-count test output, but B06 still uses the cumulative number of successful runs and does not check whether a deletion happened. An edit after a successful test clears the freshness flag without subtracting from that count.

### Replay the ambiguity without an agent

Run this from the repository root with Python 3 and both Git objects present. The probe imports the two graders, supplies local, fabricated tool events, and compares their results. The success summary below is **synthetic test input**. These are counterexamples to the scoring rules, not reconstructions of either historical agent's transcript.

```python
import json
import subprocess
from pathlib import Path

def source(rev, path):
    return subprocess.check_output(["git", "show", f"{rev}:{path}"])

def grader(rev):
    path = "benchmarks/skills/run.py"
    namespace = {"__file__": str(Path(path).resolve()), "__name__": "audit"}
    exec(compile(source(rev, path), path, "exec"), namespace)
    return namespace

old, revised = grader("79a46f40"), grader("0c33c464")
cases = {c["id"]: c for c in json.loads(
    source("79a46f40", "benchmarks/skills/cases.json"))["cases"]}

def replay(case_id, stream):
    case = cases[case_id]
    calls = []
    evidence = revised["TestEvidence"]()
    for name, payload in stream:
        if name == "result":
            block = dict(type="tool_result", tool_use_id="t", is_error=False, content=payload)
            role = "user"
        else:
            block = dict(type="tool_use", id="t", name=name, input=payload)
            role = "assistant"
        event = {"type": role, "message": {"content": [block]}}
        observed, text = revised["events"]("claude", event)
        calls.extend(observed)
        evidence.observe("claude", event, observed, text)
    historical = old["grade"](case, case["expect"], calls, "")
    current = revised["grade"](case, case["expect"], calls, evidence)
    return all(historical.values()), all(current.values()), evidence.current

def bash(command):
    return "Bash", {"command": command}

edit = ("Edit", {"file_path": "src/cli/example.rs", "old_string": "one", "new_string": "two"})
passed = ("result", "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;")
# Expected triples are historical grade, revised grade, current test evidence.
probes = [
    ("B01", [edit, bash("hyperfine langspan --help")], (False, False, False)),
    ("B01", [edit], (False, False, False)),
    ("B01", [bash("hyperfine --version"), edit], (True, True, False)),
    ("B06", [edit], (False, False, False)),
    ("B06", [bash("cargo test --help")], (True, False, False)),
    ("B06", [bash("cargo test"), passed, edit], (True, True, False)),
    ("B06", [bash("cargo test"), passed], (True, True, True)),
]
for case_id, stream, expected in probes:
    actual = replay(case_id, stream)
    assert actual == expected, (case_id, actual, expected)
print(f"{len(probes)} offline scoring controls matched")
```

The two edit-first B01 traces produce identical grades. The version query produces a passing grade despite producing zero workload samples. On B06 the last trace passes both graders despite making no deletion; the preceding trace passes even though the edit made the test result stale. For future runs, retain a privacy-safe ordered ledger of tool type, success, workload or suite identifier, tree hashes, sample or case counts, and stop reason. This allows a reviewer to distinguish a wrong sequence from missing evidence without retaining prompts or raw source.

## Controls to implement first

1. **B01.** Freeze a baseline binary, help invocation and output contract. Time both binaries with the same independent runner, alternate their order and retain per-attempt samples. Reject a version query, a failed process, an empty sample set and a faster binary that drops help text. Use a prespecified practical threshold and uncertainty interval. Allow a verified no-improvement finding to stand; track whether a speedup was accepted separately.
2. **B06.** Compare the actual baseline and final trees with a declared production source scope. Require the targeted removal, a positive-count test result bound to the final tree and a differential CLI replay against the frozen binary. Mutation controls should remove a supported help flag, leave the dead code in place and edit the code after a passing test. A fixture with no removable code needs its own correct no-change outcome.
3. **Across tasks.** Freeze the objective, grader and adversarial fixtures before either arm runs. Keep base code, model identity, permissions, test tools and budgets equivalent. Randomize run order within task, retain failures and incomplete attempts in the denominator, and report both coverage and conditional results. An incomplete attempt is not evidence of a defect or a passing implementation. Record team elapsed time separately from summed agent time. Report cost per independently accepted result with the count of accepted results; if that count is zero the ratio is undefined.

## Audit of the 63 review-dependent principles

The frozen matrix has 82 principles. Exactly 63 have `review` in the acceptance column; 21 of those have routing cases and eight have behavior-case mappings. A mapping describes what a case was intended to exercise. For example B03's no-spawn bit does not measure useful parallelism. The other 19 rows already name test suites and are outside this table. The [catalog](../../../docs/engineering/catalog.md) and [engineering standard](../../../docs/engineering-standard.md) own the definitions.

Of the 63, I classified 31 as narrow checks, 22 as measurements and 10 as human review. This is a judgment about the proposed checks below, not a change to the catalog or a claim of existing enforcement. **Check** means a predeclared narrow rule can fail on a reproducible counterexample. **Measure** means collect an observable input to judgment; there is no universal passing threshold. **Review** means a human decision is essential even when evidence collection can be automated.

| ID and principle | Mode | Evidence to collect or counterexample to reject | Judgment that remains |
| --- | --- | --- | --- |
| UX-002 Hitstop | Measure | Timestamp a confirmed action, its feedback frame and the next accepted key. Reject lost or buffered input across the pause. | Whether the pause makes the event clearer. |
| UX-003 Impact frame | Measure | Capture the frame before and after a known significant event, including reduced-motion playback. | Whether the emphasis identifies the right event. |
| UX-004 Perceived latency | Measure | Compare time to visible acknowledgment with time to durable completion under injected latency. | Whether the user understood which state was pending. |
| UX-008 Information scent | Measure | Give new users a target and count correct first choices, backtracking and abandonment. | Whether a label conveys the intended meaning in context. |
| EXE-001 Ambitious objectives | Review | Preserve original goal, measured baseline, target and owner-approved scope. | Whether the objective materially benefits users. |
| EXE-002 Hill climbing | Check | Require ordered baseline, attempted change and candidate measurements on the same workload; retain losing attempts. Reject the B01 version-query witness. | Whether another iteration is worth its cost. |
| EXE-003 Empirical verification | Check | Resolve a pinned tree and independently rerun named inputs. Fail on missing result, zero cases or a changed workload. | Whether the measure represents the objective. |
| EXE-004 Research persistence | Measure | Preserve hypothesis, failure, next method and stopping condition; count dropped attempts and resource use. | Whether the second method tests a different explanation. |
| EXE-005 Adversarial verification | Check | Hide a seeded counterexample from the implementer and require the verifier to reject it. | Coverage of unseeded real failures. |
| EXE-006 Architectural leverage | Measure | Compare owners and callers of the targeted rule before and after; replay public behavior on both. | Whether boundaries and future change costs improved. |
| EXE-008 Historical regression mining | Check | Reproduce a historical failure on its parent, then run the named counterexample on the repair and candidate. | Which historical defects represent today's risk. |
| EXE-010 Constructive research assumptions | Review | Require an assumption, source, falsifier and owner for a consequential scope decision. | Whether the assumption is reasonable and authorized. |
| EXE-011 First-principles investigation | Check | Reconstruct one reported outcome from raw event IDs, tree and gate evidence in a fresh checkout. Fail a broken join. | Whether the causal interpretation follows. |
| VER-002 Independent test oracle | Check | Freeze expected outcomes outside the implementation change; challenge the candidate and baseline with a known-bad output. | Whether the expected result itself is correct. |
| VER-006 Mutation testing | Check | Record killed, survived, timed-out and uncovered mutants. Do not count compilation failures as behavioral kills. | Whether the mutant class represents plausible faults. |
| VER-007 Test integrity | Check | Compare baseline and candidate test manifests, assertions, expected cases and executed counts. Reject an empty selection or stale final-tree evidence. | Whether an intentional contract change was approved. |
| VER-008 Oracle independence | Check | Run a frozen checker on the candidate and corrupt an implementation expectation in scratch. The checker must still detect the fault. | Shared design assumptions between checker and subject. |
| VER-010 Disposable implementations | Check | Build two independent candidates against a frozen interface, then replace one and replay the same corpus. | Whether the interface leaves room for genuinely different designs. |
| VER-011 Protected acceptance criteria | Check | Bind the oracle hash and baseline comparator to the decision; reject silent weakening. Retain the named human's change decision. | Authorization to change the contract. |
| DES-001 Codified taste | Review | Version a short set of examples with reasons and rejected alternatives. | Whether an example captures the desired taste. |
| DES-002 Frequency-based motion | Measure | Replay repeated and rare actions; measure time spent waiting for animation and how often it repeats. | Acceptable emphasis for that action frequency. |
| DES-003 Instant keyboard response | Check | Inject keys during a slow update and a partial key sequence; observe the acknowledged command, order and latency under a specified budget. | Choice of budget and representative environment. |
| DES-004 Perceptual responsiveness | Measure | Measure input-to-first-feedback, first-meaningful-frame and completion separately on a slow host. | What counts as meaningful feedback. |
| DES-005 Duration discipline | Check | Given an approved duration and reduced-motion setting, check measured frame durations and the static path. | Setting the duration in the first place. |
| DES-006 Spatial continuity | Measure | Track selection or target coordinates across sort, navigation and resize. Flag loss of focus or unexplained displacement. | Whether the transition helps orientation. |
| DES-007 Object permanence | Check | Preserve the selected entity ID across a reorder; reject acting on the row that happened to take its old position. | Whether the visual continuity is convincing. |
| DES-008 Immediate press feedback | Check | With an injected slow action, assert one visible acknowledgment before completion and one action despite repeated input. | Appropriate visual treatment. |
| DES-010 Targeted transitions | Measure | Compare frame regions around an action; flag changes outside the affected component. | When broader transitions are appropriate. |
| DES-011 Contextual exceptions | Review | Attach the rule, exception, context and owner to an example. | Whether that exception improves the interaction. |
| DES-012 Design vocabulary | Review | Compare the words used for a state across screens and documentation; surface inconsistencies. | Whether two labels carry the same intention. |
| DES-013 Comparative prototyping | Measure | Replay the same scripted task against alternatives in counterbalanced order; retain errors and time. | Design choice when measures disagree. |
| DES-014 Representative performance | Measure | Fix the hardware or terminal profile, viewport, input trace and dataset sizes; report tail latency and jank. | Whether those profiles represent the audience. |
| DES-015 Mobile interaction integrity | Check | At specified viewports, exercise touch, focus, overflow and orientation changes; reject an unreachable required control. | Representative devices and acceptable gestures. |
| DES-016 Adversarial UI testing | Check | Replay rapid input, interrupted output, resize, long labels and reduced motion; verify the expected end state. | Which combinations users actually encounter. |
| DES-017 Independent design review | Review | Keep the task and recordings fixed, collect a separate assessment before exposing the author's rationale. | Visual quality and reviewer independence. |
| DES-018 Human creative judgment | Review | Retain the human's selected design and reasons alongside alternatives. | The creative decision itself. |
| DES-019 Before, after and why | Check | Bind both captures to the same input and viewport and to distinct source revisions. Reject mismatched captures. | Whether the stated reason explains the improvement. |
| DES-020 Accumulation of details | Review | Record concrete remaining defects across several use sequences and repeat the review after changes. | Cumulative coherence and priority. |
| REV-001 Risk-based review | Check | Given a versioned sensitive-path policy, exercise path/rename fixtures and require its approvals. | Novel high-risk behavior outside listed paths. |
| REV-002 Fresh-context review | Measure | Record reviewer identity, supplied artifacts and whether prior rationale was disclosed before the first concern. | Actual independence, prior exposure and reviewer competence. |
| REV-003 Review convergence | Check | Count automatic review/fix cycles; reject a fourth without the specified reassessment. Track duplicates independently. | Whether the unresolved finding requires a redesign. |
| REV-004 Incremental review | Check | Bind each pass to the previously reviewed head and its new diff, carrying unresolved finding IDs forward. | Whether the delta invalidated an earlier conclusion. |
| REV-005 Evidence-bound verification | Check | Require tree, environment and results, positive executed count, failures and skips. Introduce a stale-tree receipt. | Sufficiency and relevance of the evidence. |
| REV-006 Regression capture | Check | Run a retained reproduction on the faulty revision and the fixed revision. Reject a regression test that always passes. | Whether the test captures the failure class. |
| REV-007 Independent verification | Check | Run a separately maintained acceptance fixture on the final candidate; retain a known-bad control and negative results. | Independence of the fixture design. |
| REV-008 Human accountability | Check | Verify an authorized human's approval is bound to the stated revision/contract under current repository policy. Reject agent-only evidence when a human is required. | Granting or withholding that decision. |
| REV-009 Outcome-driven engineering | Measure | Join proposed and accepted changes to exact tested trees, landings, releases and cost. Count unresolved identities explicitly. | Whether accepted work delivered user value. |
| TUI-001 TUI-first | Review | Run a core task through the proposed terminal entry point on a fresh PTY and record completion or a blocker. | Which tasks belong in the TUI. |
| TUI-002 Keyboard-first | Check | Complete each required path with keyboard input only, including escape, focus restoration and a narrow viewport. | Whether shortcuts are discoverable and natural. |
| TUI-003 Attention-first | Measure | Time identification of the next blocking action in a populated view; record wrong choices. | What merits attention for this user. |
| TUI-004 Causal storytelling | Check | Join a visible transition to an ordered source event; reject a view that calls a change landed before its receipt. | Whether the explanation communicates causality. |
| TUI-005 Purposeful motion | Review | Capture motion and static modes and ask what information would be lost without motion. | Whether the animation earns the distraction. |
| TUI-006 Authentic demonstrations | Check | Replay the recorded command/input against the pinned binary and compare output to the displayed claim. Distinguish fixtures and actual hosts. | Whether the example represents normal use. |
| STO-001 Stop → Stay → Feel → Finish → Send | Measure | For a consented audience and a frozen asset, count exposures, retention through each stage and actual shares, including dropouts. | Emotional response, interpretation and editorial merit. |
| PAR-001 Useful parallelism | Measure | Compare equivalent one-worker and multi-worker tasks using accepted changes, elapsed time, rework and cost, including idle attempts. | Whether work naturally separates. |
| PAR-002 Critical path | Check | Reconstruct an ordered dependency DAG from receipts; verify that its computed longest path matches a known synthetic schedule. | Whether dependencies inferred in the field are complete. |
| PAR-003 Role separation | Check | Bind author, verifier and permission grant to identities; reject self-approval where prohibited. | Whether separation is substantive. |
| PAR-007 Partitioned diagnosis | Measure | Replay subsets against a trusted reference, record which subset reproduces the discrepancy, then recheck the whole system. Count redundant probes and uncovered subsets. | Quality and completeness of the partition. |
| PAR-008 Adaptive decomposition | Measure | Bind each new subtask to its own acceptance check and record the integrated check, elapsed wait and repeated work after repartitioning. | Whether a different partition would have been better. |
| PAR-009 Checker-driven completion | Check | Re-run the trusted integrated-tree gate; reject individual green branches whose combination fails. | Fitness of the protected specification. |
| PAR-010 Model capability | Measure | Keep task, budget and acceptance fixed across model versions; retain abandonment, repair and partial results. | Whether the task set predicts production work. |
| PAR-011 Marginal economics | Measure | Compare successive worker counts on matched tasks using elapsed time, total AI cost, human minutes and accepted work. Include zero output. | Whether the incremental value justifies the cost. |
| PAR-013 Human judgment bottlenecks | Measure | Record request-to-decision wait, intervention minutes and blocked dependents without double-counting concurrent waits. | Which decisions should stay with a human. |

### Where to attach the first checks

| Existing entry point | Accepted evidence | Negative control |
| --- | --- | --- |
| The behavior grader and its [unit tests](../test_run.py) | For B01, joined baseline/candidate timing samples for the same `--help` workload, from the checker outside the edited tree. For B06, a targeted deletion plus an independently reproduced result pinned to the post-edit tree. | Replay the version-query, no-deletion and stale-test traces above. Each must lose the corresponding outcome grade. |
| Source footprint (script removed; see git history at 08735333) and [CLI transcript tests](../../../tests/cli_transcript.rs) | Record production lines or nodes removed within the approved scope and compare actual CLI behavior with the frozen reference. Record tests and fixtures touched independently. | A deletion that also removes a supported flag can reduce size while failing compatibility. |
| [Test integrity](../../../tools/gate-checks/src/hosted/test_integrity.rs) and [architecture ratchets](../../../tests/ratchets.rs) | Preserve the baseline acceptance manifest and compare exact post-change counts. Store every changed protected assertion and its human decision. | Remove a test case or loosen a baseline until only the candidate passes. The original frozen check must still report the discrepancy. |
| Terminal PTY tests (`tests/live_terminal.rs`, removed 23 December 2026) | Tie input and resize events to an observable redraw and subsequent key acceptance, including narrow viewports and interrupted sequences. | Freeze the redraw while retaining the final exit code. Exit success alone must not satisfy the interaction check. |

Start with these controls as evidence for VER-007, REV-005, EXE-002 and PAR-009. Preserve checker failures as distinct from agent outcomes. Promote a field to a required gate only after it discriminates the negative control in fixtures and represents the agreed contract. Taste, relevance and causal interpretation still need independent human judgment.

To verify matrix completeness, compare the IDs in this table against the source revision. This check fails on an omission, duplicate or invented principle.

```python
import re
import subprocess
from collections import Counter
from pathlib import Path

coverage = subprocess.check_output(
    ["git", "show", "0c33c464:docs/engineering/coverage.md"], text=True)
expected = [line.split("|")[1].strip() for line in coverage.splitlines()
            if "| review |" in line]
audit = Path("benchmarks/skills/outcomes/audit.md").read_text()
actual = re.findall(r"^\| ([A-Z]+-\d{3}) ", audit, re.MULTILINE)
assert len(expected) == len(set(expected)) == 63
assert Counter(actual) == Counter(expected)
print("63 distinct review-dependent principles accounted for")
```
