# gate-checks

`gate-checks` runs the Tier 1 ratchet and content checks as one binary:

- `gate-checks ratchets` matches `scripts/ratchets.py`.
- `gate-checks content` matches `scripts/content-check.py`.

`scripts/land-tier1.py` builds the binary from the base checkout and caches it by a hash of its sources. Without this directory, Tier 1 runs the Python scripts.

The Python scripts remain the reference. `scripts/ratchets/parity_gate_checks.py` compares the two on planted cases and on the real tree. `tests/ratchets.rs` runs that comparison.

## Known differences from the Python checks

**Unicode version.** Python's `re` classifies characters by the interpreter's Unicode database:

- Python 3.9 uses Unicode 13.0.
- Python 3.14 uses Unicode 16.0.

The `regex` crate pinned here (regex-syntax 0.8.12) uses Unicode 16.0, whatever Python is installed. This affects characters assigned in Unicode 14.0 or later: Python 3.9 treats them as unassigned, so they are neither letters nor numbers. With such a Python, `gate-checks` can differ from the Python script in two ways:

- It can miss a hit next to such a character, for example a key-shaped string after a letter added in Unicode 14.0. Python sees a word boundary there and `gate-checks` does not.
- It can match a different span with `\w`.

Case-insensitive matching of those characters can differ in the same way. With Python 3.14 or another Unicode 16.0 interpreter, both read the same database. There is no Python version requirement; the parity suite plants only characters both versions agree on.

**`content` needs `--blocklist`.** `content-check.py` falls back to the blocklist beside the script. `gate-checks content` exits 2 without `--blocklist FILE`, so the blocklist always comes from the checkout whose checker runs, never from the tree being checked.

**Unsupported regular-expression syntax.** The tool translates each Python pattern before compiling it with the `regex` crate. It refuses syntax the translation does not model rather than guess:

- flag removal `(?-i)`, and scoped flags `(?i:...)`;
- `\p{...}` and named groups under `(?i)`;
- `\S`, `\b` or `\B` inside a class;
- `--`, `&&`, `~~` or an unescaped `[` inside a class.

A unit test translates every pattern in the tool.
