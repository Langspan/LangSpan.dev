import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time
import tomllib

from arms import ROOT, arm, run
from campaign import Campaign
from grade import grade
from usage import thread_usage
from receipts import CANDIDATE, expected_conditions
from codex_agent import trust
from driver import EVENT_PAGE, MAX_EVENT_PAGES
from matrix import stop_trial

MODEL = "gpt-6.2-sol"
EFFORT = "medium"
PROTOCOL = ROOT / "docs/evidence/crew-1325/PREREG.md"


def prompt(bundle):
    text = PROTOCOL.read_text()
    instruction = text.split("Give the lead this instruction", 1)[1].split("“", 1)[1].split("”", 1)[0]
    rows = [line.split("|")[2].strip() for line in text.splitlines() if line.startswith("| " + bundle)
            and line[3:4] in ("1", "2", "3")]
    if len(rows) != 3:
        raise ValueError("expected three preregistered task rows")
    return "\n".join([instruction, *rows])


def save(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n")


def host_settings(repo, env, evidence):
    paths = {":root": "read", str(repo): "write", str(repo / ".git"): "write", env["TMPDIR"]: "write",
             str(ROOT): "deny", str(evidence): "deny"}
    filesystem = ", ".join(json.dumps(k) + "=" + json.dumps(v) for k, v in paths.items())
    settings = [f'model="{MODEL}"', f'model_reasoning_effort="{EFFORT}"', 'approval_policy="never"',
                "agents.max_threads=4", 'default_permissions="crew"', "permissions.crew.filesystem={" + filesystem + "}"]
    if "LANGSPAN_STATE_DIR" in env:
        sock = json.dumps(str((Path(env["LANGSPAN_STATE_DIR"]) / "daemon.sock").resolve()))
        settings += ["features.network_proxy=true", 'permissions.crew.network={enabled=true, mode="limited", '
                     'domains={}, allow_local_binding=false, unix_sockets={' + sock + '="allow"}}']
    return "\n".join(settings) + "\n"


def model_phase(repo, env, text, seconds, log, lead):
    args = ["codex", "exec", "--json"]
    if lead:
        args += ["resume", lead]
    with log.open("wb") as out, log.with_suffix(".stderr").open("wb") as err:
        proc = subprocess.Popen([*args, "-"], cwd=repo, env=env, stdin=subprocess.PIPE,
                                stdout=out, stderr=err, start_new_session=True)
        try:
            proc.communicate(text.encode(), timeout=seconds)
        except subprocess.TimeoutExpired:
            stop_trial(proc)
            return None
        except BaseException:
            stop_trial(proc)
            raise
        finally:
            try:
                os.killpg(proc.pid, 0)
            except ProcessLookupError:
                pass
            else:
                raise ValueError("isolation: participant processes survived the phase")
    return proc.returncode


def check_hook_trust(host):
    hooks = host / "hooks.json"
    expected = tomllib.loads(trust(hooks))["hooks"]["state"]
    reviewed = tomllib.loads((host / "config.toml").read_text()).get("hooks", {}).get("state", {})
    if not expected or any(reviewed.get(key, {}).get("trusted_hash") != item["trusted_hash"]
                           for key, item in expected.items()):
        raise ValueError("installed hooks lack matching Codex trust receipts; stop this slot")
    return {key: reviewed[key]["trusted_hash"] for key in expected}


def capture(book, slot, phase, env, evidence):
    sessions = Path(env["CODEX_HOME"]) / "sessions"
    retained = evidence / (phase + "-sessions")
    meters = {}
    if sessions.exists():
        shutil.copytree(sessions, retained)
        for path in retained.rglob("*.jsonl"):
            events = [json.loads(line) for line in path.read_text().splitlines()]
            contexts = [e["payload"] for e in events if e["type"] == "turn_context"]
            if not contexts and not any(e.get("payload", {}).get("type") in ("token_count", "task_started")
                                        for e in events):
                continue
            identity, meter = thread_usage(events)
            if identity in meters:
                raise ValueError("duplicate thread rollout in the trial home")
            meters[identity] = meter
            book.observe(slot, phase, {identity: meter})
            if not contexts:
                raise ValueError("missing model and effort in thread rollout")
            for context in contexts:
                for key in ("model", "effort", "service_tier"):
                    default = "default" if key == "service_tier" else None
                    if (context.get(key) or default) != CANDIDATE[key]:
                        raise ValueError(f"{key} differs from the frozen setting")
    return meters


def attempts(row, repo, env, evidence, book, execute=model_phase):
    text, lead = prompt(row["bundle"]), None
    meters = {}
    for phase, seconds in (("first", 1200), ("repair", 600)):
        previous = meters.get(lead)
        log = evidence / (phase + ".jsonl")
        start = time.monotonic()
        try:
            code = execute(repo, env, text, seconds, log, lead)
        finally:
            elapsed = time.monotonic() - start
            try:
                run(["git", "bundle", "create", str(evidence / (phase + ".bundle")), "refs/heads/target"], repo, env)
                grade_start = time.monotonic()
                report = grade(repo, row["bundle"])
                report.update(agent_seconds=elapsed, grade_seconds=time.monotonic()-grade_start)
                save(evidence / (phase + ".json"), report)
            finally:
                meters = capture(book, row["slot"], phase, env, evidence)
                if previous and (lead not in meters or meters[lead] == previous):
                    meters[lead] = dict(previous, complete=False)
                    book.observe(row["slot"], phase, {lead: meters[lead]})
        if code != 0:
            return "interrupted" if code is None else "failed"
        if len(meters) != 4 or not all(m["complete"] for m in meters.values()):
            raise ValueError("incomplete four-thread meter: stop and reconcile")
        lead = next((e.get("thread_id") for e in map(json.loads, log.read_text().splitlines())
                     if e.get("type") == "thread.started"), None)
        if lead not in meters:
            raise ValueError("lead is missing from the roster")
        if report["combined"]:
            return "completed"
        text = ("Repair the failed checks on target. Work alone. This is the only repair.\n"
                + json.dumps(report["failures"]))
    return "failed"


def coordinator_events(repo, env, destination):
    after = 0
    with destination.open("w") as stream:
        for _ in range(MAX_EVENT_PAGES):
            page = json.loads(run(["langspan", "events", "--json", "--after", str(after),
                                   "--limit", str(EVENT_PAGE)], repo, env))
            events = page["outcome"]["events"]
            if not events:
                return
            for event in events:
                stream.write(json.dumps(event) + "\n")
            after = events[-1]["seq"]
    raise ValueError("coordinator log exceeds the capture bound")


def slot_conditions(host, freeze, head, binary_hash, version, setup):
    config = tomllib.loads((host / "config.toml").read_text())
    paths = {p for p in setup["installation"] if Path(p).name in ("AGENTS.md", "SKILL.md")}
    if (host / "AGENTS.md").is_file():
        paths.add(".codex/AGENTS.md")
    skills = {p: hashlib.sha256((host.parent / p).read_bytes()).hexdigest()
              for p in paths if (host.parent / p).is_file()}
    actual = dict(host_version=version, model=config.get("model"), effort=config.get("model_reasoning_effort"),
                  service_tier=config.get("service_tier", "default"), candidate=freeze["candidate"],
                  harness=head, binary_sha256=binary_hash, skill_hashes=skills)
    for key, expected in expected_conditions(freeze["harness"], setup["arm"]).items():
        if expected != actual[key]:
            raise ValueError(f"{key} differs from the freeze receipt")
    return actual


def campaign_freeze(directory):
    book = Campaign(directory)
    state = book.status()
    freeze = json.loads((directory / "freeze.json").read_text())
    for key in ("harness", "candidate"):
        if state[key] != freeze[key]:
            raise ValueError(f"{key} differs from the campaign ledger")
    return book, freeze


def verify_host(freeze, binary):
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True, timeout=5).strip()
    dirty = subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, timeout=10)
    if head != freeze["harness"] or dirty:
        raise ValueError("run the clean frozen harness commit")
    with binary.open("rb") as source:
        binary_hash = hashlib.file_digest(source, "sha256").hexdigest()
        if binary_hash != freeze["binary_sha256"] or binary_hash != CANDIDATE["binary_sha256"]:
            raise ValueError("candidate binary differs from the freeze receipt")
    if platform.mac_ver()[0] != "27.2.1" or platform.python_version() != "3.15.2":
        raise ValueError("host OS or evaluator version differs from preregistration")
    machine = subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string", "hw.ncpu", "hw.memsize"],
                                      text=True, timeout=5).splitlines()
    build = subprocess.check_output(["sw_vers", "-buildVersion"], text=True, timeout=5).strip()
    if machine != ["Apple M6", "12", "17179869184"] or build != "26B131":
        raise ValueError("machine differs from preregistration")
    version = subprocess.check_output(["codex", "--version"], text=True, timeout=10).strip()
    if version != CANDIDATE["host_version"]:
        raise ValueError("Codex CLI differs from preregistration")
    return head, binary_hash, version


