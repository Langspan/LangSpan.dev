import re

from ._common import _pattern_ratchet_failures

STDOUT_ALLOWLIST = "scripts/ratchets/stdout.tsv"
STDOUT_OWNERS = ("src/cli/",)
_STDOUT_WRITE = re.compile(r"\b(?:print|println)\s*!|\bstdout\s*\(\s*\)")


def stdout_failures(ws):
    return _pattern_ratchet_failures(
        ws,
        _STDOUT_WRITE,
        STDOUT_OWNERS,
        STDOUT_ALLOWLIST,
        "stdout output",
        "Write logs to stderr with crate::text::log_line::log_json for a JSON record or log_text for a "
        "plain line, and keep stdout for CLI and protocol output under src/cli/",
    )


def run(ws, root):
    return stdout_failures(ws), []
