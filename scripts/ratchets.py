#!/usr/bin/env python3
"""Architecture ratchets: file size, function length, module dependencies,
public surface and unchecked indexing of the Rust workspace. See
docs/engineering-standard.md#organic-engineering.

    python3 -I -B scripts/ratchets.py --check [ROOT]
    python3 -I -B scripts/ratchets.py --tighten (FILE... | --all) [--root ROOT]
    python3 -I -B scripts/ratchets.py --record FILE... [--root ROOT]

Each measured file may have a baseline, scripts/ratchets/baseline/<file>.tsv,
with tab-separated rows: `lines N`, `pub N`, `index N`, `slice N` (the last
three summed per crate), `fn NAME N`, `fields STRUCT N` (the `pub` fields of
`struct STRUCT` in that file; a row is only ever added by hand) and, in a
module's root file of the
`langspan` crate, `edge MODULE`. In that crate each namespace of
scripts/ratchets/namespaces.tsv (a top-level module of src/), and each file with
a role, is a node; paths through `crate::`, `super::`, `self::`, child modules
and lib.rs's compatibility aliases name nodes, and an edge row may name a node
or an alias. An edge in a cycle, pointing outward, between namespaces of one
layer without an `allow` row, outside an `only` list or from a pipeline file to
an adapter beside it fails without an edge row; so does a top-level file that
isn't a namespace, one docs/architecture.md's module map table doesn't place
in its layer (as a namespace, or named in the Holds cell of a namespace of the
same layer while it waits to move), a file deeper than
src/<namespace>/<sub>/<file>.rs and an alias nothing uses. A crate's fn and closure return types `-> Result<T, String>`
may not outnumber its row `CRATE N` in scripts/ratchets/string-errors.tsv
(no row allows none), and a crate's fn signatures with a `workspace_id: &str`
or `session_id: &str` parameter its row in scripts/ratchets/str-ids.tsv (no
row: not measured); run `--tighten scripts/ratchets/string-errors.tsv` or
`--tighten scripts/ratchets/str-ids.tsv` when a count shrinks. A removed
compatibility alias listed in scripts/ratchets/lib-aliases.tsv reports
`improved:` and `--tighten scripts/ratchets/lib-aliases.tsv` removes its row. A crate's
production lint suppression attributes (`#[allow(...)]`, `#![allow(...)]`,
`#[expect(...)]`, `#![expect(...)]`, plus `allow(...)`/`expect(...)` inside
`#[cfg_attr(PRED, ...)]` or `#![cfg_attr(PRED, ...)]` for any predicate other
than bare `test`, counted once per suppression attribute even when listing
multiple lints) may not outnumber its row `CRATE N` in
scripts/ratchets/suppressions.tsv (no row allows none); run `--tighten
scripts/ratchets/suppressions.tsv` to lower a row after removing suppressions.
The crate rows count production code in `src/` and `crates/*/src/` only. Test
code (`#[cfg(test)]` items and the test modules they load, `cfg_attr(test, ...)`
suppressions, and every `.rs` file under `tests/` and `benches/`, the crates'
included, fixtures excepted) has one
row of its own, `tests N`: test helpers may suppress lints like `dead_code`
that production code must fix, but no more of them than today. The scanner is lexical, not a Rust
parser; it is exact for rustfmt-formatted code.

Comment lines are the exception: scripts/ratchets/comments.tsv caps them per
kind (`rs`, `rs-doc`, `js`, `mjs`, `ts`, `py`, `sh`, and `html` for the
JavaScript in an HTML page's `<script>` elements) over every file
`git ls-files` lists, tests included, except fixtures, fuzz corpora, vendored
code and docs/evidence/ (ADR 0064). `// SAFETY:` comments, shebangs, SPDX
lines, tool directives with a reason and the dashboard page's
`/*langspan:NAME*/` splice markers don't count. `--tighten` on that file
lowers each row to its count.

Catch-all registries are capped in scripts/ratchets/registries.tsv with
tab-separated rows `PATH METRIC N`: `mcp_tool_names` (literal `"langspan_`
substrings in src/mcp.rs), `host_literals` (production `Host {` struct literals
in src/swarm/hosts.rs, excluding declarations and `#[cfg(test)]`),
`vendor_match_arms` (`Self::Variant` and `Vendor::Variant` in `match` arm heads
inside `impl Vendor` in src/install.rs), `check_rule_calls` (rule calls written
directly into `check()` in scripts/ratchets.py: `failures +=` and `failures,
improvements = failures + ..., improvements + ...`; `RULE_ORDER` and
`_load_rules` guard rule removal), `role_and_allow_rows`
(`role` and `allow` rows parsed like namespaces.tsv) and `non_blank_lines`
(non-blank lines in tests/support/mod.rs). Rising above a ceiling or deleting a
watched file fails `--check`; dropping below reports `improved:` and passes,
and `--tighten scripts/ratchets/registries.tsv` lowers ceilings.

Ratchet tables enforce upper bounds: counts below a ceiling report `improved:`
and pass `--check`. `--tighten --all` lowers every baseline under
scripts/ratchets/baseline/ and every tightenable table under scripts/ratchets/
(`comments.tsv`, `lib-aliases.tsv`, `registries.tsv`, `restricted-apis.tsv`,
`scripts-owners.tsv`, `src-top-level.tsv`, `stdout.tsv`, `str-ids.tsv`,
`string-errors.tsv`, `suppressions.tsv`, `test-bin-writes.tsv`,
`test-exec-modes.tsv`, `wall-clock.tsv`). Nightly,
`.github/workflows/ratchet-tighten.yml` runs `--tighten --all` and
`scripts/test-deadlines.py tests --tighten` (for `test-deadlines.tsv`) on
`trunk` and opens or updates a pull request against `trunk`.
`scripts/fixed-sleeps.tsv` stays manual.
"""
import importlib.util
import os
import sys
import types

