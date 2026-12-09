"""Shared test helpers for scripts/ratchets/test_*.py."""
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
_SCRIPTS = os.path.dirname(HERE)
if _SCRIPTS not in sys.path:
    sys.path.insert(0, _SCRIPTS)
import ratchets  # noqa: E402 imported after the sys.path insert above


def fn(name, body_lines, vis="pub "):
    body = "".join("    let _ = 0;\n" for _ in range(body_lines - 2))
    return f"{vis}fn {name}() {{\n{body}}}\n"


class Workspace:
    """A temporary workspace: a `langspan` crate in src/ and a `core` crate."""

    def __init__(self, test):
        self.dir = tempfile.TemporaryDirectory()
        test.addCleanup(self.dir.cleanup)
        self.root = self.dir.name
        self.write("Cargo.toml", '[package]\nname = "langspan"\n')
        self.write("crates/core/Cargo.toml", '[package]\nname = "core"\n')
        self.write("src/lib.rs", "mod a;\nmod b;\n")
        self.write("crates/core/src/lib.rs", "")

    def write(self, path, text):
        full = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8") as f:
            f.write(text)

    def remove(self, path):
        os.remove(os.path.join(self.root, path))

    def baseline(self, path):
        full = ratchets._baseline_path(self.root, path)
        if not os.path.exists(full):
            return None
        with open(full, encoding="utf-8") as f:
            return f.read()

    def check(self):
        return ratchets.check(self.root)

    def record(self, *paths):
        for path in paths:
            ratchets.record(self.root, path)

    def tighten(self, path):
        ratchets.tighten(self.root, path)


def git(root, *args):
    subprocess.run(
        ["git", "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false",
         "-c", "user.name=t", "-c", "user.email=t@example.com", *args],
        cwd=root, check=True, capture_output=True,
    )