def enroll(directory, binary, signin, native_path):
    campaign_freeze(directory)
    raise ValueError("use isolated.py slot from the operator account")


def run_slot(row, book, evidence, directory, binary, signin, native_path, freeze, pins, start):
    head, binary_hash, version = pins
    status = "interrupted"
    setup = {}
    try:
        with arm(row["arm"], binary, native_path=native_path) as (repo, env, setup):
            save(evidence / "setup.json", setup)
            host = Path(env["CODEX_HOME"])
            host.mkdir(exist_ok=True)
            config = host / "config.toml"
            installed = config.read_text() if config.exists() else ""
            settings = host_settings(repo, env, directory)
            config.write_text(settings + installed)
            setup["host_settings"] = settings
            (host / "auth.json").symlink_to(signin)
            if row["arm"] == "B":
                print("Review the installed hooks with /hooks, then exit Codex without submitting a task.", flush=True)
                subprocess.run(["codex", "-m", MODEL, "-c", 'model_reasoning_effort="medium"'],
                               cwd=repo, env=env, check=True, timeout=300)
                setup["reviewed_hook_hashes"] = check_hook_trust(host)
            setup["conditions"] = slot_conditions(host, freeze, head, binary_hash, version, setup)
            setup["setup_seconds"] = time.monotonic() - start
            try:
                status = attempts(row, repo, env, evidence, book)
            finally:
                setup["conditions"] = slot_conditions(host, freeze, head, binary_hash, version, setup)
                if row["arm"] == "B":
                    coordinator_events(repo, env, evidence / "coordinator.jsonl")
                save(evidence / "setup.json", setup)
        return status
    finally:
        save(evidence / "setup.json", setup)
        save(evidence / "outcome.json", dict(status=status, elapsed_seconds=time.monotonic()-start,
                                             interventions=None, false_refusals=None, usd=None))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Enroll one slot after the owner freezes the candidate.")
    parser.add_argument("--enroll", action="store_true", required=True)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--langspan", required=True, type=Path)
    parser.add_argument("--agent-signin", required=True, type=Path)
    parser.add_argument("--native-path", required=True)
    args = parser.parse_args()
    enroll(args.directory.resolve(), args.langspan, args.agent_signin, args.native_path)
