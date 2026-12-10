# gate-checks

`gate-checks` runs the ratchet and content checks of the landing gate as one binary:

- `gate-checks ratchets (--check [ROOT] | --tighten (FILE... | --all) [--root ROOT] | --record FILE... [--root ROOT])`
- `gate-checks content [--committed] --blocklist FILE [--text-env NAME]... TREE`, or `--entry PHRASE` to make a blocklist entry.

`scripts/land-tier1.py` builds the binary from the base checkout and caches it by a hash of its sources. `scripts/check.sh`, `scripts/land-gate.sh`, `.github/workflows/content.yml` and `.github/workflows/ratchet-tighten.yml` build it through the same cached build. To run it by hand:

```sh
cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check .
```

## Tests

It replaced `scripts/ratchets.py` and `scripts/content-check.py`, which are deleted. `tests/golden.rs` replays every case the parity suite compared against them, with the outputs they gave:

- each planted ratchet case, with its tree, Git state, arguments, and the tree after `--record` or `--tighten`;
- the lexer fixtures under `tests/fixtures/` and the word-boundary neighbours;
- the planted content trees, blocklists and environment.

The cases live under `tests/golden/`. The messages that named the Python scripts now name this binary; that renaming is the only change to the captured outputs.

## Known behavior

**Unicode version.** The `regex` crate pinned here (regex-syntax 0.8.12) classifies characters by Unicode 16.0, so characters assigned in Unicode 14.0 or later are letters or numbers to `\w` and word boundaries.

**`content` needs `--blocklist`.** `gate-checks content` exits 2 without `--blocklist FILE`, so the blocklist always comes from the checkout whose checker runs, never from the tree being checked.

**Unsupported regular-expression syntax.** The tool translates each pattern, written in Python's syntax, before compiling it with the `regex` crate. It refuses syntax the translation does not model rather than guess:

- flag removal `(?-i)`, and scoped flags `(?i:...)`;
- `\p{...}` and named groups under `(?i)`;
- `\S`, `\b` or `\B` inside a class;
- `--`, `&&`, `~~` or an unescaped `[` inside a class.

A unit test translates every pattern in the tool.
