# gate-checks

`gate-checks` runs the landing gate's checks as one binary:

- `gate-checks tier1`: the landing gate's Tier 1 (`scripts/land-gate.sh tier1`): it picks the checks the changed paths need, runs them in parallel lanes within 59 seconds, refuses a landing while `main` has an open main-red issue unless it is an exact revert, and records the test-integrity findings. `tier1 --plan PATH...` prints the lanes it would run; `land-target` prints `.langspan/land.json`'s `REMOTE/BRANCH`.
- `gate-checks ratchets (--check [ROOT] | --tighten (FILE... | --all) [--root ROOT] | --record FILE... [--root ROOT])`
- `gate-checks content [--committed] --blocklist FILE [--text-env NAME]... TREE`, or `--entry PHRASE` to make a blocklist entry.
- `gate-checks pr-title --title-env NAME [--base REV]` checks that a pull request's title is a Conventional Commit (and carries `!` when a commit in it is breaking). Content runs it: main squash-merges, so the title is the commit release-please reads.
- The docs and repository checks Tier 1 and CI run: `gen-docs`, `claims`, `knowledge-check`, `model-refs`, `skill-size`, `fixed-sleeps`, `test-deadlines`, `advisory-ignores`, `wire-fields`, `doc-read-set`, `experiment-ledger` and `github-drift`. Each takes the arguments of the Python script it replaced.

`scripts/gate-checks.sh SUBCOMMAND ARGS...` builds the binary from the checkout it is in, caches it by a hash of its sources (`LANGSPAN_GATE_CHECKS_CACHE`, else the user's cache directory), and runs it; `--binary` prints its path. `scripts/check.sh`, `scripts/land-gate.sh`, `.config/nextest.toml` and the workflows run it that way, so the gate runs the base checkout's checks. To run it by hand:

```sh
cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check .
```

Nothing lowers the ratchets on a schedule. By hand, from the top of the checkout, `ratchets --tighten --all` lowers the baselines and tables it owns under `scripts/ratchets/`. It leaves `test-deadlines.tsv` alone; `test-deadlines tests --tighten` lowers that one. Run both.

## Tests

It replaced `scripts/ratchets.py` and `scripts/content-check.py`, which are deleted. `tests/golden.rs` replays every case the parity suite compared against them, with the outputs they gave:

- each planted ratchet case, with its tree, Git state, arguments, and the tree after `--record` or `--tighten`;
- the lexer fixtures under `tests/fixtures/` and the word-boundary neighbours;
- the planted content trees, blocklists and environment.

The messages that named the Python scripts now name this binary; that renaming is the only change to the captured outputs.

### Case files

Each `tests/golden/*.cases` file starts with its numbered `blob`s: file contents, arguments and expected output. The cases follow. A case names its tree, then its Git state, lists, arguments and environment, then the expected `code`, `stdout` and `stderr`, each by blob number.

- `from previous DIGEST` starts from the tree of the case above, before that case ran. `DIGEST` is of the case's own whole tree. Without this line, the tree starts empty.
- `file MODE BLOB PATH` (`x` when executable, else `-`) and `link BLOB PATH` add or replace an entry. `gone PATH` removes one. `dir PATH` is only written for an empty directory.
- In a `copied` case the tree after the run is compared too. `after-file`, `after-link`, `after-dir` and `after-gone` say how it differs from the tree before the run. With none of them, the run must leave the tree as it was.

A change to one case's tree reaches the cases below it that say `from previous`. Each of them fails until its digest is changed too, so the diff shows every case the change reaches. The failure prints the new digest. Before you copy it, check that the case still holds what it tests: a case that expects success passes on an empty tree too. A line that changes nothing is refused.

## Known behavior

**Unicode version.** The `regex` crate pinned here (regex-syntax 0.8.12) classifies characters by Unicode 16.0, so characters assigned in Unicode 14.0 or later are letters or numbers to `\w` and word boundaries.

**`content` needs `--blocklist`.** `gate-checks content` exits 2 without `--blocklist FILE`, so the blocklist always comes from the checkout whose checker runs, never from the tree being checked.

**Unsupported regular-expression syntax.** The tool translates each pattern, written in Python's syntax, before compiling it with the `regex` crate. It refuses syntax the translation does not model rather than guess:

- flag removal `(?-i)`, and scoped flags `(?i:...)`;
- `\p{...}` and named groups under `(?i)`;
- `\S`, `\b` or `\B` inside a class;
- `--`, `&&`, `~~` or an unescaped `[` inside a class.

A unit test translates every pattern in the tool.
