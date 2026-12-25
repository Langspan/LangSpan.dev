# langspan

**Keep your AI coding tools. Get them working together.**

[LangSpan](https://langspan.dev/) tells your coding agents what the others are changing, and puts finished work on your main branch once it passes your tests. It works with Claude Code, Codex, Grok Build and Antigravity. This npm package installs the verified native CLI for macOS and Linux.

```shell
npx langspan setup
```

To install LangSpan and choose which agents to connect:

```shell
npm install -g langspan && langspan setup
```

`langspan setup` shows its plan and asks once before it connects your tools. In a terminal, `langspan` prints a short status, or before setup, what `langspan setup` would do.

## What the package does

The package holds a launcher, an install script and the SHA-256 of each release archive. It has no dependencies.

- When npm installs the package, the install script downloads the archive for your platform from this version's [GitHub release](https://github.com/Langspan/LangSpan.dev/releases). That is its only download, and it sends nothing.
- It checks the archive against the SHA-256 in the package before it extracts anything. If the download fails or the checksum differs, nothing is installed and the install fails.
- `langspan` then runs that binary with your arguments and returns its exit status.

The install script doesn't run `langspan setup` or change any agent's configuration. With `--ignore-scripts`, npm skips it; run `npm rebuild langspan` to run it later.

The package needs Node.js 18 or later. It installs on macOS (Apple silicon and Intel) and Linux (ARM64 and x86-64). Linux needs glibc 2.35 or later, so the binary doesn't run on Alpine. For other ways to install, and how to check where an archive was built, see the [install guide](https://github.com/Langspan/LangSpan.dev/blob/main/docs/install.md).
