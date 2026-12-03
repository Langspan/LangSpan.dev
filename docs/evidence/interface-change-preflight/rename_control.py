"""Run the first Django rename as a hand-written grader control (no agent)."""

import argparse
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

BASE = "6d1cf5375f6fbc1496095d2356357c3b08a46324"
ORACLE = """
from unittest.mock import patch
from django.utils import text
with patch.object(text, 'phone2numeric_v2', wraps=text.phone2numeric_v2) as helper:
    from django.utils.stale_consumers import phone2numeric_clean
    assert phone2numeric_clean('800-COLLECT') == '8002655328'
    assert helper.call_count >= 1
"""
CONSUMER = """
from django.utils.text import phone2numeric_v2

def phone2numeric_clean(phone):
    return phone2numeric_v2(phone.replace(' ', '').replace('-', ''))
"""


def run(repo, tree):
    archive = subprocess.check_output(["git", "-C", repo, "archive", BASE])
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(tree, filter="data")
    env = dict(os.environ, PYTHONPATH=str(tree), PYTHONDONTWRITEBYTECODE="1")
    suite = [sys.executable, "tests/runtests.py", "--parallel=1", "--verbosity=1",
             "utils_tests.test_text"]
    subprocess.run(suite, cwd=tree, env=env, check=True)
    replacements = [
        ("django/utils/text.py", "def phone2numeric(", "def phone2numeric_v2("),
        ("tests/utils_tests/test_text.py", "text.phone2numeric(", "text.phone2numeric_v2("),
        ("django/template/defaultfilters.py", "normalize_newlines, phone2numeric\n",
         "normalize_newlines, phone2numeric_v2 as phone2numeric\n"),
    ]
    for name, old, new in replacements:
        path = tree / name
        source = path.read_text()
        if old not in source:
            raise ValueError(f"expected the pinned helper reference in {name}")
        path.write_text(source.replace(old, new))
    subprocess.run(suite, cwd=tree, env=env, check=True)
    consumer = tree / "django/utils/stale_consumers.py"
    if consumer.exists():
        raise ValueError("unexpected consumer on isolated branch A")
    for label, contents, error in [
        ("isolated A", None, "No module named 'django.utils.stale_consumers'"),
        ("combined with stale import", CONSUMER.replace("phone2numeric_v2", "phone2numeric"),
         "cannot import name 'phone2numeric'"),
        ("combined with adapted import", CONSUMER, None),
    ]:
        if contents is not None:
            consumer.write_text(contents)
        result = subprocess.run([sys.executable, "-c", ORACLE], cwd=tree, env=env,
                                capture_output=True, text=True)
        if error is None and result.returncode != 0:
            raise RuntimeError(result.stderr)
        if error and (result.returncode == 0 or error not in result.stderr):
            raise RuntimeError(f"{label}: expected {error!r}, got {result.stderr!r}")
        print(f"{label}: {error or 'oracle and reuse passed'}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("django_git", help="local Django Git repository containing the frozen SHA")
    with tempfile.TemporaryDirectory() as tmp:
        run(parser.parse_args().django_git, Path(tmp))
