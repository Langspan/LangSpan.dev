#!/bin/sh
RUN="$1"
kill "$(cat "$RUN/holder.pid")" 2>/dev/null
kill "$(cat "$RUN/daemon.pid")" 2>/dev/null
pkill -f "$RUN/state" 2>/dev/null
true
