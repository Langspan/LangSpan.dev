import os
from pathlib import Path
import re
from runpy import run_path
import sys


GENERATED = (
    "README.md", "docs/claims.json", "docs/feature-map.json", "docs/feature-map.md",
    "docs/tables/readme-result.txt", "docs/usage/mcp.md", "docs/usage/retries-and-recovery.md",
    "docs/adr/0037-protocol-capabilities.md", "crates/langspan-core/src/protocol.rs", "scripts/gen-docs.py",
    "docs/evidence/k1-private-decision/results.md", "docs/evidence/k1-shared-checkout-n10/results.md",
    "docs/tables/mcp-tools", "docs/tables/capabilities", "fixtures/event-types",
)
ROWS = (r"(docs/tables/(mcp-tools|capabilities)|fixtures/event-types)/[^/]+[.]txt",)
MODEL_READMES = (
    "docs/evidence/models/lease-ownership/README.md", "docs/evidence/models/stale-agent-recovery/README.md",
    "docs/evidence/models/conflicting-edits/README.md", "docs/evidence/models/concurrent-landing-and-promotion/README.md",
)
REQUIRED = {
    "generated-docs": GENERATED,
    "langspan::adr_numbers": ("docs/adr", "docs/adr/README.md"),
    "langspan::demo": ("README.md", "docs/quickstart.md"),
    "langspan::install_script": ("README.md", "docs/install.md", "docs/security/threat-model.md",
                                ".github/workflows/release.yml"),
    "langspan::protocol_conformance": ("docs/protocol/README.md", "docs/adr/0043-coordination-protocol.md",
                                      "docs/protocol/vectors", "docs/protocol/schema"),
    "langspan::formal_model_sources": ("scripts/model-refs.py", *MODEL_READMES),
    "langspan::claims": (
        "README.md", "docs/claims.json", "scripts/claims.py",
        "docs/evidence/k1-private-decision/README.md", "docs/evidence/k1-shared-checkout-n10/README.md",
    ),
    "langspan::engineering_knowledge": (
        "scripts/knowledge-check.py", "scripts/test-integrity.py", "scripts/experiment-ledger.py",
        "scripts/land-tier1.py", "tests/test_integrity.py",
        "benchmarks/skills/cases.json",
        "benchmarks/skills/test_run.py", "benchmarks/skills/run.py", "benchmarks/skills/summary.py",
        "benchmarks/skills/outcomes", "benchmarks/skills/outcomes/test_fixtures.py", "benchmarks/skills/outcomes/fixtures.py",
        "benchmarks/skills/outcomes/executor.py",
    ),
    "langspan::readme_and_agent_docs": (
        "README.md", "docs/install.md", "docs/usage/set-up-in-one-command.md",
    ),
    "langspan::tool_count_in_docs": GENERATED + (
        "src/cli/run/option_table.rs", "src/cli/live.rs", "src/dashboard/dashboard.html", "docs/reference/cli.md",
        "scripts/gen-docs", "scripts/gen-docs/test_gen_docs.py",
    ),
    "langspan::versions_in_docs": (
        "src/store.rs", "CHANGELOG.md", "docs/IMPLEMENTATION_STATUS.md", "release-please-config.json",
        "docs/security/threat-model.md", "docs/usage.md", "docs/usage",
    ),
}
OPTIONAL = {
    "langspan::engineering_knowledge": (
        "docs/engineering.md", "docs/engineering-standard.md", "docs/engineering/catalog.md",
        "docs/engineering/sources.md", "docs/engineering/coverage.md", "docs/engineering/examples.md",
        ".agents/skills", ".claude/skills",
    ),
}
MEMBERS = {
    "generated-docs": ROWS,
    "langspan::adr_numbers": (r"docs/adr/[^/]+[.]md",),
    "langspan::protocol_conformance": (r"docs/protocol/(schema|vectors)/[^/]+[.]json",),
    "langspan::engineering_knowledge": (r"[.]agents/skills/[^/]+/SKILL[.]md", r"[.]claude/skills/[^/]+"),
    "langspan::tool_count_in_docs": ROWS + (r".*[.]md", r"scripts/gen-docs/test_[^/]+[.]py"),
    "langspan::versions_in_docs": (r"docs/(security/threat-model|usage)(/[^/]+[.]md)?",),
}


