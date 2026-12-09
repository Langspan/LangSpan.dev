import re

from ._common import _pattern_ratchet_failures

WALL_CLOCK = "scripts/ratchets/wall-clock.tsv"
WALL_CLOCK_OWNERS = ("src/store.rs",)
_WALL_CLOCK = re.compile(r"\bSystemTime\s*::\s*now\s*\(")


def wall_clock_failures(ws):
    return _pattern_ratchet_failures(
        ws,
        _WALL_CLOCK,
        WALL_CLOCK_OWNERS,
        WALL_CLOCK,
        "SystemTime::now",
        "Use Instant or crate::time::clock::now_ms for deadlines, and crate::store::wall_now_ms for ages shown to people",
    )


def run(ws, root):
    return wall_clock_failures(ws), []
