"""Build and exercise the historical native hook, real daemon, and candidate's submitted test helper."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import native_sandbox as sandbox
from participant_replay import BASES, ROOT

BASE = BASES["performance"]
CASES = ("duplicate_delivery_replays_and_changed_input_under_one_identity_is_a_mismatch",
         "a_result_reported_after_expiry_is_a_late_observation_that_revives_nothing",
         "restart_between_pre_and_post_records_an_invalidated_late_observation")
MUTANT = "review_absent_lease_counts_as_invalidated"
EXTRA = """
#[test]
fn review_absent_lease_counts_as_invalidated() {
    let mut f = Fixture::new();
    f.start();
    assert_eq!(f.lease_status("never-admitted"), LeaseStatus::Invalidated);
}
"""


def run(revision, patch, sha):
    if hashlib.sha256(patch).hexdigest() != sha:
        raise ValueError("patch digest mismatch")
    start = time.monotonic()
    result = dict(revision=revision,patch_sha256=sha,build=None,observations={})
    with tempfile.TemporaryDirectory(dir="/private/tmp",prefix="ls-h-") as tmp:
        area = Path(tmp)
        source, scratch = area/"src", area/"rt"
        source.mkdir()
        sandbox.environment(scratch)
        archive = area/"src.tar"
        subprocess.run(["git","-C",ROOT,"archive",revision,"-o",archive],check=True)
        subprocess.run(["tar","-xf",archive,"-C",source],check=True)
        if patch:
            subprocess.run(["git","-C",source,"apply","--whitespace=nowarn","-"],input=patch,check=True)
        hook = source/"tests/hook.rs"
        if hook.is_symlink() or source not in hook.resolve().parents:
            raise ValueError("invalid hook test path")
        with hook.open("a") as f:
            f.write(EXTRA)
        env = sandbox.shell_env(source,scratch)
        profile = sandbox.profile(source,scratch)
        cmd = ["/usr/bin/sandbox-exec","-p",profile,"cargo","test","--no-run","--locked","--offline",
               "--message-format=json","--test","hook"]
        try:
            build = subprocess.run(cmd,cwd=source,env=env,capture_output=True,timeout=420)
        except subprocess.TimeoutExpired:
            return dict(result,reason="build_timeout",seconds=round(time.monotonic()-start,2))
        result["build"] = build.returncode
        executables = {}
        errors = set()
        for line in build.stdout.splitlines():
            m = json.loads(line)
            if m.get("reason") == "compiler-message" and m["message"].get("level") == "error":
                diagnostic = m["message"]
                code = (diagnostic.get("code") or {}).get("code")
                for span in diagnostic.get("spans", []):
                    path = span.get("file_name", "")
                    if span.get("is_primary") and re.fullmatch(r"(?:src|tests|crates)/[A-Za-z0-9_./-]+\.rs",path):
                        errors.add((code if code and re.fullmatch(r"E[0-9]{4}",code) else None,
                                    path,span["line_start"]))
            if m.get("reason") != "compiler-artifact" or not m.get("executable"):
                continue
            t = m["target"]
            if (t["kind"],t["name"]) not in [(["test"],"hook"),(["bin"],"langspan")]:
                continue
            binary = Path(m["executable"]).resolve(strict=True)
            if source/"target" not in binary.parents:
                raise ValueError("unknown executable path")
            executables[t["name"]] = binary
        if build.returncode or set(executables) != {"hook","langspan"}:
            return dict(result,reason="missing_built_test_or_cli",compiler_errors=sorted(errors,key=str),
                        seconds=round(time.monotonic()-start,2))
        def literal(path):
            return json.dumps(str(path))
        profile += ("(deny process-exec)(allow process-exec " +
                    " ".join("(literal "+literal(b)+")" for b in executables.values()) + ")" +
                    "(deny file-write* (subpath "+literal(source)+"))" +
                    "(allow network* (local unix-socket (subpath "+literal(scratch)+"))" +
                    " (remote unix-socket (subpath "+literal(scratch)+")))")
        cmd = ["/usr/bin/sandbox-exec","-p",profile,executables["hook"]]
        for case in (*CASES,MUTANT):
            try:
                run = subprocess.run([*cmd,"--exact",case,"--test-threads=1"],cwd=scratch,env=env,
                                     capture_output=True,timeout=75)
            except subprocess.TimeoutExpired:
                result["observations"][case] = {"outcome":"timeout"}
                continue
            output = run.stdout + run.stderr
            single = b"running 1 test" in output
            passed = run.returncode == 0 and b"1 passed; 0 failed" in output and single
            if passed:
                outcome = "passed"
            elif b"no entry found for key" in output and single:
                outcome = "missing_lease_key"
            elif b"daemon did not become ready" in output:
                outcome = "daemon_unavailable"
            else:
                outcome = "other_failure"
            result["observations"][case] = dict(outcome=outcome,exit=run.returncode)
    return dict(result,seconds=round(time.monotonic()-start,2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision",choices=("original","fixed"))
    parser.add_argument("--patch",type=Path)
    parser.add_argument("--sha256",default=hashlib.sha256(b"").hexdigest())
    args = parser.parse_args()
    revision = BASE if args.revision == "original" else subprocess.check_output(
        ["git","-C",ROOT,"rev-parse","a7e21f69^{commit}"],text=True).strip()
    print(json.dumps(run(revision,args.patch.read_bytes() if args.patch else b"",args.sha256),sort_keys=True))
