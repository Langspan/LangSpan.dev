"""Summarize runs.jsonl: one line per task and arm, every run of a batch counted.

Usage: python3 -I summarize.py runs.jsonl [BATCH]  (default batch: main)
"""

import json
import statistics
import sys

batch = sys.argv[2] if len(sys.argv) > 2 else "main"
rows = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
rows = [r for r in rows if r.get("batch", "main") == batch]
TASKS = ["idle", "brief", "message", "check"]
ARMS = ["none", "skill", "mcp", "mcp_nosearch", "mcp_skill", "cli", "cli_skill"]
cells = {}
for r in rows:
    cells.setdefault((r["task"], r["arm"]), []).append(r)
print("| Task | Arm | Runs | Graded OK | Input tokens, median (min–max) | First call, median | API calls, median | Cost USD, median |")
print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
for (task, arm), rs in sorted(cells.items(), key=lambda c: (TASKS.index(c[0][0]), ARMS.index(c[0][1]))):
    tot = [r["input_tokens_total"] for r in rs]
    first = [r["input_tokens_first_call"] for r in rs if r["input_tokens_first_call"]]
    calls = [r["api_calls"] for r in rs]
    cost = [r["cost_usd"] or 0 for r in rs]
    ok = sum(1 for r in rs if r["graded_ok"])
    print(f"| {task} | {arm} | {len(rs)} | {ok} | {statistics.median(tot):,.0f} ({min(tot):,}–{max(tot):,}) "
          f"| {statistics.median(first):,.0f} | {statistics.median(calls):g} | {statistics.median(cost):.3f} |")