MAX_FILE_LINES = 1500
MAX_FN_LINES = 150
BASELINE_DIR = os.path.join("scripts", "ratchets", "baseline")
FIX = (
    "split it, or justify the growth in the pull request and run "
    "`python3 -I -B scripts/ratchets.py --record {path}`"
)
TIGHTEN = "run `python3 -I -B scripts/ratchets.py --tighten {path}`"
COUNTS = {
    "pub": ("pub items", "Make the new items pub(crate) or private"),
    "index": ("index expressions", "Use `.get(i)` and handle the missing element"),
    "slice": ("slice expressions", "Use `.get(a..b)` and handle the missing range"),
}


_RULES_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ratchets", "rules")
_RULE_PKG = f"_ratchet_rules_{id(globals())}"
RULE_ORDER = (
    "src_top_level",
    "lib_aliases",
    "scripts_owners",
    "restricted_apis",
    "exec_modes",
    "wall_clock",
    "stdout",
    "stderr_json",
    "network",
    "ceilings",
    "suppressions",
    "comments",
    "registries",
)


def _load_module(name, path):
    spec = importlib.util.spec_from_file_location(f"{_RULE_PKG}.{name}", path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _export(mod, skip=()):
    for attr, val in vars(mod).items():
        if not attr.startswith("__") and attr not in skip and not isinstance(val, types.ModuleType) and attr not in globals():
            globals()[attr] = val


def _load_rules():
    pkg = types.ModuleType(_RULE_PKG)
    pkg.__path__ = [_RULES_DIR]
    sys.modules[_RULE_PKG] = pkg
    _export(_load_module("_common", os.path.join(_RULES_DIR, "_common.py")))
    names = [f[:-3] for f in os.listdir(_RULES_DIR) if f.endswith(".py") and not f.startswith("_")]
    missing = [name for name in RULE_ORDER if name not in names]
    if missing:
        listed = ", ".join(missing)
        raise RatchetError(
            f"scripts/ratchets/rules: missing rule(s) listed in RULE_ORDER: {listed}; "
            "restore the missing module file(s) under scripts/ratchets/rules/"
        )
    order = {name: i for i, name in enumerate(RULE_ORDER)}
    names.sort(key=lambda name: (order.get(name, len(order)), name))
    loaded = []
    for name in names:
        mod = _load_module(name, os.path.join(_RULES_DIR, f"{name}.py"))
        _export(mod, skip=("run", "TIGHTEN"))
        loaded.append(mod)
    return tuple(loaded)


_RULES = _load_rules()


class Baseline:
    def __init__(self, lines=None, pub=0, fns=None, edges=None, index=0, slice=0, fields=None):
        self.lines, self.pub, self.index, self.slice = lines, pub, index, slice
        self.fns = dict(fns or {})
        self.fields = dict(fields or {})
        self.edges = set(edges or ())

    def empty(self):
        counts = any(getattr(self, m) for m in COUNTS)
        return self.lines is None and not counts and not self.fns and not self.edges and not self.fields

    def dump(self):
        rows = []
        if self.lines is not None:
            rows.append(f"lines\t{self.lines}")
        rows += [f"{m}\t{getattr(self, m)}" for m in COUNTS if getattr(self, m)]
        rows += [f"fn\t{n}\t{v}" for n, v in sorted(self.fns.items())]
        rows += [f"fields\t{n}\t{v}" for n, v in sorted(self.fields.items())]
        rows += [f"edge\t{m}" for m in sorted(self.edges)]
        return "".join(r + "\n" for r in rows)


def _baseline_path(root, path):
    return os.path.join(root, BASELINE_DIR, path + ".tsv")


def parse_baseline(text, where):
    b = Baseline()
    for number, line in enumerate(text.split("\n"), 1):
        if not line.strip() or line.startswith("#"):
            continue
        row = line.split("\t")
        try:
            if row[0] in ("lines", *COUNTS) and len(row) == 2:
                setattr(b, row[0], int(row[1]))
            elif row[0] == "fn" and len(row) == 3:
                b.fns[row[1]] = int(row[2])
            elif row[0] == "fields" and len(row) == 3:
                b.fields[row[1]] = int(row[2])
            elif row[0] == "edge" and len(row) == 2:
                b.edges.add(row[1])
            else:
                raise ValueError
        except ValueError:
            raise RatchetError(
                f"{where}:{number}: expected `lines N`, `pub N`, `index N`, `slice N`, "
                f"`fn NAME N`, `fields STRUCT N` or `edge MODULE`, tab-separated; got {line!r}"
            ) from None
    return b


def load_baselines(root):
    base, out = os.path.join(root, BASELINE_DIR), {}
    for here, _, files in os.walk(base):
        for f in files:
            if f.endswith(".tsv"):
                full = os.path.join(here, f)
                path = os.path.relpath(full, base)[: -len(".tsv")].replace(os.sep, "/")
                with open(full, encoding="utf-8") as fh:
                    out[path] = parse_baseline(fh.read(), os.path.relpath(full, root).replace(os.sep, "/"))
    return out


def save_baseline(root, path, baseline):
    target = _baseline_path(root, path)
    if baseline.empty():
        if os.path.exists(target):
            os.remove(target)
        return
    os.makedirs(os.path.dirname(target), exist_ok=True)
    with open(target, "w", encoding="utf-8") as f:
        f.write(baseline.dump())


def _totals(ws, baselines, metric):
    """{crate: (actual, allowed)}: a crate's allowance is the sum of its files'."""
    totals = {}
    for path, source in ws.sources.items():
        actual, allowed = totals.get(ws.crate_of[path], (0, 0))
        b = baselines.get(path)
        totals[ws.crate_of[path]] = (actual + source.count(metric), allowed + (getattr(b, metric) if b else 0))
    return totals


def check(root):
    """(failures, improvements), each a list of messages."""
    ws, baselines = Workspace(root), load_baselines(root)
    failures, improvements = [], []
    for path, source in ws.sources.items():
        b = baselines.get(path) or Baseline()
        fix, tighten = FIX.format(path=path), TIGHTEN.format(path=path)
        lines = source.production_lines()
        limit = b.lines if b.lines is not None else MAX_FILE_LINES
        if lines > limit:
            what = f"baseline {b.lines}" if b.lines is not None else f"the {MAX_FILE_LINES}-line limit"
            failures.append(f"{path}: {lines} production lines, over {what} by {lines - limit}; {fix}")
        elif b.lines is not None and lines < b.lines:
            improvements.append(f"{path}: {lines} production lines, baseline {b.lines}; {tighten}")
        fns = source.functions()
        for name, length in sorted(fns.items()):
            limit = max(b.fns.get(name, 0), MAX_FN_LINES)
            if length > limit:
                what = f"baseline {b.fns[name]}" if name in b.fns else f"the {MAX_FN_LINES}-line limit"
                failures.append(f"{path}: fn {name} is {length} lines, over {what} by {length - limit}; {fix}")
        for name, base in sorted(b.fns.items()):
            if fns.get(name, 0) < base:
                improvements.append(f"{path}: fn {name} is {fns.get(name, 0)} lines, baseline {base}; {tighten}")
        for name, base in sorted(b.fields.items()):
            count = source.pub_fields(name)
            if count is None:
                failures.append(f"{path}: no struct {name}, which its `fields` row counts; move the row "
                                "to the baseline of the file that defines it")
            elif count > base:
                failures.append(f"{path}: struct {name} has {count} pub fields, baseline {base}; make the "
                                "new fields pub(crate), with a read accessor where callers outside need one")
            elif count < base:
                improvements.append(f"{path}: struct {name} has {count} pub fields, baseline {base}; {tighten}")
    for metric, (what, how) in COUNTS.items():
        base = {p: getattr(baselines[p], metric) if p in baselines else 0 for p in ws.sources}
        for crate, (actual, allowed) in sorted(_totals(ws, baselines, metric).items()):
            grown = [
                f"{p} {s.count(metric)} (baseline {base[p]})"
                for p, s in sorted(ws.sources.items())
                if ws.crate_of[p] == crate and s.count(metric) > base[p]
            ]
            if actual > allowed:
                failures.append(
                    f"crate {crate}: {actual} {what}, baseline {allowed}, {actual - allowed} more; "
                    f"grown: {', '.join(grown)}. {how}, or justify "
                    "them in the pull request and run `python3 -I -B scripts/ratchets.py --record FILE` "
                    "for each grown file"
                )
            elif actual < allowed:
                improvements.append(
                    f"crate {crate}: {actual} {what}, baseline {allowed}; run "
                    f"`python3 -I -B scripts/ratchets.py --tighten FILE` for each file that lost {what}"
                )
    debt = ws.debt()
    for module in sorted(ws.edges()):
        path = ws.module_root(module)
        if not path:
            continue
        rows = set().union(*(baselines[p].edges for p in ws.sources if ws.module_of(p) == module and p in baselines))
        allowed = {r: ws.resolve(r.split("::"), use=False) for r in rows}
        for target, reason in sorted(debt.get(module, {}).items()):
            if target not in allowed.values():
                failures.append(
                    f"{path}: module {module} now depends on {target}, a new {reason} edge. "
                    f"Move the shared item to a lower module, or justify the edge in the pull "
                    f"request and run `python3 -I -B scripts/ratchets.py --record {path}`"
                )
        for row in sorted(r for r, node in allowed.items() if node not in debt.get(module, {})):
            improvements.append(f"{path}: edge {module} -> {row} is no longer debt; "
                                + TIGHTEN.format(path=path))
    failures += ws.layout()
    for rule in _RULES:
        grown, shrunk = rule.run(ws, root)
        failures, improvements = failures + grown, improvements + shrunk
    for path in sorted(set(baselines) - set(ws.sources)):
        improvements.append(f"{path}: no longer measured; {TIGHTEN.format(path=path)} to delete its baseline")
    return failures, improvements


def _tighten_baseline(root, path, ws, baselines):
    b = baselines.get(path)
    if path not in ws.sources:
        save_baseline(root, path, Baseline())
        return
    if b is None:
        return
    source = ws.sources[path]
    lines = source.production_lines()
    if b.lines is not None and lines < b.lines:
        b.lines = lines if lines > MAX_FILE_LINES else None
    fns = source.functions()
    for name, base in list(b.fns.items()):
        b.fns[name] = min(base, fns.get(name, 0))
        if b.fns[name] <= MAX_FN_LINES:
            del b.fns[name]
    for name, base in b.fields.items():
        count = source.pub_fields(name)
        b.fields[name] = base if count is None else min(base, count)
    for metric in COUNTS:
        actual, allowed = _totals(ws, baselines, metric)[ws.crate_of[path]]
        mine = getattr(b, metric)
        setattr(b, metric, mine - max(0, min(mine - source.count(metric), allowed - actual)))
    module = ws.module_of(path)
    debt = ws.debt().get(module, {}) if module else {}
    b.edges = {r for r in b.edges if ws.resolve(r.split("::"), use=False) in debt}
    save_baseline(root, path, b)


def tighten(root, path):
    """Lower PATH's baseline to its current numbers, never raising one."""
    for rule in _RULES:
        fn = getattr(rule, "TIGHTEN", {}).get(path)
        if fn is not None:
            fn(root)
            return
    ws, baselines = Workspace(root), load_baselines(root)
    _tighten_baseline(root, path, ws, baselines)


def tighten_all(root):
    """Lower every baseline and tighten-able table to current counts, never raising one."""
    for rule in _RULES:
        for path, fn in getattr(rule, "TIGHTEN", {}).items():
            if os.path.isfile(os.path.join(root, path)):
                fn(root)
    ws, baselines = Workspace(root), load_baselines(root)
    for path in sorted(baselines):
        _tighten_baseline(root, path, ws, baselines)


def record(root, path):
    """Set PATH's baseline to its current numbers, raising any that grew."""
    ws = Workspace(root)
    if path not in ws.sources:
        raise RatchetError(f"{path}: not a measured source file; give a path under src/ or crates/*/src/")
    source = ws.sources[path]
    lines = source.production_lines()
    module = ws.module_of(path)
    kept = (load_baselines(root).get(path) or Baseline()).fields
    counts = {n: source.pub_fields(n) for n in kept}
    save_baseline(root, path, Baseline(
        lines=lines if lines > MAX_FILE_LINES else None,
        pub=source.pub_items(),
        index=source.count("index"),
        slice=source.count("slice"),
        fns={n: v for n, v in source.functions().items() if v > MAX_FN_LINES},
        fields={n: kept[n] if counts[n] is None else counts[n] for n in kept},
        edges=set(ws.debt().get(module, {})) if module and ws.module_root(module) == path else (),
    ))


USAGE = __doc__.split("\n\n")[1]


def main(argv):
    if len(argv) < 2 or argv[1] not in ("--check", "--tighten", "--record"):
        print(f"usage:\n{USAGE}", file=sys.stderr)
        return 2
    args, root = argv[2:], "."
    if "--root" in args:
        at = args.index("--root")
        if at + 1 >= len(args):
            print("--root needs a directory", file=sys.stderr)
            return 2
        root = args[at + 1]
        del args[at : at + 2]
    try:
        if argv[1] == "--check":
            if len(args) > 1:
                print(f"usage:\n{USAGE}", file=sys.stderr)
                return 2
            failures, improvements = check(args[0] if args else root)
            for line in improvements:
                print(f"improved: {line}")
            for line in failures:
                print(f"FAILED: {line}")
            print(f"ratchets: {len(failures)} failed, {len(improvements)} can be tightened")
            return 1 if failures else 0
        if not args:
            print(f"{argv[1]} needs at least one FILE", file=sys.stderr)
            return 2
        if "--all" in args:
            if argv[1] != "--tighten" or args != ["--all"]:
                print(f"usage:\n{USAGE}", file=sys.stderr)
                return 2
            tighten_all(root)
            return 0
        for path in args:
            (tighten if argv[1] == "--tighten" else record)(root, path.replace(os.sep, "/"))
        return 0
    except (RatchetError, OSError, UnicodeDecodeError) as e:
        print(f"ratchets: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
