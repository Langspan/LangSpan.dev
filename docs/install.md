# Install and verify LangSpan

LangSpan ships as one binary for macOS and Linux. This page covers every way to install it, how to check the download, how to upgrade and how to remove it. Each [release](https://github.com/Langspan/LangSpan.dev/releases/latest) has an archive per target, a `SHA256SUMS` file, an SBOM per target and a provenance bundle. You need only the archive for your target and `SHA256SUMS`. To check your platform, run `uname -sm`.

| Platform | Target |
| --- | --- |
| macOS, Apple silicon (`Darwin arm64`) | `aarch64-apple-darwin` |
| macOS, Intel (`Darwin x86_64`) | `x86_64-apple-darwin` |
| Linux, ARM64 (`Linux aarch64`) | `aarch64-unknown-linux-gnu` |
| Linux, x86-64 (`Linux x86_64`) | `x86_64-unknown-linux-gnu` |

Linux requires glibc 2.35 or later. The macOS binary isn't signed with an Apple Developer ID.

## Use the install script

Close Claude Code. To install the latest release, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

To install a particular release, give its version: `curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh -s -- v0.70.0`.

The script does the following:

1. Finds your target from `uname -sm`. On another platform it stops and points to [Build from source](#build-from-source).
2. Downloads `SHA256SUMS` and your target's archive over HTTPS.
3. Checks the archive's SHA-256 against `SHA256SUMS` before it extracts anything.
4. If the [GitHub CLI](https://cli.github.com/) is installed and signed in to github.com, runs `gh attestation verify` on the archive for this repository's `release.yml` ([verify where the archive was built](#verify-a-download)); a failed check installs nothing. gh uses its own sign-in, which the script doesn't read. Only the active github.com account counts, so another account's expired sign-in doesn't skip the check. Without gh, signed out, or with gh older than 2.49, the script says the check was skipped.
5. Copies `langspan` to `~/.local/bin`. It doesn't use root or change your shell startup files.
6. Prints the installed path and shows how to put it first on `PATH` if needed. In a foreground terminal it then runs `langspan setup`, which shows its plan and asks once. Answer no to finish with just the program installed.

To install and set up in one step, without a question, paste this into Claude Code, Codex, Grok Build, Antigravity or a terminal, from the first release after 0.70.0:

```text
! curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh -s -- --yes
```

It first says what it does: it installs the program, connects every supported tool it finds, and adds a status line where there is none. It doesn't approve Codex's hooks; Codex asks you itself. If setup would refuse, for example because there is no supported tool, it says why and installs nothing. The last line says what to type next. The same line updates LangSpan, and replaces a coordinator that runs an earlier version. To undo all of it, run `~/.local/bin/langspan uninstall --purge --apply`.

For an install without setup, pipe the script into `LANGSPAN_NO_SETUP=1 sh`. In CI, a background job or redirected output, the script prints the setup command instead of running it.

A failed download, a checksum that doesn't match or an unknown platform stops it with a message that says what failed and what to do; nothing is installed. Each release attaches the script as `install.sh`, and `SHA256SUMS` lists it.

To read the script before you run it, download it, read it, then run the copy you read:

```shell
curl -fsSLO https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh
less install.sh
sh install.sh
```

To also check that the release workflow built it, run `gh attestation verify install.sh -R Langspan/LangSpan.dev` ([verify where the archive was built](#verify-a-download)). The source is [`scripts/install.sh`](../scripts/install.sh).

To check the install, run `langspan --version`. It prints the version you installed.

<a id="a-browser-download-on-macos"></a>

### A browser download on macOS

macOS marks a file that a browser downloads, and Gatekeeper rejects the marked `langspan` binary because it has no Apple Developer ID signature. `curl` doesn't set that mark, so the script and the steps below install a binary that runs. If you downloaded the archive in a browser, remove the mark from the installed binary:

```shell
xattr -d com.apple.quarantine "$HOME/.local/bin/langspan"
```

## Use Homebrew

On macOS or Linux with [Homebrew](https://brew.sh), close Claude Code and run:

```shell
brew install langspan/tap/langspan && langspan setup
```

The second command shows its plan and asks once before it connects your tools. If Homebrew refuses to load the formula from an untrusted tap, run `brew trust --formula langspan/tap/langspan` and install again.

The formula installs the latest release's archive for your target, checks it against the SHA-256 the formula holds, and links `langspan` into Homebrew's `bin`. `brew test langspan` runs the installed `langspan --version`. `brew update && brew upgrade langspan` installs a newer release; without `brew update`, Homebrew may read stale tap data and report the installed version as current. Then run `langspan doctor`, which names a coordinator still running the earlier build and the command that restarts it ([mixed versions](usage.md#mixed-versions-after-an-upgrade)). Hooks that `langspan setup` installs name Homebrew's `opt` link, so they run the upgraded binary. `brew uninstall langspan` removes the binary; [Remove LangSpan](#remove-langspan) removes the rest.

The tap is [Langspan/homebrew-tap](https://github.com/Langspan/homebrew-tap). After each release passes `verify-published`, the release workflow's `homebrew-tap` job checks every archive against `SHA256SUMS` and with `gh attestation verify`, writes `Formula/langspan.rb` with [`scripts/homebrew-formula.sh`](../scripts/homebrew-formula.sh) and commits it to the tap.

## Use npm

Set up directly with `npx langspan setup`. To keep the CLI installed, run:

```shell
npm install -g langspan && langspan setup
```

The package needs Node.js 18 or later and supports the four targets above.

The package holds a launcher, an install step and the SHA-256 of each archive of its release; it has no dependencies. When npm installs it, the install step downloads your target's archive from the package version's release and checks it against the digest the package holds before it extracts anything. That archive is the only download, and nothing is sent. A failed download or a checksum that doesn't match installs nothing, and the install fails with a message that says what to do. The launcher then runs that binary with your arguments, standard input and output, and ends with its exit status or signal. The install step doesn't run `langspan setup` or change any agent's configuration. With `--ignore-scripts`, npm skips it; run `npm rebuild langspan` to run it later.

Each release is published to npm with provenance, after the release workflow has checked the published archives. npm's `latest` tag names the release these docs describe. The [threat model](security/threat-model.md#npm-publishing) describes how it is published. The source is [`packaging/npm`](../packaging/npm).

## Use the Claude Code plugin

The `langspan` plugin is another way to the start of a team, for people who look in a marketplace:

```text
/plugin install langspan --marketplace Langspan/LangSpan.dev
/langspan:start Fix the failing parser test
```

It holds one skill and nothing that runs by itself. If LangSpan isn't set up, `/langspan:start` offers to run the install script above with `--yes`. Then it follows the `langspan-start` skill that setup writes for every tool: it checks what is missing, asks you one question, does what you agreed to and starts the agents. For Codex it shows LangSpan's hooks in full first. For what only you can do, it opens the right place, waits and carries on. Every command that changes something goes through Claude Code's own permission prompt.

The source is [`packaging/claude-code-plugin`](../packaging/claude-code-plugin); this repository's [`.claude-plugin/marketplace.json`](../.claude-plugin/marketplace.json) lists it.

<a id="install-and-connect"></a>

## Install by hand

To install without the script, close Claude Code. In an empty folder, set your target on the first line and paste the block into zsh, or bash 5.1 or later:

```sh
target=aarch64-apple-darwin
url=https://github.com/Langspan/LangSpan.dev/releases/latest/download
curl -fsSLO "$url/SHA256SUMS" &&
archive=$(awk -v t="-$target.tar.gz" 'index($2, t) { print $2 }' SHA256SUMS) &&
curl -fsSLO "$url/$archive" &&
awk -v a="$archive" '$2 == a' SHA256SUMS | shasum -a 256 -c &&
tar -xzf "$archive" &&
cd "${archive%.tar.gz}" &&
mkdir -p "$HOME/.local/bin" &&
install -m 0755 langspan "$HOME/.local/bin/langspan" &&
echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.$(basename "$SHELL")rc" &&
export PATH="$HOME/.local/bin:$PATH" &&
langspan &&
langspan doctor
```

Each `&&` runs the next step only if the one before succeeds. A failed download, a checksum that doesn't match, or a missing checksum tool stops the block there: nothing is extracted, installed or run. Fix the reported error and paste the block again.

The block does the following:

1. Downloads `SHA256SUMS` from the latest release and finds your target's archive name in it.
2. Downloads the archive and checks it against `SHA256SUMS`. The check prints `OK`; on Linux without `shasum`, use `sha256sum -c` instead.
3. Extracts the archive into a folder of the same name and enters it.
4. Installs `langspan` in `~/.local/bin`, and adds that folder to `PATH` in your shell's startup file (`~/.zshrc` or `~/.bashrc`) for new shells.
5. Runs `langspan`, which prints what setup would change and changes nothing, and `langspan doctor`.

Then run `langspan setup`, read the plan and answer yes. Setup shows LangSpan's Codex hooks and asks about them on their own.

An older bash, such as macOS's `/bin/bash` 3.2, runs pasted lines one at a time, and this block isn't tested there; use zsh.

Your first agent session in a repository registers its workspace. Run your agents in one checkout of a Git repository, which is the default ([ADR 0046](adr/0046-shared-checkout-by-default.md)): LangSpan refuses their overlapping edits, and each agent commits only its own lines with `langspan commit --mine`. A worktree per agent works too. Run `langspan` to see what they are doing. The [usage guide](usage.md#set-up-in-one-command) covers setup in detail.

<a id="verify-a-download"></a>

### Verify where the archive was built

The checksum shows that the download is intact. To also check that this repository's release workflow built the archive, use the [GitHub CLI](https://cli.github.com/), signed in, in the folder where you downloaded the archive:

```sh
gh attestation verify "$archive" \
  -R Langspan/LangSpan.dev \
  --signer-workflow Langspan/LangSpan.dev/.github/workflows/release.yml
```

Add `--predicate-type https://cyclonedx.org/bom` to check the SBOM attestation instead. Builds are not bit-for-bit reproducible; the C code and the macOS linker vary between builds. [ADR 0031](adr/0031-releases.md) records how releases are made.

### Build from source

```sh
git clone https://github.com/Langspan/LangSpan.dev.git
cd LangSpan.dev
cargo build --workspace --release --locked
export PATH="$PWD/target/release:$PATH"
langspan setup
```

Requires Rust and a C compiler. Restart a running coordinator after upgrading; `langspan doctor` reports one that runs an older build ([mixed versions](usage.md#mixed-versions-after-an-upgrade)). See the [engineering guide](engineering.md).

## Connect a native agent

Run `langspan setup`, once for [all repositories](usage.md#all-repositories-for-this-user). To remove installed hooks, and MCP configuration, run `langspan uninstall --apply`.

## Upgrade LangSpan

Upgrade the same way you installed:

| Installed with | Upgrade with |
| --- | --- |
| The install script | Run the [install script](#use-the-install-script) again |
| Homebrew | `brew update && brew upgrade langspan` |
| npm | `npm install -g langspan@latest` |
| A source build | `git pull`, then the [build](#build-from-source) again |

The script with `--yes`, and `langspan setup`, replace a coordinator still running an earlier build. Otherwise run `langspan doctor`. It names a coordinator still running the earlier build and the command that restarts it ([mixed versions](usage.md#mixed-versions-after-an-upgrade)).

### From 0.70.0 or earlier

Run this first, while the old version is still installed. Then install again:

```sh
langspan uninstall --apply
```

It removes the background service, the Cursor hooks and older hooks that later versions no longer know. LangSpan then starts with an empty history, and your old file stays beside the new one in the state directory, as `state.sqlite3.format-4`.

The rest applies only to some people:

- **You had switched prompt summaries off.** The uninstall forgets that. After installing, run `langspan install --prompt-summary off --apply` before you start an agent. It asks nothing. In Codex, approve the changed hooks with `/hooks`.
- **You use only the Claude Code plugin.** Run `langspan setup`. The plugin no longer brings hooks of its own.
- **You used `langspan hooks install` for one project.** Run `langspan doctor` in that project. It names the Claude Code, Codex and Antigravity entries to delete. If you used Cursor there, also delete the entries with `langspan-managed` in `.cursor/hooks.json`, the server `langspan` in `.cursor/mcp.json` and the file `.cursor/rules/langspan.mdc`.

## Remove LangSpan

The first line shows what would change. The second removes the hooks, MCP entries and skill, stops the coordinator and deletes its state directory and the program in `~/.local/bin`, where the install script puts it.

```sh
langspan uninstall --purge
langspan uninstall --purge --apply
```

A program that Homebrew, npm or you put elsewhere stays, and uninstall names it: remove it the way you installed it.

Without `--purge`, the state directory stays, and uninstall prints the `rm` command for it and for the binary.

Each host's limits are on its page under [hosts](hosts/claude-code.md).
