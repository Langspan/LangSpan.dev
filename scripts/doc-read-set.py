import os
from pathlib import Path
import re
import sys


GENERATED = (
    "README.md", "docs/claims.json", "docs/feature-map.json", "docs/feature-map.md",
    "docs/tables/readme-result.txt", "docs/usage/mcp.md", "docs/usage/retries-and-recovery.md",
    "docs/adr/0037-protocol-capabilities.md", "src/protocol.rs", "scripts/gen-docs.py",
    "docs/evidence/k1-private-decision/results.md", "docs/evidence/k1-shared-checkout-n10/results.md",
    "docs/tables/mcp-tools", "docs/tables/capabilities", "fixtures/event-types",
)
ROWS = (r"(docs/tables/(mcp-tools|capabilities)|fixtures/event-types)/[^/]+[.]txt",)
REQUIRED = {
    "generated-docs": GENERATED,
    "langspan::adr_numbers": ("docs/adr", "docs/adr/README.md"),
    "langspan::demo": ("README.md", "docs/quickstart.md"),
    "langspan::install_script": ("README.md", "docs/install.md", "docs/security/threat-model.md",
                                ".github/workflows/release.yml"),
    "langspan::protocol_conformance": ("docs/protocol/README.md", "docs/adr/0043-coordination-protocol.md",
                                      "docs/protocol/vectors", "docs/protocol/schema"),
    "langspan::formal_model_sources": (
        "scripts/model-refs.py", "docs/evidence/models/lease-ownership/README.md",
        "docs/evidence/models/stale-agent-recovery/README.md", "docs/evidence/models/conflicting-edits/README.md",
        "docs/evidence/models/concurrent-landing-and-promotion/README.md",
        "src/daemon.rs", "src/daemon/prepare.rs", "src/integrate.rs", "src/landing.rs", "src/store.rs",
        "src/landing/promote.rs", "src/landing/promote/merge_back_gate.rs",
        "crates/langspan-core/src/admission.rs", "crates/langspan-core/src/checks.rs",
        "crates/langspan-core/src/checks/turn_queue.rs", "crates/langspan-core/src/lib.rs",
        "crates/langspan-core/src/notices.rs", "crates/langspan-core/src/sessions.rs",
        "crates/langspan-core/src/sessions/process.rs", "crates/langspan-core/src/shared.rs",
    ),
    "langspan::claims": (
        "README.md", "docs/claims.json", "scripts/claims.py",
        "docs/evidence/k1-private-decision/README.md", "docs/evidence/k1-shared-checkout-n10/README.md",
    ),
    "langspan::engineering_knowledge": (
        "scripts/knowledge-check.py", "scripts/test-integrity.py", "scripts/experiment-ledger.py",
        "docs/engineering.md", "docs/engineering-standard.md", "docs/engineering/catalog.md",
        "docs/engineering/sources.md", "docs/engineering/coverage.md", "docs/engineering/examples.md",
        ".agents/skills", ".claude/skills", "benchmarks/skills/cases.json",
        "benchmarks/skills/test_run.py", "benchmarks/skills/run.py", "benchmarks/skills/summary.py",
        "benchmarks/skills/outcomes", "benchmarks/skills/outcomes/test_fixtures.py", "benchmarks/skills/outcomes/fixtures.py",
        "benchmarks/skills/outcomes/executor.py",
    ),
    "langspan::readme_and_agent_docs": (
        "README.md", "AGENTS.md", "CLAUDE.md", "docs/install.md",
        "docs/usage/set-up-in-one-command.md", "docs/engineering.md", "docs/engineering-standard.md",
    ),
    "langspan::tool_count_in_docs": GENERATED + (
        "src/cli/run/option_table.rs", "src/cli/live.rs", "src/dashboard.html", "docs/reference/cli.md",
        "scripts/gen-docs", "scripts/gen-docs/test_gen_docs.py",
    ),
    "langspan::versions_in_docs": (
        "src/store.rs", "CHANGELOG.md", "docs/IMPLEMENTATION_STATUS.md", "release-please-config.json",
        "docs/security/threat-model.md", "docs/architecture.md", "docs/usage.md", "docs/usage",
    ),
}
MEMBERS = {
    "generated-docs": ROWS,
    "langspan::adr_numbers": (r"docs/adr/[^/]+[.]md",),
    "langspan::protocol_conformance": (r"docs/protocol/(schema|vectors)/[^/]+[.]json",),
    "langspan::engineering_knowledge": (r"[.]agents/skills/[^/]+/SKILL[.]md", r"[.]claude/skills/[^/]+"),
    "langspan::tool_count_in_docs": ROWS + (r".*[.]md", r"scripts/gen-docs/test_[^/]+[.]py"),
    "langspan::versions_in_docs": (r"docs/(architecture|security/threat-model|usage)(/[^/]+[.]md)?",),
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

    for relative in REQUIRED[reader]:
        path = root / relative
        if path.resolve(strict=True) != path:
            raise ValueError(f"{relative} resolves to another input; review its read set")
        allow("literal", path)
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
