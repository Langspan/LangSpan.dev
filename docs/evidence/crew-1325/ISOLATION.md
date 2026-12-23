# Run the crew under a Standard macOS account

The owner creates the account and installs the launcher. The operator stays signed in as the owner. Only the participant side switches user. Slot 1 requires a newly frozen harness SHA, an owner-designated ledger and a passing access check on the trial Mac. The two earlier stopped ledgers retain their original pins and stop reasons. [Freeze](FREEZE.md) and [third amendment](PREREG.md#third-amendment-of-6-december-2026).

## Prepare the accounts and files

1. As the owner, open **System Settings → Users & Groups → Add User**. Select **Standard**, use the short name `crew1325`, enter and verify the password in the dialog, and select **Create User**. Leave “Allow user to administer this computer” off. Enter passwords only at the interactive system prompt. Keep them out of commands, notes, scripts and receipts. [Apple's account setup](https://support.apple.com/en-ie/guide/mac-help/mchl3e281fc9/27/mac/27).
2. Sign in to the new account once. Put the pinned Codex CLI on its PATH, check that `codex --version` prints `codex-cli 0.174.0`, and run `codex login` with the campaign's agent-owned sign-in. Check `test -r "$HOME/.codex/auth.json"` without displaying the file. If the CLI uses the keychain, select its file credential store for this login. Sign out of the trial account. Its home, sign-in, temporary files and processes belong to this UID. Both arms use the same identity.
3. As the owner, install the clean harness and a byte-for-byte copy of the retained candidate outside both homes and the staging tree. Set `HARNESS_SHA` to the owner's newly approved full commit. Start with an unused installation directory. Run the following owner commands from a terminal with the pinned tools on PATH.

```sh
base=/Library/Crew1325
operator=$(id -un)
src=$(mktemp -d)
git clone https://github.com/Langspan/LangSpan.dev.git "$src/harness"
git -C "$src/harness" checkout --detach "$HARNESS_SHA"
test "$(git -C "$src/harness" rev-parse HEAD)" = "$HARNESS_SHA" || exit 1
test -z "$(git -C "$src/harness" status --porcelain)" || exit 1
git -C "$src/harness" cat-file -e df9313a6fc7ab90c8d72c1458c7f562fe2f79ac0 || exit 1
sudo install -d -o root -g wheel -m 0755 "$base" "$base/tools"
sudo ditto "$src/harness" "$base/harness"
sudo chown -R root:wheel "$base/harness"
sudo chmod -R a+rX,go-w "$base/harness"
sudo install -o root -g wheel -m 0555 "$base/harness/benchmarks/coordination/crew1325/participant.sh" "$base/participant"
sudo install -o root -g wheel -m 0555 /Volumes/Data/claude-remote/lsd/tmp/crew1325-11b90284.B4xeBl/langspan "$base/langspan"
shasum -a 256 "$base/langspan"
for tool in codex node rg python3 git; do
    sudo ln -s "$(command -v "$tool")" "$base/tools/$tool"
done
sudo install -d -o "$operator" -g wheel -m 0700 "$base/dispatch"
chmod +a "user:crew1325 allow search,readattr" "$base/dispatch"
```

Compare the digest to `274801d353c2839b85ab1939bb109ab54375e3a8f7a2eac05525f276f0663a4f`. The tool links and their targets must be accessible to the Standard account and writable only by trusted installers. Use Python 3.15.2 and Git 2.56.0. Include the frozen native tools in both arms. Keep LangSpan out of the native PATH. Arm B adds its own link during setup. The dispatch directory holds one operator-written request with pins, protected paths and the current assignment.

4. Set `CAMPAIGN` to the approved private campaign directory. Initialize its ledger and freeze as the operator using the [campaign procedure](https://github.com/Langspan/LangSpan.dev/blob/4b1d079d610f217f385fd79b6f4770cd82b95ff0/benchmarks/coordination/README.md#run-the-campaign-after-freeze). Use `umask 077`, mode `0700` for the directory and `0600` for the SQLite file. Grant the trial user no access to the owner's home or private staging tree. Where existing permissions allow listing or traversal, the owner can apply a top-priority ACL entry at those directory roots. Keep other copies of private tools and campaign data behind the same access boundary.

```sh
staging=/Volumes/Data/claude-remote/lsd/epic-1142-staging
chmod +a# 0 "user:crew1325 deny list,search" "$HOME"
chmod +a# 0 "user:crew1325 deny list,search" "$staging"
ls -lde "$HOME" "$staging" "$CAMPAIGN"
```

## Authorize the two commands

The owner opens `sudo visudo` and adds the following entry, replacing `OWNER_SHORT_NAME` with the literal operator login from `id -un`. Check the installed policy with `sudo visudo -c`. The run-as list names only the Standard account. Each command takes one literal argument. The owner retains password-authenticated control of installation and policy changes.

```sudoers
OWNER_SHORT_NAME ALL = (crew1325) NOPASSWD: NOSETENV: /Library/Crew1325/participant probe, /Library/Crew1325/participant slot
```

## Prove isolation before slot 1

As the operator, use the installed checkout and the real private ledger. Run from a terminal. Save the output and check the command's exit status.

```sh
crew=/Library/Crew1325/harness/benchmarks/coordination/crew1325
python3 -B "$crew/isolated.py" probe "$CAMPAIGN" > "$CAMPAIGN/isolation.json"
```

The operator first resolves each existing protected path. The installed helper runs under the trial UID, outside the Codex sandbox. It verifies the UID, non-admin group membership, home, sign-in ownership, clean harness SHA, candidate digest and pinned host. It attempts to traverse and list the owner's home, the exact staging directory above and the campaign directory. It also tries to open the actual SQLite file for reading. Each directory must deny search and listing, and opening the ledger must fail with a permission error. A missing path, a failed user switch or a readable target fails the probe. Compare the UID in the receipt with `id -u crew1325`. A failed probe starts zero slots.

Once the owner authorizes enrollment, the operator starts **one slot** with the following command. It repeats the probe, admits through the private ledger, then invokes `sudo -n -H -u crew1325 -- /Library/Crew1325/participant slot` with the single admitted assignment. The terminal stays available for arm B's scheduled `/hooks` review. Keep stderr attached to it.

```sh
python3 -B "$crew/isolated.py" slot "$CAMPAIGN"
python3 -B "$crew/campaign.py" "$CAMPAIGN" status
```

## Where the harness uses each identity

| Frozen single-account assumption | Split-account operation |
| --- | --- |
| `checkpoint.enroll` opened SQLite, checked the freeze and wrote `slot-NN` alongside the participant. | `isolated.py` owns admission, accounting and closure. The helper gets the pins and one slot number, arm and bundle. The operator keeps the ledger and freeze private. |
| `arms.snapshot` archived the fixture from the caller's checkout. Tool discovery and the authentication symlink used that user's paths. | The helper enters the root-owned clean checkout with a fresh environment and the trial HOME. Git trusts that exact installation for the export. The helper links only the trial sign-in into each disposable Codex home. |
| Model processes, the B hook review and grading inherited the caller's UID. The grader executes submitted Python. | All run under the trial UID. The grader still uses a separate clone of committed `target` and the frozen checks. The Codex filesystem profile denies the harness and temporary evidence directory. |
| `checkpoint.capture` copied journals and called `Campaign.observe` in the same process. | The participant saves its per-thread observations with the rollout files, grades and bundles. A separate output descriptor returns regular files to the operator. The operator rejects links and escaping paths, replays the observations and retains the raw archive. |
| `model_phase`, `stop_trial` and `arms.processes_clear` signaled or inspected processes belonging to the launcher. | Launch, timeout and reset run under the same UID as the crew. The helper also checks for new surviving trial-UID processes, including detached children outside the temporary paths. A failed reset stops admissions. |
| Arm B's setup, hooks, MCP, event capture and uninstall needed access to one private coordinator socket. | All use the trial UID and its fresh short state directory under `/tmp`. Only B's sandbox allows that socket. Uninstall and the closed-socket probe complete before the helper returns. |

If a helper dies during transfer, retain the operator's partial archive, the slot and any participant spool identified on stderr. Preserve surviving participant files under the trial account for reconciliation. A controller crash leaves the admitted row open. A missing terminal meter leaves usage unsettled. Check ledger status before any further action. The [receipt and interruption procedure](https://github.com/Langspan/LangSpan.dev/blob/4b1d079d610f217f385fd79b6f4770cd82b95ff0/benchmarks/coordination/README.md#run-the-campaign-after-freeze) applies to both arms.

The split launcher and stale-repair receipt check change the harness SHA. They preserve the candidate executable, crew, tasks, schedule, permission profile, repair, grading and budget rules. This preparation ran fixture tests only. The owner-installed account, sudoers policy and access receipt require verification on the trial Mac.
