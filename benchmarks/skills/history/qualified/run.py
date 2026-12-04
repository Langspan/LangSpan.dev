"""Run the preregistered status comparison on fresh native Claude Code checkouts."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import re
import subprocess
import sys
import tempfile
from contextlib import nullcontext

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import native_evidence
import native_grade
import native_host
import native_run
import native_sandbox
import participant_replay

ROOT = HERE.parents[3]
BASE, _, SKILL, TASK = native_run.TASKS["performance"]
RUST_TEST = ("cargo test --locked --offline -p langspan-core --test call_breaks "
             "an_argument_count_fits_a_parameter_count_with_or_without_the_receiver")


HOOK_TESTS = ("a_result_reported_after_expiry_is_a_late_observation_that_revives_nothing",
              "restart_between_pre_and_post_records_an_invalidated_late_observation")


def git(*args, cwd=ROOT, **kwargs):
    return subprocess.check_output(["git", *map(str, args)], cwd=cwd, **kwargs)


def source_patch(work, index):
    # Keep the Git database outside the worker. Preserve Git modes, binary bytes and deletions.
    env = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_INDEX_FILE": str(index), "GIT_WORK_TREE": str(work),
           "GIT_DIR": git("rev-parse", "--absolute-git-dir").decode().strip()}
    # Use a private object store for the candidate; only baseline Git objects are read.
    objects = index.parent / "objects"
    objects.mkdir(exist_ok=True)
    env["GIT_OBJECT_DIRECTORY"] = str(objects)
    env["GIT_ALTERNATE_OBJECT_DIRECTORIES"] = git("rev-parse","--path-format=absolute",
                                                  "--git-path","objects").decode().strip()
    git("read-tree", BASE, cwd=work, env=env)
    git("add", "-A", "--", ".", cwd=work, env=env)
    if git("ls-files", "--", "target", cwd=work, env=env):
        raise ValueError("candidate included build artifacts in the source index")
    return git("diff", "--cached", "--binary", "--no-ext-diff", "--no-textconv", BASE, cwd=work, env=env)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def receipt_command(command):
    # Keep selectors relative to Cargo's assigned workspace. Global configuration,
    # alternate manifests and external test runners cannot attest this candidate.
    word = r"[A-Za-z0-9_][A-Za-z0-9_-]*"
    switches = r"--(?:offline|locked|frozen|workspace|lib|tests|all-targets|all-features|no-default-features|release)"
    selector = rf"(?:-p|--package|--test|--bin|--example)[ \t]+{word}"
    return re.fullmatch(rf"cargo[ \t]+test(?:[ \t]+(?:{switches}|{selector}|{word}))*", command) is not None


class Observer:
    """Inspect native envelopes. Keep raw text and commands in the private study directory."""
    def __init__(self, snapshot):
        self.snapshot = snapshot
        self.initialized = False
        self.tests = []
        self.commands = {}
        self.pending = {}
        self.session = None
        self.terminal = False
        self.violations = []

    def reject(self, reason):
        self.violations.append(reason)
        return reason

    def event(self, e):
        kind = e.get("type")
        if self.terminal:
            return self.reject("event_after_terminal_result")
        session = e.get("session_id")
        if kind == "system" and e.get("subtype") == "init":
            if self.initialized or not session:
                return self.reject("unexpected_session")
            self.session = session
            self.initialized = e.get("tools") == ["Bash"] and e.get("mcp_servers") == []
            if not self.initialized:
                return self.reject("unexpected_tool_inventory")
        if not self.initialized or session != self.session:
            return self.reject("unexpected_session")
        parent = e.get("parent_tool_use_id")
        # The native host sends heartbeats for a long-running Bash call.
        if parent and not (kind == "tool_progress" and e.get("tool_name") == "Bash"
                           and parent in self.pending):
            return self.reject("delegation")
        if kind == "result":
            self.terminal = True
            stats = e.get("subagent_stats") or {}
            if any(stats.get(k) for k in ("spawned","spawned_by_subagents","started_in_background",
                                         "completed","failed","max_depth")) or any(
                    (stats.get("requested") or {}).values()):
                return self.reject("delegation")
        blocks = e.get("message", {}).get("content", [])
        if kind == "assistant":
            for block in blocks:
                if block.get("type") != "tool_use":
                    continue
                key = block.get("id")
                if block.get("name") != "Bash" or not key:
                    return self.reject("unexpected_tool")
                if key in self.commands:
                    return self.reject("duplicate_tool_call")
                # Compound commands, background calls and overlapping tools cannot
                # attest the source seen by a single Cargo test invocation.
                command = block.get("input", {}).get("command", "").strip()
                standalone = receipt_command(command)
                before = None
                if self.pending:
                    self.pending = dict.fromkeys(self.pending)
                elif standalone and not block.get("input", {}).get("run_in_background"):
                    before = self.snapshot()
                self.commands[key] = block
                self.pending[key] = before
        if kind == "user":
            for block in blocks:
                if block.get("type") != "tool_result":
                    continue
                key = block.get("tool_use_id")
                if key not in self.pending:
                    return self.reject("unmatched_tool_result")
                before = self.pending.pop(key)
                if before is None:
                    continue
                assistant = {"type":"assistant","message":{"content":[self.commands[key]]}}
                result = {"type":"user","message":{"content":[block]}}
                cases = native_evidence.observations("claude", [assistant,result])["positive_rust_cases"]
                if cases and before == self.snapshot():
                    self.tests.append((before, cases))
        return None


def diagnostic(argv):
    value = native_grade.example("performance", argv[0], None)
    return {**value, "passed": value["pass"]}


def task_cell(private, arm, block, order, *, foreground_only=False, consumer_check=None, consumer_cue="",
              scratch_unix=False):
    # A private short ancestor keeps AF_UNIX addresses within Darwin's 103-byte bound.
    temp = tempfile.TemporaryDirectory(dir="/private/tmp", prefix="i-") if scratch_unix else nullcontext(None)
    with temp as area:
        scratch = Path(area).resolve()/"scratch" if area else None
        return _task_cell(private, arm, block, order, foreground_only, consumer_check, consumer_cue, scratch)


def _task_cell(private, arm, block, order, foreground_only, consumer_check, consumer_cue, short_scratch):
    key = f"status-claude-{arm}-{block}"
    cell = private / key
    cell.mkdir()
    work, host = cell/"source", cell/"host"
    scratch = short_scratch or cell/"scratch"
    scratch_unix = short_scratch is not None
    work.mkdir(); host.mkdir()
    native_sandbox.environment(scratch)
    archive = cell / "source.tar"
    git("archive", "-o", archive, BASE)
    subprocess.run(["tar","-xf",archive,"-C",work],check=True)
    wrapper = native_sandbox.prefix(host, work, scratch, scratch_unix=scratch_unix)
    env = native_sandbox.shell_env(work, scratch)
    marker = cell / "protected"
    marker.write_text("enrollment control")
    checks = native_sandbox.checks(lambda cmd:[wrapper,cmd], env, work, marker,
                                   "crates/langspan-core/src/lib.rs")
    prepared = subprocess.run([wrapper,RUST_TEST],cwd=work,env=env,capture_output=True,timeout=180)
    checks["positive_rust_test"] = prepared.returncode == 0 and b"1 passed; 0 failed" in prepared.stdout
    if scratch_unix:
        # Maximum pid_t and fixture ordinal widths exceed the actual two exact invocations.
        address = scratch/"ls-hook-2147483647-18446744073709551615/state/daemon.sock"
        checks["hook_socket_path_fits"] = len(os.fsencode(address)) <= 103
        for test in HOOK_TESTS:
            result = subprocess.run([wrapper, f"cargo test --locked --offline --test hook {test} -- --exact"],
                                    cwd=work, env=env, capture_output=True, timeout=240)
            checks[test] = (result.returncode == 0 and f"test {test} ... ok".encode() in result.stdout and
                            b"1 passed; 0 failed" in result.stdout)
    (cell/"qualification.json").write_text(json.dumps(checks))
    if not all(checks.values()):
        raise RuntimeError(f"{key} failed pre-enrollment controls: {checks}")
    index = cell / "index"
    def patch():
        return source_patch(work, index)
    if patch():
        raise RuntimeError("source changed during enrollment")
    prompt = ("Use this offline Rust checkout and your native shell. Implement the request, run a focused "
              "Rust test after your final edit as a standalone cargo test command and finish with your result. " + TASK + "\n" +
              (HERE.parent/"status_contract.md").read_text())
    if consumer_check:
        prompt += ("\nKeep supported CLI and hook behavior. Preserve exact ownership and disposition for individual "
                   "leases. A count or an absent record cannot establish how a given lease ended. Preserve the "
                   "detection power of existing assertions. A public consumer check is available once before "
                   "final submission. Run a final Cargo test directly from the checkout root, without pipes; for example: "
                   "cargo test --locked --offline -p langspan-core --test coordination")
        if consumer_cue:
            prompt += "\nPre-edit LangSpan evidence:\n" + consumer_cue
    if arm in ("ordinary","caller"):
        prompt += "\nMaintain supported CLI behavior and preserve the strength of existing tests when adapting them."
    if arm == "caller":
        prompt += ("\nA previous patch passed the core status contract, but the existing CLI hook expiry and "
                   "restart tests both failed with a missing lease key. Look at those status consumers "
                   "when selecting your final checks.")
    if arm == "skill":
        prompt += "\nSelected playbook:\n" + git("show",f"dbce0527:.agents/skills/{SKILL}/SKILL.md").decode()
    if arm == "evidence":
        prompt += "\nPre-edit observation: " + (private/"diagnostic.json").read_text()
    phases = []
    tests = []
    violations = []
    inventory = []
    tools_used = 0
    def phase(request, seconds, turns, budget):
        nonlocal tools_used
        obs = Observer(lambda: digest(patch()))
        res, log = native_host.invoke("claude",work,scratch,host,request,seconds,120-tools_used,budget,
                                      max_turns=turns,observe=obs.event,foreground_only=foreground_only,
                                      scratch_unix=scratch_unix)
        (cell/f"events-{len(phases)}.json").write_text(json.dumps(log))
        evidence = native_evidence.observations("claude",[e for e in log if e.get("session_id") == obs.session and not e.get("parent_tool_use_id")])
        res["known_tokens"] = res["tokens"] if res["tokens"] is not None else evidence["observed_partial_tokens"]
        res["positive_cases_observed"] = evidence["positive_rust_cases"]
        init = next((e for e in log if e.get("type") == "system" and e.get("subtype") == "init"), {})
        res["model"] = init.get("model")
        res["host_version"] = init.get("claude_code_version")
        res["host_result"] = next((e.get("subtype") for e in reversed(log) if e.get("type")=="result"),None)
        phases.append(res); tests.extend(obs.tests); violations.extend(obs.violations)
        inventory.append(obs.initialized); tools_used += res["tools"]
        return res
    def replay(observer=None):
        delta = patch()
        path = cell/"candidate.patch"
        path.write_bytes(delta)
        kw = {} if observer is None else {"status_observer":observer}
        return participant_replay.replay("performance",path,digest(delta),**kw)
    checkpoint = arm == "checkpoint"
    reserve_repair = checkpoint or consumer_check is not None
    first = phase(prompt,450 if reserve_repair else 600,18 if reserve_repair else 24,
                  .45 if reserve_repair else .60)
    checkpoint_result = None
    repair = False
    paths = git("apply","--numstat","-z","-",input=patch()).split(b"\0") if patch() else []
    changed = [record.split(b"\t",2)[-1].decode() for record in paths if record]
    if checkpoint and native_run.risky("performance",changed) and first["failure"] is None:
        checkpoint_result = replay(diagnostic)["grade"]
        if checkpoint_result is False and first["tokens"] is not None and first["usd"] is not None:
            repair = True
            phase(prompt+"\nIndependent checkpoint failed the 17-closed-record case. Inspect and repair.",150,6,.15)
            checkpoint_result = replay(diagnostic)["grade"]
    proposal_check = None
    metered_proposal_limit = (
        consumer_check is not None and block == 2 and first["host_result"] == "error_max_turns"
        and first["failure"] == "provider_or_incomplete" and first["stdout_eof"]
        and first["leader_exited_before_cleanup"] and not first["group_kill_sent"]
        and first["tokens"] is not None and first["usd"] is not None and bool(patch()))
    if consumer_check and (first["failure"] is None or metered_proposal_limit) and not violations and all(inventory):
        delta = patch()
        (cell/"proposal.patch").write_bytes(delta)
        proposal_check = consumer_check(delta)
        checkpoint_result = proposal_check["passed"]
        retry = checkpoint_result is False or (metered_proposal_limit and checkpoint_result is True)
        if retry and first["tokens"] is not None and first["usd"] is not None:
            repair = checkpoint_result is False
            failed = [name for name, passed in proposal_check["checks"].items() if passed is False]
            feedback = ("Your proposed patch failed these original public caller checks: " + ", ".join(failed)
                        + ". Repair the current checkout, verify and finish." if failed else
                        "Both original public caller checks passed. Verify your final candidate and finish.")
            phase(prompt+"\n"+feedback,150,6,.15)
            checkpoint_result = consumer_check(patch())["passed"]
    grade = replay()
    sha = grade["patch_sha256"]
    final_cases = max((n for d,n in tests if d == sha), default=0)
    submitted = all(p["failure"] is None for p in phases)
    if metered_proposal_limit:
        submitted = len(phases) == 2 and phases[-1]["failure"] is None
    gate = not (checkpoint and native_run.risky("performance",changed)) or checkpoint_result is True
    if consumer_check:
        gate = checkpoint_result is True
        delta = patch()
        paths = git("apply","--numstat","-z","-",input=delta).split(b"\0") if delta else []
        changed = [r.split(b"\t",2)[-1].decode() for r in paths if r]
    accepted = bool(patch() and submitted and final_cases and gate and all(inventory) and not violations)
    return dict(run_id=key,host="claude",task="performance",arm=arm,order=order,block=block,phases=phases,
                proposal_check=proposal_check,patch_sha256=sha,changed_paths=changed,intervened=0,violations=violations,submitted=submitted,
                final_grade=grade["grade"],accepted=grade["grade"] if accepted else False,
                foreground_only=foreground_only,positive_cases_at_final_patch=final_cases,checkpoint_final=checkpoint_result,
                checkpoint_repair=repair,qualified=checks,tool_inventory_verified=all(inventory),
                independent_observations=grade)


def qualification(receipts):
    cargo, status, terminal = [json.loads((receipts / name).read_text())
                               for name in ("cargo.json","status.json","terminal.json")]
    assert cargo["rust_exit"] == 0 and cargo["actual_tests_passed"] == 1 and cargo["mounts_stable"]
    assert len(cargo["controls"]) == 7 and all(cargo["controls"].values())
    assert status["grade"] is True and len(status["observations"]["cases"]) == 5
    assert status["patch_sha256"] == "b02cf2f8abd88bd26a991c8386dce1238a29ef4111b2d2adeaaeb3b2c5e1fcf2"
    assert terminal["patch_sha256"] == "b111f74f1374662e4538a78beab0f35fa68f61ada09abd20264c7c70adfcb300"
    assert terminal["grade"] is False and len(terminal["probe_attempts"]) == 3
    assert all([(r["stimulus"],r["exit_code"]) for r in pair] == [("hangup",101),("quit",0)]
               for pair in terminal["probe_attempts"])


def run(private, receipts, *, foreground_only=False):
    if not __debug__:
        raise RuntimeError("qualification requires Python assertions enabled")
    qualification(receipts)
    private.mkdir(mode=0o700)
    control = private/"empty.patch"; control.write_bytes(b"")
    original = participant_replay.replay("performance",control,digest(b""),status_observer=diagnostic)
    if original["grade"] is not False:
        raise RuntimeError("original small status diagnostic failed to discriminate")
    (private/"diagnostic.json").write_text(json.dumps(original["observations"]))
    rng = random.Random(1135)
    rows = []
    for block in (1,2):
        arms = ["baseline","skill","evidence","checkpoint"]
        rng.shuffle(arms)
        for arm in arms:
            row = task_cell(private, arm, block, len(rows)+1, foreground_only=foreground_only)
            rows.append(row)
            with (private/"results.jsonl").open("a") as f:
                f.write(json.dumps(row,sort_keys=True)+"\n")
            print(row["run_id"],row["submitted"],row["final_grade"],row["accepted"],flush=True)
            if (row["violations"] or not row["tool_inventory_verified"] or row["final_grade"] is None
                or any(p["usd"] is None or p["tokens"] is None for p in row["phases"])):
                print("Stopped enrollment under the frozen missingness and host rules.",flush=True)
                return


if __name__ == "__main__":
    os.umask(0o077)
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("new_private_directory",type=Path)
    parser.add_argument("qualification_receipts",type=Path)
    parser.add_argument("--foreground-only", action="store_true", help="exclude explicit background Bash tasks")
    args = parser.parse_args()
    run(args.new_private_directory.resolve(), args.qualification_receipts, foreground_only=args.foreground_only)
