# gate-checks

`gate-checks` runs the landing gate's checks as one binary:

- `gate-checks tier1`: the landing gate's Tier 1 (`scripts/land-gate.sh tier1`): it picks the checks the changed paths need, runs them in parallel lanes within 59 seconds, refuses a landing while `main` has an open main-red issue unless it is an exact revert, and records the test-integrity findings. `tier1 --plan PATH...` prints the lanes it would run; `land-target` prints `.langspan/land.json`'s `REMOTE/BRANCH`.
- `gate-checks ratchets (--check | --tighten) [ROOT]` counts what `scripts/ratchets/counters.tsv` limits, and refuses growth and the hard bans.
- `gate-checks content [--committed] --blocklist FILE [--text-env NAME]... TREE`, or `--entry PHRASE` to make a blocklist entry.
- `gate-checks pr-title --title-env NAME [--base REV]` checks that a pull request's title is a Conventional Commit (and carries `!` when a commit in it is breaking). Content runs it: main squash-merges, so the title is the commit release-please reads.
- The docs and repository checks Tier 1 and CI run: `gen-docs`, `claims` and `advisory-ignores`. Each takes the arguments of the Python script it replaced.

`scripts/gate-checks.sh SUBCOMMAND ARGS...` builds the binary from the checkout it is in, caches it by a hash of its sources (`LANGSPAN_GATE_CHECKS_CACHE`, else the user's cache directory), and runs it; `--binary` prints its path. `scripts/check.sh`, `scripts/land-gate.sh`, `.config/nextest.toml` and the workflows run it that way, so the gate runs the base checkout's checks. To run it by hand:

```sh
cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check .
```

Nothing lowers the ratchets on a schedule. By hand, from the top of the checkout, `ratchets --tighten` lowers the rows of `scripts/ratchets/counters.tsv` to what is left.

## Tests

`tests/planted.rs` and `tests/content.rs` hold the proof of each check: a clean tree that must pass, and one planted break per check that must fail and name its place and the fix.

## Known behavior

**`content` needs `--blocklist`.** `gate-checks content` exits 2 without `--blocklist FILE`, so the blocklist always comes from the checkout whose checker runs, never from the tree being checked.
