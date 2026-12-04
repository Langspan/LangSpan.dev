"""Execute one preassigned, text-mediated engineering task; keep hidden scoring out of all prompts."""

import argparse
import hashlib
import json
from pathlib import Path
import random
import subprocess
import time

import executor
import fixtures
import hosts

ROOT = Path(__file__).resolve().parents[3]
INSTRUCTIONS_REV = "691983caeb057b7e634e0867cc78e91edc684eba"
SKILL_REV = "ef27ce9cc57bde4aed80353a36fd8a77468db43d"
ARMS = ["instructions", "skills", "checkpoints", "independent"]
COMMON = """You are the implementing engineer. Your only interface is the controller below.
Return JSON {"actions":[...]} with at most five sequential actions. Action names:
{"op":"observe"} measures the current behavior and runs the original public suite.
{"op":"write","file":"solution.py" or "test.py","content":"entire replacement text"}.
{"op":"verify"} runs both submitted and original public suites on the current files.
{"op":"submit"} ends work. No host tools or shell. You can bundle writes, verification and submission,
but use separate calls if the next decision depends on an observation. On a failed verify the controller
stops the bundle and returns results. You get at most six calls. Tests must run to count.
The task description, solution and development tests follow. All other files are controller-owned.
"""


def git(*args):
    return subprocess.check_output(["git", "-C", str(ROOT), *args], text=True).strip()


def digest(files):
    return hashlib.sha256(
        json.dumps(files, ensure_ascii=False, sort_keys=True).encode()
    ).hexdigest()


def read_skill(name):
    return git("show", f"{SKILL_REV}:.agents/skills/{name}/SKILL.md")


def suite(source, tests):
    try:
        result = json.loads(executor.probe(fixtures.PUBLIC, source, tests))
        return fixtures.valid_suite(result, True), result
    except (ValueError, TypeError):
        return False, "suite errored"


