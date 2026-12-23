# Candidate freeze and rehearsal, 6 December 2026

The owner froze trunk commit `11b90284f5c04d35a8a1e4bd522c0439857e7f8c` for both arms. This preparation started zero experiment slots. The campaign retains its full 20,000,000-token allowance.

## Candidate and harness

| Item | Frozen value or receipt |
| --- | --- |
| Candidate executable | LangSpan 0.53.0, SHA-256 `274801d353c2839b85ab1939bb109ab54375e3a8f7a2eac05525f276f0663a4f` |
| Local build | Clean candidate checkout, Rust 1.100.0, `heavy.sh cargo build --locked --bin langspan`, dev profile. The retained binary is `/Volumes/Data/claude-remote/lsd/tmp/crew1325-11b90284.B4xeBl/langspan`. |
| Candidate CI | Linux build, lint and six test shards, Workflows, TypeScript and frozen decisions passed. GitHub skipped macOS. [Workflow run](https://github.com/Langspan/LangSpan.dev/actions/runs/47723109381) and [job URLs](candidate-ci.json). |
| Linux test counts | The six shards reported 3,929 passes. Two tests in shard 6 passed on their second attempt. [Shard summaries and retry names](linux-shards.txt). |
| First amendment harness | `ef684462f29674e4e7036f8d33670740fba14bbe`, including the first amended protocol, evaluator and ledger. |
| Second amendment trial harness | `614553ef503dc0d937f1fa415a5642adefccc799`, the trunk commit introducing the margin test output. |
| Third amendment trial harness | Pending owner freeze of the landed split-account harness and designation of its ledger. Retain the earlier stopped ledgers with their recorded pins. |
| Host | Apple M6, 12 cores, 16 GiB, macOS 27.2.1 (26B131), Python 3.15.2, Git 2.56.0, Codex CLI 0.174.0. |
| Agent settings | `gpt-6.2-sol`, medium reasoning effort, default service tier. No agent call was made to resolve a provider revision. |
| Snapshot and arms | Shelf tree `df9313a6fc7ab90c8d72c1458c7f562fe2f79ac0`, local branch `target`, one lead and three workers. |

To reproduce the second amendment's harness pin from the fetched repository, run:

```sh
git log -1 --first-parent --format=%H --diff-filter=A origin/trunk -- docs/evidence/crew-1325/margin-tests.txt
```

Arm A installed no files or service. Arm B installed the Codex skill in `.codex/AGENTS.md`, SHA-256 `0c88df96fc1f00bbc4827f775e5a3df84226905ae75823b700ece3f3636d4664`. It added the LangSpan MCP entry in `.codex/config.toml` and seven hook events in `.codex/hooks.json`. Setup started a disposable coordinator with no login service. The receipts retain the exact installed text, commands, version, service and teardown. The setup and uninstall messages use `$TRIAL_HOME` for the generated home path. [Machine-readable pins](candidate.json), [native inventory](rehearsal-A.json), [installed inventory](rehearsal-B.json).

## First amendment validation

| Check | Observed result |
| --- | --- |
| Known terminal transcript | 154,441 inclusive input tokens, of which 135,168 were cached, plus 1,064 output. The meter returned 155,505 and a complete receipt. [Meter output](meter-terminal.json). |
| Known cumulative rollout | The final cumulative count was 107,898. The missing terminal event kept the receipt incomplete. [Meter output](meter-cumulative.json). |
| Isolation and reset | Both arms removed the participant checkout, host history and service state. The installed coordinator stopped accepting connections. The process probe checked open files and remaining processes using the disposable paths. A surviving child failed the reset control. [Test output](crew-tests.txt). |
| Ledger boundary | The ledger refused the second arm with 1,444,339 tokens left and 1,444,340 required. The exact-boundary control admitted it. [Budget refusal](crew-tests.txt). |
| Existing two-pair rehearsal | Four local stubs per slot, four first passes and four repairs. The temporary ledger charged 3,110,100 replayed tokens, leaving 16,889,900. Ten remaining pairs projected to 15,550,500. The checkpoint returned `continue` with no stop reasons. [Rehearsal output](rehearsal.txt). |
| Crew test suite | The unchanged baseline passed 23 tests. The amended contract failed against the old implementation, including a fixture name collision corrected before the passing run. The final suite passed 29 tests with zero skips. [Test-first output](test-first.txt) and [final output](crew-tests.txt). |

To reproduce, set `LANGSPAN_BENCH_LANGSPAN` to the retained binary and use the [rehearsal commands](https://github.com/Langspan/LangSpan.dev/blob/4b1d079d610f217f385fd79b6f4770cd82b95ff0/benchmarks/coordination/README.md#rehearse-without-agents). The harness left the tree on 23 December 2026, after #1325 closed as not planned; check out `4b1d079d` for it. Run the full crew suite with `python3 -B -m unittest discover -s benchmarks/coordination/crew1325 -v`.

## Second amendment validation

On 6 December 2026, the owner replaced the unmet provider-cap requirement with the local ledger's one-pair in-flight margin. The third amendment accepts Codex rollout receipts. Missing terminal usage keeps the slot visible and suspends admission. [Second amendment](PREREG.md#second-amendment-of-6-december-2026) and [third amendment](PREREG.md#third-amendment-of-6-december-2026).

Five of the 33 tests failed against the prior harness. All 33 passed with the amended ledger. Before the second arm, the ledger refused 2,888,679 remaining tokens and admitted exactly 2,888,680. After the first observed pair cost 7,000,000 tokens in a test, 13,000,000 remaining tokens could no longer admit the next pair. [Crew test output](margin-tests.txt).

In the two-pair rehearsal, ten remaining pairs plus the reserve required 17,105,550 tokens at the observed estimate of 1,555,050. The temporary ledger had 16,889,900 left. The checkpoint stopped enrollment and reported the shortfall reason. [Rehearsal projection and decision](margin-tests.txt).

## Third amendment validation

All 48 crew tests passed with the retained executable and zero model calls. Four complete rollout fixtures settled 431,592 tokens and admitted the next slot. An interrupted repair with no new lead receipt retained its 52-token first pass and marked the meter incomplete. A separate participant process returned a partial 107,898-token rollout and the operator kept admissions suspended. These tests used temporary ledgers. The [owner's access check](ISOLATION.md#prove-isolation-before-slot-1) still requires the installed Standard account.
