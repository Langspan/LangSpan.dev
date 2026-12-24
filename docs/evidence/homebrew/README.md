# Homebrew install: macOS evidence

**Recorded:** 29 November 2026, macOS 27.2 arm64, Homebrew 7.0.16, release
v0.16.2, tap `Langspan/homebrew-tap` at commit `818a4ef`. Issue #84.

The tap's `Formula/langspan.rb` was written by
`sh scripts/homebrew-formula.sh v0.16.2 SHA256SUMS` from the release's
`SHA256SUMS`, after `gh attestation verify` passed on the
`aarch64-apple-darwin` archive for `release.yml`. The commands ran in this
order with `HOMEBREW_NO_AUTO_UPDATE=1`; the transcript is unedited except
that the home folder is shortened to `~`, colour codes are removed and the
gem download lines of `brew test` are left out.

```text
$ brew tap langspan/tap
==> Tapping langspan/tap
Cloning into '/opt/homebrew/Library/Taps/langspan/homebrew-tap'...
Tapped 1 formula (14 files, 8.3KB).
[exit 0]

$ brew trust --formula langspan/tap/langspan
Trusted formula: langspan/tap/langspan
[exit 0]

$ brew install langspan/tap/langspan
==> Fetching downloads for: langspan
✔︎ Formula langspan (0.16.2)
==> Installing langspan from langspan/tap
🍺  /opt/homebrew/Cellar/langspan/0.16.2: 8 files, 42.5MB, built in 1 second
==> Caveats
==> langspan
The following langspan executables are shadowed by commands in ~/…/bin:
langspan
Running these by name will not invoke the version provided by Homebrew
because the shadowing commands come earlier in your PATH.
[exit 0]

$ /opt/homebrew/bin/langspan --version
langspan 0.16.2
[exit 0]

$ brew test langspan
==> Testing langspan/tap/langspan
==> /opt/homebrew/Cellar/langspan/0.16.2/bin/langspan --version
[exit 0]

$ brew audit --strict --online langspan/tap/langspan
[exit 0]

$ brew uninstall langspan
Uninstalling /opt/homebrew/Cellar/langspan/0.16.2... (8 files, 42.5MB)
[exit 0]

$ brew untap langspan/tap
Untapping langspan/tap...
Untapped 1 formula (14 files, 8.3KB).
[exit 0]

$ brew list --formula | grep -c langspan
0
$ brew tap | grep -c langspan
0
```

## What this shows

- The formula installs the v0.16.2 `aarch64-apple-darwin` archive and links
  `langspan` into `/opt/homebrew/bin`; the linked binary reports 0.16.2.
- `brew test` ran the formula's `langspan --version` check and passed, and
  `brew audit --strict --online` reported nothing. `brew style` on the tap
  also reported no offenses.
- Uninstall and untap left no formula or tap behind.
- The caveat is this machine's own: a development `langspan` earlier on
  `PATH` shadows the Homebrew one, so the version check names the full path.
- Homebrew 7 refused to load the formula from the untrusted tap until it was
  trusted; `brew trust` was run before the install for that reason.

## An upgrade from v0.16.1

The tap's first formula is v0.16.2, so this run first installed v0.16.1 from
a formula the same script wrote from v0.16.1's `SHA256SUMS` (its
`aarch64-apple-darwin` archive matched and passed `gh attestation verify`),
then restored the published formula and ran `brew upgrade`. It ran with
`HOMEBREW_NO_INSTALL_CLEANUP=1`, which kept the v0.16.1 keg; `brew uninstall
--force` removed it afterwards. Same shortening as above; the shadowing
caveat is left out.

```text
$ brew tap langspan/tap
Tapped 1 formula (14 files, 9.2KB).
[exit 0]

$ git -C /opt/homebrew/Library/Taps/langspan/homebrew-tap log --oneline -1
3171e83 docs: say to run langspan doctor after an upgrade
[exit 0]

# Replace the tapped formula with the one the same script writes for v0.16.1
$ cp rel-84/langspan-0.16.1.rb /opt/homebrew/Library/Taps/langspan/homebrew-tap/Formula/langspan.rb
$ brew install langspan/tap/langspan
✔︎ Formula langspan (0.16.1)
==> Installing langspan from langspan/tap
🍺  /opt/homebrew/Cellar/langspan/0.16.1: 8 files, 40.3MB, built in 1 second
[exit 0]

$ /opt/homebrew/opt/langspan/bin/langspan --version
langspan 0.16.1
[exit 0]

# Restore the published v0.16.2 formula
$ git -C /opt/homebrew/Library/Taps/langspan/homebrew-tap checkout -- Formula/langspan.rb
$ brew outdated langspan
langspan/tap/langspan
[exit 1]

$ brew upgrade langspan
==> Would upgrade 1 requested outdated package
langspan/tap/langspan 0.16.1 -> 0.16.2
✔︎ Formula langspan (0.16.2)
==> Upgrading langspan/tap/langspan
  0.16.1 -> 0.16.2
🍺  /opt/homebrew/Cellar/langspan/0.16.2: 8 files, 42.5MB, built in 1 second
[exit 0]

$ /opt/homebrew/opt/langspan/bin/langspan --version
langspan 0.16.2
[exit 0]

$ readlink /opt/homebrew/opt/langspan
../Cellar/langspan/0.16.2
[exit 0]

$ brew test langspan
==> Testing langspan/tap/langspan
==> /opt/homebrew/Cellar/langspan/0.16.2/bin/langspan --version
[exit 0]

$ brew uninstall --force langspan
Uninstalling langspan... (8 files, 40.3MB)
$ brew untap langspan/tap
Untapped 1 formula (14 files, 9.2KB).
$ brew list --formula | grep -c langspan
0
$ brew tap | grep -c langspan
0
$ ls /opt/homebrew/Cellar | grep -c langspan
0
```

The `opt` path, which installed hooks name, ran v0.16.1 before the upgrade
and v0.16.2 after it, without being reinstalled. `tests/shipped/binary_versions.rs`
already covers hooks keeping working after their binary is replaced;
`langspan doctor` and hooks were not run against this Homebrew install.

## Not shown

- The Intel macOS and both Linux archives were not installed through
  Homebrew; their URLs and checksums come from the same `SHA256SUMS`, and the
  release's `verify-published` jobs ran each archive on its own platform.
- An upgrade between two formulas the tap published: the v0.16.1 formula
  existed only in the local tap clone. The release workflow's `homebrew-tap`
  job has not yet run for a release.