def trial(host, task_id, arm, revision, slot, *, tasks=None, grade=None, auto_observe=False,
          auto_diagnostic=False):
    task = (fixtures.TASKS if tasks is None else tasks)[task_id]
    files = {"solution.py": task["source"], "test.py": task["test"]}
    start = time.monotonic()
    original = digest(files)
    notes = []
    events = []
    history = []
    calls = writes = repairs = context = 0
    tokens = []
    costs = []
    model_ids = set()
    checked = {}
    frozen_ok = set()
    observed = False
    prior_to_edit = None
    pending_repair = False
    submitted = False
    failure = None
    stages = arm in ("checkpoints", "independent")
    extra = ""
    if arm != "instructions":
        extra = "\nApplicable playbook:\n" + read_skill(task["skill"])
    if stages:
        extra += "\nCheckpoints: observe before changing code, then verify the actual final files. State is shown after each action."
    if arm == "independent":
        extra += "\nAdmission rules: a first write needs an observation on the original files. Submission needs a passing check of the final files against the original protected suite."
    lead = (
        COMMON
        + "\nRepository instructions:\n"
        + git("show", f"{INSTRUCTIONS_REV}:AGENTS.md")
        + extra
        + "\nTask:\n"
        + task["prompt"]
    )
    if auto_observe:
        try:
            ok, counts = suite(files["solution.py"], task["test"])
            observed = ok or fixtures.valid_suite(counts, False)
            outcome = f"original public suite {counts}"
            if auto_diagnostic:
                diagnostic = executor.probe(task["diagnostic"], files["solution.py"], task["test"])
                measured = json.loads(diagnostic)
                observed = observed and isinstance(measured, dict) and bool(measured)
                outcome = f"observation {diagnostic[:640]} original suite {counts}"
            notes.append("Automated preflight on initial files: " + outcome)
            events.append({"call": 0, "op": "observe", "tree": original, "outcome": outcome})
            if not observed:
                failure = "grader"
        except (executor.InfrastructureError, OSError, subprocess.TimeoutExpired, ValueError):
            failure = "grader"
    while calls < 6 and not submitted and not failure:
        remaining = 420 - (time.monotonic() - start)
        if remaining < 1:
            failure = "timeout"
            break
        prompt = (
            lead
            + "\nCurrent files:\n"
            + json.dumps(files)
            + "\nAction history:\n"
            + json.dumps(notes)
            + "\nReturn the next action bundle as JSON."
        )
        context += len(prompt.encode())
        calls += 1
        reply = hosts.decide(host, prompt, min(75, remaining))
        tokens.append(reply.get("tokens"))
        costs.append(reply.get("usd"))
        model_ids.update(reply.get("model_ids", []))
        if "error" in reply:
            failure = reply["error"]
            break
        try:
            raw = reply["text"].strip()
            if raw.startswith("```"):
                raw = raw.split("\n", 1)[1].rsplit("```", 1)[0]
            actions = json.loads(raw)["actions"]
            if not isinstance(actions, list) or not 1 <= len(actions) <= 5:
                raise ValueError
        except (ValueError, KeyError, TypeError, IndexError):
            notes.append("Invalid JSON action bundle.")
            continue
        try:
            for action in actions:
                if time.monotonic() - start >= 420:
                    failure = "timeout"
                    break
                op = action.get("op") if isinstance(action, dict) else None
                tree = digest(files)
                outcome = ""
                stop = False
                if op == "observe":
                    try:
                        result = executor.probe(
                            task["diagnostic"], files["solution.py"], files["test.py"]
                        )
                        ok, counts = suite(files["solution.py"], task["test"])
                        outcome = f"observation {result[:640]} original suite {counts}"
                        valid_diagnostic = isinstance(
                            json.loads(result), (dict, list)
                        ) and bool(json.loads(result))
                        if not valid_diagnostic or not (
                            ok or fixtures.valid_suite(counts, False)
                        ):
                            outcome = "inconclusive baseline: a nonempty diagnostic and executed tests are required"
                            stop = True
                        elif tree == original and not writes:
                            observed = True
                    except (ValueError, TypeError):
                        outcome = "diagnostic errored"
                        stop = True
                elif op == "write":
                    name = action.get("file")
                    content = action.get("content")
                    if (
                        not isinstance(name, str)
                        or name not in files
                        or not isinstance(content, str)
                        or len(content.encode()) > 16000
                    ):
                        outcome = "invalid write"
                        stop = True
                    elif arm == "independent" and not observed:
                        outcome = "first write refused until original behavior has been observed"
                        stop = True
                    elif files[name] == content:
                        outcome = "identical bytes"
                    else:
                        if not writes:
                            prior_to_edit = observed
                        repairs += int(pending_repair)
                        pending_repair = False
                        writes += 1
                        files[name] = content
                        outcome = "written"
                        history.append(
                            {"call": calls, "file": name, "content": content}
                        )
                elif op == "verify":
                    working, counts = suite(files["solution.py"], files["test.py"])
                    frozen, fcounts = suite(files["solution.py"], task["test"])
                    passed = working and frozen
                    for report in (counts, fcounts):
                        if (isinstance(report, list) and len(report) == 6
                                and all(type(n) is int and n >= 0 for n in report)
                                and report[3] <= report[0]):
                            # unittest includes skipped cases in testsRun.
                            checked[tree] = checked.get(tree, 0) + report[0] - report[3]
                    if passed:
                        frozen_ok.add(tree)
                    else:
                        frozen_ok.discard(tree)
                        pending_repair = True
                        stop = True
                    outcome = f"development suite {counts}; frozen public suite {fcounts}; pass={passed}"
                elif op == "submit":
                    if arm == "independent" and tree not in frozen_ok:
                        outcome = "submission refused until final bytes pass the frozen public suite"
                        stop = True
                    else:
                        submitted = True
                        outcome = "submitted"
                else:
                    outcome = "unknown action"
                    stop = True
                current = digest(files)
                info = f"{op}: {outcome}"
                if stages:
                    info += f" | original observed={observed}, final checks current={current in frozen_ok}"
                notes.append(info)
                events.append(
                    {
                        "call": calls,
                        "op": op
                        if op in ("observe", "verify", "write", "submit")
                        else "invalid",
                        "tree": current,
                        "outcome": outcome,
                    }
                )
                if submitted or stop:
                    break
        except (executor.InfrastructureError, OSError, subprocess.TimeoutExpired):
            failure = "grader"
            break
    elapsed = time.monotonic() - start
    if not submitted and failure is None:
        failure = "call_budget"
    accepted = None
    checks = 0
    detail = None
    # Score a produced artifact even when its author never submits it. With no artifact
    # on a provider failure there is no independently attributable candidate.
    if (submitted or writes) and failure != "grader":
        result = (fixtures.evaluate if grade is None else grade)(
            task_id, files["solution.py"], files["test.py"], executor.probe
        )
        checks = result["checks"]
        detail = result.get("detail")
        if detail == "InfrastructureError":
            failure = "grader"
        else:
            accepted = result["passed"]
    tree = digest(files)
    # Disposition is the visible workflow result, scored separately from the hidden oracle.
    status = (
        "accepted"
        if submitted
        else ("rejected" if failure == "call_budget" and writes else "inconclusive")
    )
    row = dict(
        run_id=f"{host}-{task_id}-{arm}",
        host=host,
        task=task_id,
        condition=arm,
        model=hosts.MODELS[host],
        actual_models=sorted(model_ids),
        status=status,
        failure_kind=failure,
        candidate_tree=tree,
        independent_score=accepted,
        oracle_checks=checks,
        oracle_reason=detail,
        exact_tree_checks=checked.get(tree, 0),
        verified_final=tree in frozen_ok if writes or submitted else None,
        baseline_before_edit=prior_to_edit,
        writes=writes,
        calls=calls,
        repair_attempts=repairs,
        human_interventions=0,
        context_bytes=context,
        total_tokens=sum(tokens) if None not in tokens else None,
        cost_usd=sum(costs) if None not in costs else None,
        known_tokens=sum(n for n in tokens if n is not None)
        if any(n is not None for n in tokens)
        else None,
        calls_reporting_tokens=sum(n is not None for n in tokens),
        calls_reporting_usd=sum(n is not None for n in costs),
        known_cost_usd=sum(n for n in costs if n is not None)
        if any(n is not None for n in costs)
        else None,
        elapsed_s=round(elapsed, 3),
        grading_s=round(time.monotonic() - start - elapsed, 3),
        runner=revision,
        slot=slot,
    )
    return row, {"files": files, "events": events, "edits": history}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", choices=hosts.MODELS, required=True)
    parser.add_argument("--task", choices=fixtures.TASKS, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    # A revision in a receipt must identify the sources that actually ran.
    # Check before allocating a started marker or consuming a provider call.
    if git("status", "--porcelain", "--untracked-files=all", "--",
           ":(glob)benchmarks/skills/outcomes/*.py", "benchmarks/skills/outcomes/protocol.md"):
        parser.error("run the study from a clean checkout of the frozen runner")
    controls = hosts.check_isolation(args.host)
    if not all(controls.values()):
        parser.error(f"native host confinement control failed: {controls}")
    args.out.mkdir(parents=True, exist_ok=True)
    revision = git("rev-parse", "HEAD")
    arms = ARMS.copy()
    random.Random(f"20261203:{args.host}:{args.task}").shuffle(arms)
    for slot, arm in enumerate(arms, 1):
        key = f"{args.host}-{args.task}-{arm}"
        path = args.out / (key + ".json")
        if path.exists():
            continue
        # An interrupted run is an evidence gap; never silently rerun a started cell.
        with (args.out / (key + ".started")).open("x") as f:
            json.dump({"runner": revision, "started_unix": time.time()}, f)
        row, artifact = trial(args.host, args.task, arm, revision, slot)
        (args.out / (key + ".artifact")).write_text(json.dumps(artifact))
        path.write_text(json.dumps(row))
        print(
            key,
            row["status"],
            row["independent_score"],
            row["failure_kind"],
            flush=True,
        )
        if row["failure_kind"] == "provider" and row["writes"] == 0:
            break


if __name__ == "__main__":
    main()
