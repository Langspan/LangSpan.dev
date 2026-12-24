# Contributing

This covers how a change gets into LangSpan, whether a person or an agent
writes it. The rules for building it are in
[docs/engineering.md](docs/engineering.md); read that first. Product context
is in [AGENTS.md](AGENTS.md).

## Set up

[![Rust (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=Rust&color=3F3E44&logo=rust)](https://github.com/Langspan/LangSpan.dev/blob/main/rust-toolchain.toml) [![MCP SDK (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rmcp.version&label=MCP%20SDK&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![rusqlite (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.rusqlite.version&label=rusqlite&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml) [![Tree-sitter (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2Fcrates%2Flangspan-graph%2FCargo.toml&query=%24.dependencies%5B%22tree-sitter%22%5D&label=Tree-sitter&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/crates/langspan-graph/Cargo.toml) [![Tokio (pinned on main)](https://img.shields.io/badge/dynamic/toml?style=flat-square&labelColor=151513&url=https%3A%2F%2Fraw.githubusercontent.com%2FLangspan%2FLangSpan.dev%2Fmain%2FCargo.toml&query=%24.dependencies.tokio.version&label=Tokio&color=3F3E44)](https://github.com/Langspan/LangSpan.dev/blob/main/Cargo.toml)

These badges track the dependency pins on main.

You need:

- Rust through rustup. `rust-toolchain.toml` pins the version, and
  `rustup toolchain install` in the repository installs it.
- A C compiler, for the bundled SQLite and the Tree-sitter grammars.
- Git, and `bash` for the demonstration script.
- `cargo-deny` and `cargo-machete` for the dependency checks:
  `cargo install --locked cargo-deny --version 0.22.1` and
  `cargo install --locked cargo-machete --version 0.10.1`.
- For changes under `.github/`, `zizmor` 1.33.1 to audit the workflows
  (`zizmor .`); CI runs it too.

The integration tests bind Unix sockets and start child processes. A sandbox
that forbids either cannot run the whole suite; say so in the pull request
rather than skipping tests.

## Make a change

1. Open an issue first for anything larger than a small fix, so the approach
   can be agreed before the work.
2. Branch from `main`. One concern per branch and per pull request.
3. Write the failing test first and watch it fail for the right reason, then
   make it pass.
4. Run the full check until it passes:

   ```sh
   sh scripts/check.sh
   ```

   It checks formatting, runs clippy with warnings as errors, runs every test,
   builds the release binary, runs `cargo deny` and `cargo machete`, and ends with the
   two-developer demonstration. CI runs the same script on Linux and macOS.
5. Open a pull request and fill in the template.

## Pull request titles

Pull requests are squash-merged, so the title becomes the commit on `main`,
and release notes and version numbers are made from those commits. Use a
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) title:

| Type | Use for | Release effect |
| --- | --- | --- |
| `feat:` | something a user can now do | next minor version |
| `fix:` | a bug fix | next patch version |
| `perf:` | a speed or size improvement | next patch version |
| `build:` | dependency updates (Dependabot uses `build(deps):`) | next patch version |
| `revert:` | undoing an earlier commit | next patch version |
| `docs:`, `test:`, `refactor:`, `ci:`, `chore:` | everything else | no release by itself |

A breaking change adds `!` after the type, as in `feat!:`. Before 1.0 it
raises the minor version.

The required `Content` check enforces this (`gate-checks pr-title`): it fails
a title of another form, and a title without `!` when a commit in the pull
request marks a breaking change, since the squash keeps only the title.

## What a pull request needs

- The commands you ran and their results. A failing test is quoted as it
  failed, never summarized as passing.
- A row in [docs/dependencies.md](docs/dependencies.md) for any new
  dependency, before it is added.
- An update to [docs/security/threat-model.md](docs/security/threat-model.md)
  for any change that adds or widens a trust boundary.
- Updated docs where behavior changed.
- New and changed text written to [docs/writing-style.md](docs/writing-style.md).

Copied code needs a license that allows it, and is listed in [NOTICE](NOTICE).
Never copy from source whose license forbids it.

## License

LangSpan is licensed under the [Apache License 2.0](LICENSE). Under its
section 5, a contribution you submit for inclusion is licensed under the same
terms, unless you say otherwise.

Before a pull request merges, each of its authors signs the
[LangSpan Individual Contributor License Agreement](CLA.md) once. It is
adapted from the Apache Software Foundation's individual agreement: you keep
the copyright in your contribution and grant the project a license to use,
sublicense and distribute it, so the project can also offer it under other
terms later. LangSpan stays under the Apache License 2.0, and no contribution
already published is relicensed without its author's agreement.

To sign, comment this line, on its own, on your pull request:

    I have read and agree to the LangSpan Individual Contributor License Agreement.

Then push a commit, or close and reopen the pull request: a comment alone
starts no check.

The `CLA` check reads the pull request's author and the author of each
commit, records your GitHub account and the comment on the repository's
`cla-signatures` branch, and passes once each of them has signed. A commit
whose author email belongs to no GitHub account fails the check, unless a
maintainer opened the pull request; amend it with an email linked to your
account. GitHub bot accounts are exempt, and so are maintainers: whoever
opens a pull request as the repository's owner or a member of the Langspan
organization, repository admins who open a pull request from the same
repository, and the logins in the repository variable `CLA_EXEMPT`. If
your employer may own what you write, you need its permission first
(section 4 of the agreement).

Contributions written with a coding agent are welcome. Say so in the commit
(a `Co-Authored-By:` line naming the agent) and in the pull request. They pass
the same checks and the same automated review as any other change, and the
person who opens the pull request answers for it.

## Conduct and security

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md). Report
a suspected vulnerability privately, as [SECURITY.md](SECURITY.md) describes,
never in a public issue.
