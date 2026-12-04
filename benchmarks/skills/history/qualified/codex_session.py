"""Prepare an isolated native exec command. Callers supply the objective on stdin."""
import contextlib
from dataclasses import dataclass
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import native_cargo_control


@dataclass
class Prepared:
    work: Path
    environment: dict
    argv: list
    mounts: set

    def mounts_unchanged(self):
        return self.mounts == {p.resolve() for p in Path("/Volumes").iterdir() if not p.is_symlink()}


@contextlib.contextmanager
def prepared(*, auth_file=None):
    """Keep the volume alive through host exit and collection of the final patch."""
    with native_cargo_control.checkout() as (work, _tmp, environment, options, mounts):
        # Optional subscription authentication stays outside the native tool filesystem.
        if auth_file is not None:
            source = Path(auth_file).resolve(strict=True)
            (Path(environment["CODEX_HOME"])/"auth.json").symlink_to(source)
        binary = native_cargo_control.native_host.hosts.executable("codex")
        argv = [str(binary),"--no-daemon","exec","--json","--skip-git-repo-check",
                "--ignore-user-config","--ignore-rules","-m","gpt-6.2-sol",*options,
                "-c",'approval_policy="never"',"-c",'web_search="disabled"',
                "-c",'model_reasoning_effort="low"',"-c",'shell_environment_policy.inherit="all"',
                "-c","agents.enabled=false"]
        for feature in ("multi_agent","multi_agent_v2","multi_agent_v2_dynamic_tools","runtime_agent_instances",
                        "hooks","apps","plugins","skill_search","memories"):
            argv += ["--disable",feature]
        yield Prepared(work,environment,argv,mounts)
