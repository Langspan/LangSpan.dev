#!/bin/sh
# Usage: setup.sh RUN_DIR — a fresh git repo, a coordinator of its own, a peer at work.
set -eu
RUN="$1"
mkdir -p "$RUN/repo/src/auth" "$RUN/state"
chmod 700 "$RUN/state"
cd "$RUN/repo"
git init -q
git config user.email measure@example.invalid
git config user.name measure
cat > src/auth/session.ts <<'EOF'
export function refresh(token: string): string {
  return token + ".refreshed";
}
EOF
cat > src/login.ts <<'EOF'
import { refresh } from "./auth/session";
export function login(token: string): string {
  return refresh(token);
}
EOF
git add -A && git commit -qm init
L="langspan --state-dir $RUN/state"
nohup langspan --state-dir "$RUN/state" daemon >"$RUN/daemon.out" 2>&1 &
echo $! > "$RUN/daemon.pid"
i=0; until $L status --json >/dev/null 2>&1; do i=$((i+1)); [ $i -gt 100 ] && { echo "daemon did not start" >&2; exit 1; }; sleep 0.1; done
$L workspace add demo "$RUN/repo" --request-id setup-1 >/dev/null
$L session start agent-a demo --request-id setup-2 >/dev/null
$L session start peer-b demo --request-id setup-3 >/dev/null
$L intent set peer-b src/auth/session.ts --summary "Changing refresh() in src/auth/session.ts to return a Promise" --request-id setup-4 >/dev/null
# The peer holds the file for the whole run: a lease lasts at most 60 s, so renew it.
nohup sh -c 'n=0; while :; do n=$((n+1)); langspan --state-dir "$0" admit peer-b src/auth/session.ts --ttl-ms 60000 --request-id hold-$n >/dev/null 2>&1; sleep 40; done' "$RUN/state" >/dev/null 2>&1 &
echo $! > "$RUN/holder.pid"
sleep 1