def sandbox(reader, command):
    root = Path.cwd()
    policy = Path(__file__).resolve().parents[1]
    args = ["/usr/bin/sandbox-exec", "-D", f"ROOT={root}"]
    profile = ["(version 1)", "(allow default)"]
    if policy != root:
        args.extend(["-D", f"POLICY={policy}"])
        profile.append('(deny file-read* file-write* (subpath (param "POLICY")))')
    profile.extend(['(deny file-read* file-write* (subpath (param "ROOT")))',
                    '(allow file-read-metadata (require-all (subpath (param "ROOT")) (vnode-type DIRECTORY)))'])
    if reader in ("langspan::engineering_knowledge", "langspan::readme_and_agent_docs", "langspan::tool_count_in_docs"):
        profile.append('(allow file-read-metadata (subpath (param "ROOT")))')

    def allow(filter_type, value):
        name = f"INPUT{len(profile)}"
        args.extend(["-D", f"{name}={value}"])
        profile.append(f'(allow file-read* ({filter_type} (param "{name}")))')

    def allow_input(relative):
        path = root / relative
        if Path(relative).is_absolute() or path.resolve(strict=True) != path:
            raise ValueError(f"{relative} resolves to another input; review its read set")
        allow("literal", path)

    for relative in REQUIRED[reader]:
        allow_input(relative)
    for relative in OPTIONAL.get(reader, ()):
        if os.path.lexists(root / relative):
            allow_input(relative)
    if reader == "langspan::formal_model_sources":
        rust_transitions = run_path(str(policy / "scripts/model-refs.py"))["rust_transitions"]
        sources = {source for readme in MODEL_READMES for source, _ in rust_transitions(root / readme)}
        for source in sorted(sources):
            allow_input(source)
    for pattern in MEMBERS.get(reader, ()):
        allow("regex", "^" + re.escape(str(root)) + "/(" + pattern + ")$")
    if reader == "langspan::tool_count_in_docs":
        profile.append('(allow file-read-data (require-all (subpath (param "ROOT")) (vnode-type DIRECTORY)))')
    if reader == "langspan::demo":
        allow("literal", Path(os.environ["NEXTEST_BIN_EXE_langspan"]).resolve(strict=True))
    if "LLVM_PROFILE_FILE" in os.environ:
        profiles = re.escape(str(root / "target/llvm-cov-target")) + "/[^/]+[.]profraw$"
        args.extend(["-D", f"PROFILES=^{profiles}"])
        profile.append('(allow file-read* file-write* (regex (param "PROFILES")))')
    if reader == "langspan::protocol_conformance" and "LANGSPAN_UPDATE_GOLDEN" in os.environ:
        args.extend(["-D", "VECTORS=^" + re.escape(str(root)) + "/docs/protocol/vectors/[^/]+[.]json$"])
        profile.append('(allow file-write-data (regex (param "VECTORS")))')
    if reader == "generated-docs":
        allow("literal", policy / "scripts/gen-docs.py")
    else:
        allow("literal", Path(command[0]).resolve(strict=True))
    os.execv(args[0], [*args, "-p", "\n".join(profile), *command])


if __name__ == "__main__":
    try:
        if sys.argv[1] == "--generated-docs":
            sandbox("generated-docs", [sys.executable, "-I", "-B", str(Path(__file__).with_name("gen-docs.py")),
                                       "--check", "--root", "."])
        else:
            sandbox(os.environ["NEXTEST_BINARY_ID"], sys.argv[1:])
    except (OSError, KeyError, ValueError) as error:
        sys.exit(f"doc-read-set: {error}")
