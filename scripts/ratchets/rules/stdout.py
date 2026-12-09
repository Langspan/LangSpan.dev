import re

from ._common import _pattern_ratchet_check, _tighten_pattern_table

STDOUT_ALLOWLIST = "scripts/ratchets/stdout.tsv"
STDOUT_OWNERS = ("src/cli/",)
_STDOUT_WRITE = re.compile(r"\b(?:print|println)\s*!|\bstdout\s*\(\s*\)")


def _stdout_check(ws):
    return _pattern_ratchet_check(
        ws,
        _STDOUT_WRITE,
        STDOUT_OWNERS,
        STDOUT_ALLOWLIST,
        "stdout output",
        "Write logs to stderr with crate::text::log_line::log_json for a JSON record or log_text for a "
        "plain line, and keep stdout for CLI and protocol output under src/cli/",
    )


def stdout_failures(ws):
    return _stdout_check(ws)[0]


def tighten_stdout(root):
    _tighten_pattern_table(root, _STDOUT_WRITE, STDOUT_OWNERS, STDOUT_ALLOWLIST)


TIGHTEN = {STDOUT_ALLOWLIST: tighten_stdout}


def run(ws, root):
    return _stdout_check(ws)
