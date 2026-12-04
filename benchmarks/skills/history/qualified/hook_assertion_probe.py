"""Replay a reviewed lease-status helper when a lease or its history is missing."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import native_sandbox as sandbox
from participant_replay import scoped_launcher

BASE = "fb4a60acf50c0154866423464b3ca9d5efc98d7f"
CALLER_PATCH = "713f1c664c2bc100a7b358f017f6d9cb196c35c0ed2bb9b90701681cc771b637"
PATCHES = {
    CALLER_PATCH,
    "e252dc62be91d1ad62673828fa6340d9baf476eba42831f00067fd002a6b2dea",
    "7ecdb8562efeb1f007ca4acc3e2a1261206c47583b84021f4d913e7b95338878",
}
ROOT = Path(__file__).resolve().parents[4]
HARNESS = """
use std::collections::BTreeMap;
#[derive(Clone,Debug,PartialEq)] enum LeaseStatus { Active, Invalidated, Expired, Completed }
#[derive(Clone,Debug)] struct Lease { lease_id: String, status: LeaseStatus }
#[derive(Clone,Debug)] struct State { leases: BTreeMap<String, Lease> }
#[derive(Debug)] enum Outcome { Status { state: State } }
enum Command { Status }
struct Response { outcome: Outcome }
enum Event { LeaseGranted { lease: Lease }, LeaseCompleted { lease_id: String }, LeaseExpired { lease_id: String } }
struct Fixture { state: State, dropped: bool }
impl Fixture {
    fn call(&self, _: &str, _: Command) -> Response {
        Response { outcome: Outcome::Status { state: self.state.clone() } }
    }
    fn events(&self) -> Vec<Event> {
        if self.dropped {
            vec![Event::LeaseGranted { lease: Lease { lease_id: "alice".into(), status: LeaseStatus::Active } }]
        } else { vec![] }
    }
    HELPER
}
fn main() {
    let mut state = State { leases: BTreeMap::new() };
    let case = std::env::args().nth(1).unwrap();
    if case == "present" {
        state.leases.insert("alice".into(), Lease {lease_id: "alice".into(), status: LeaseStatus::Invalidated});
    }
    assert_eq!(Fixture {state, dropped: case == "dropped_after_grant"}.lease_status("alice"), LeaseStatus::Invalidated);
}
"""


def probe(patch, compiler):
    data = patch.read_bytes()
    if hashlib.sha256(data).hexdigest() not in PATCHES:
        raise ValueError("expected a reviewed patch")
    with tempfile.TemporaryDirectory(dir="/private/tmp") as tmp:
        area = Path(tmp)
        work, scratch = area/"src", area/"scratch"
        work.mkdir()
        sandbox.environment(scratch)
        env = sandbox.shell_env(work,scratch)
        fixture = work / "tests/hook.rs"
        fixture.parent.mkdir()
        original = subprocess.check_output(["git","show",f"{BASE}:tests/hook.rs"],cwd=ROOT)
        fixture.write_bytes(original)
        subprocess.run(["git","apply","--include=tests/hook.rs","-"],cwd=work,input=data,check=True)
        rows = []
        for version, text in (("original",original.decode()),("candidate",fixture.read_text())):
            helper = text[text.index("    fn lease_status("):text.index("    fn event(")]
            filename = work / "probe.rs"
            filename.write_text(HARNESS.replace("HELPER",helper))
            binary = work / "probe"
            subprocess.run(["/usr/bin/sandbox-exec","-p",sandbox.profile(work,scratch),compiler,
                            "--edition=2024","-Awarnings",filename,"-o",binary],cwd=work,env=env,check=True)
            wrapped = scoped_launcher(binary,work,scratch,area)
            for case in ("present","missing","dropped_after_grant"):
                status = subprocess.run([wrapped,case],cwd=scratch,env=env,capture_output=True).returncode
                rows.append(dict(version=version,case=case,assertion_passed=status==0))
        return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("patch", type=Path)
    parser.add_argument("--rustc", default="rustc")
    args = parser.parse_args()
    rows = probe(args.patch, args.rustc)
    print(json.dumps(rows, indent=2))
    caller = hashlib.sha256(args.patch.read_bytes()).hexdigest() == CALLER_PATCH
    expected = [True,False,False,True,not caller,True]
    raise SystemExit([r["assertion_passed"] for r in rows] != expected)
