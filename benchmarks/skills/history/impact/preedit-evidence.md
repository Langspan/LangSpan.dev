# What the status producer’s source reveals before an edit

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

LangSpan 0.47.2 indexed an isolated archive of fb4a60ac using a fresh private daemon. The queries began with `Status` and `leases`, terms in the task and the original representation. No caller path, previous experiment result or replacement implementation entered the discovery queries. This is a retrospective application of the installed product to the original source. It does not establish which features existed at that commit or what an agent knew at that time.

| Operation | Observation |
|---|---|
| Index coverage | 107 of 107 recognized files current, zero partial files. |
| Symbol named Status | No definition returned. |
| References to Status | 50 sites across 17 files; truncated. The list included the CLI renderer, the hook fixture and the MCP integration test. |
| References to leases | 50 sites across 14 files; truncated. Both the hook and MCP test files were absent. |
| Detailed symbol query derived from the hook’s status lookup | The product found the lease_status helper at tests/hook.rs:103 and reported zero callers. |
| Independent lexical fallback | Whole-word leases occurred on 89 Rust source lines in 22 files. A separate search for dotted calls to the discovered helper found six test calls, including expiry and restart assertions. |

Reading the returned hook lookup reveals that the helper inspects a **particular admission ID**. Its callers distinguish an expired admission from an active one at lines 280–281 and check invalidation after restart at line 308. The MCP assertion at lines 617–620 checks one completed ID and a second active ID in the same observation. These are source-derived reasons to preserve the specificity of a check. The graph returns name matches and locations. It did not infer the invariants or prove all consumers were found. The selected cue mentions only the two source locations and the per-ID distinction. [Experimental cue](preedit-cue.txt) · [Machine-readable observations](preedit-graph.json)

The archive contained no historical session, intent, lease or verification evidence from a live coordinator. The study workspace reported zero sessions, intents, leases and check records before the control. Those counts describe the private study daemon. An empty study state cannot reconstruct historical coordination, concurrent edits, warnings, delivery, or behavioral changes. Later candidate failures, test mutations and the eventual fix were unavailable from this pre-edit run.

In a separate freshness control after discovery, the private daemon recorded a successful no-op check as current, then marked that same recorded tree stale after a one-newline producer edit. The check provides no behavioral verification. A consumer’s old passing receipt could not establish that the edited producer still satisfies its contract.

Reproduce from this repository using Git, tar, the installed LangSpan CLI and Python. Two isolated runs produced byte-identical JSON. The script retains public source paths, line numbers and normalized receipts. Its temporary checkout and daemon are discarded.

```sh
python3 -IB benchmarks/skills/history/impact/preedit_graph.py > /tmp/preedit-graph.json
cmp /tmp/preedit-graph.json benchmarks/skills/history/impact/preedit-graph.json
```
