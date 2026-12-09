import os

from ._common import RatchetError

SCRIPTS_OWNERS = "scripts/ratchets/scripts-owners.tsv"


def load_scripts_owners(root):
    """(ceiling, {path: (owner, consumer_file_or_None)}) from SCRIPTS_OWNERS, or None when absent."""
    table = os.path.join(root, SCRIPTS_OWNERS)
    if not os.path.isfile(table):
        return None
    ceiling, rows = None, {}
    with open(table, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            fields = line.rstrip("\n").split("\t")
            at = f"{SCRIPTS_OWNERS}:{number}"
            if fields[0] == "ceiling":
                if len(fields) != 2 or not fields[1].isdigit():
                    raise RatchetError(
                        f"{at}: expected `ceiling\\tN`, tab-separated; got {line.rstrip()!r}"
                    )
                if ceiling is not None:
                    raise RatchetError(f"{at}: duplicate ceiling row")
                ceiling = int(fields[1])
                continue
            if len(fields) == 3 and fields[2].strip() == "manual":
                raise RatchetError(
                    f"{at}: {fields[0]} is run by hand; name the doc that tells a person to run it: "
                    f"`scripts/NAME\\tOWNER\\tmanual\\tDOC`"
                )
            if len(fields) == 3:
                path, owner, consumer = fields
                doc = None
            elif len(fields) == 4 and fields[2] == "manual":
                path, owner, consumer, doc = fields
            else:
                raise RatchetError(
                    f"{at}: expected `scripts/NAME\\tOWNER\\tCONSUMER` or "
                    f"`scripts/NAME\\tOWNER\\tmanual\\tDOC`, tab-separated; got {line.rstrip()!r}"
                )
            parts = path.split("/")
            if len(parts) != 2 or parts[0] != "scripts" or not parts[1] or parts[1].startswith("."):
                raise RatchetError(
                    f"{at}: expected a direct child of scripts/ (scripts/NAME); got {path!r}"
                )
            owner, consumer = owner.strip(), consumer.strip()
            doc = doc.strip() if doc is not None else None
            if not owner or not consumer or (doc is not None and not doc):
                raise RatchetError(f"{at}: owner and consumer must be non-empty; got {line.rstrip()!r}")
            consumer_file = doc if consumer == "manual" else consumer
            if consumer_file is not None and (
                os.path.isabs(consumer_file) or ".." in consumer_file.split("/")
            ):
                raise RatchetError(
                    f"{at}: consumer must be a repository-relative path; got {consumer_file!r}"
                )
            if path in rows:
                raise RatchetError(f"{at}: duplicate scripts/ owner row {path!r}")
            rows[path] = (owner, consumer_file)
    if ceiling is None:
        raise RatchetError(f"{SCRIPTS_OWNERS}: missing required `ceiling\\tN` row")
    return ceiling, rows


def _scripts_entries(root):
    scripts_dir = os.path.join(root, "scripts")
    entries = {}
    if os.path.isdir(scripts_dir):
        for entry in sorted(os.listdir(scripts_dir)):
            if not entry.startswith(".") and entry != "__pycache__":
                entries[f"scripts/{entry}"] = entry
    return entries


def _scripts_owners_check(root):
    """(failures, improvements) for scripts/ ownership rows, consumer references and entry ceiling."""
    loaded = load_scripts_owners(root)
    if loaded is None:
        return [], []
    ceiling, rows = loaded
    entries = _scripts_entries(root)
    failures, improvements = [], []
    count = len(entries)
    if count > ceiling:
        failures.append(
            f"scripts/ has {count} entries, {ceiling} allowed; fold new tooling into an "
            "existing script or retire one before adding to scripts/"
        )
    elif count < ceiling:
        improvements.append(
            f"{SCRIPTS_OWNERS}: scripts/ has {count} entries, ceiling {ceiling}; "
            f"run `python3 -I -B scripts/ratchets.py --tighten {SCRIPTS_OWNERS}`"
        )
    for path in sorted(set(entries) - set(rows)):
        failures.append(
            f"{path}: no owner row; add it to {SCRIPTS_OWNERS} with its owner and the file that runs it"
        )
    for path in sorted(set(rows) - set(entries)):
        failures.append(
            f"{SCRIPTS_OWNERS}: {path} does not exist; remove its row and lower the ceiling"
        )
    consumer_cache = {}
    for path in sorted(set(entries) & set(rows)):
        _, consumer = rows[path]
        if consumer is None:
            continue
        if consumer == path or consumer.startswith(path + "/"):
            failures.append(
                f"{path}: consumer {consumer} cannot be inside {path}; "
                f"point {SCRIPTS_OWNERS} to an external caller"
            )
            continue
        full = os.path.join(root, consumer)
        if not os.path.isfile(full):
            failures.append(
                f"{path}: consumer {consumer} does not exist; "
                f"point {SCRIPTS_OWNERS} to the file that runs it or delete the unused script"
            )
            continue
        if consumer not in consumer_cache:
            with open(full, encoding="utf-8", errors="replace") as fh:
                consumer_cache[consumer] = fh.read()
        name = entries[path]
        if name not in consumer_cache[consumer]:
            failures.append(
                f"{path}: consumer {consumer} does not mention {name}; "
                f"point {SCRIPTS_OWNERS} to the file that runs it or delete the unused script"
            )
    return failures, improvements


def scripts_owners_failures(root):
    return _scripts_owners_check(root)[0]


def tighten_scripts_owners(root):
    """Lower the ceiling row of SCRIPTS_OWNERS to the current scripts/ entry count, never raising it."""
    loaded = load_scripts_owners(root)
    if loaded is None:
        raise RatchetError(f"{SCRIPTS_OWNERS}: file not found")
    ceiling, _ = loaded
    new = min(ceiling, len(_scripts_entries(root)))
    table = os.path.join(root, SCRIPTS_OWNERS)
    with open(table, encoding="utf-8") as f:
        rows = f.read().split("\n")
    for at, row in enumerate(rows):
        if row.strip() and not row.startswith("#") and row.split("\t")[0] == "ceiling":
            rows[at] = f"ceiling\t{new}"
    with open(table, "w", encoding="utf-8") as f:
        f.write("\n".join(rows))


TIGHTEN = {SCRIPTS_OWNERS: tighten_scripts_owners}


def run(ws, root):
    return _scripts_owners_check(root)
