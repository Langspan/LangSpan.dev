import re

from ._common import _pattern_ratchet_check, _tighten_pattern_table

WALL_CLOCK = "scripts/ratchets/wall-clock.tsv"
WALL_CLOCK_OWNERS = ("src/store.rs",)
_WALL_CLOCK = re.compile(r"\bSystemTime\s*::\s*now\s*\(")


def _wall_clock_check(ws):
    return _pattern_ratchet_check(
        ws,
        _WALL_CLOCK,
        WALL_CLOCK_OWNERS,
        WALL_CLOCK,
        "SystemTime::now",
        "Use Instant or crate::time::clock::now_ms for deadlines, and crate::store::wall_now_ms for ages shown to people",
    )


def wall_clock_failures(ws):
    return _wall_clock_check(ws)[0]


def tighten_wall_clock(root):
    _tighten_pattern_table(root, _WALL_CLOCK, WALL_CLOCK_OWNERS, WALL_CLOCK)


TIGHTEN = {WALL_CLOCK: tighten_wall_clock}


def run(ws, root):
    return _wall_clock_check(ws)
