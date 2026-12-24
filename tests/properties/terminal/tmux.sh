#!/bin/sh
show() { while IFS= read -r line; do printf '%s\n' "$line"; done < "$TMUX_TMPDIR/$1"; }
utf8=
if [ "$1" = -u ]; then utf8=1; shift; fi
case "$1" in
-S) exit 0 ;;
list-panes) if [ "$5" = '#{pane_id}' ]; then show open; elif [ "$utf8" ]; then show listed; else show listed | /usr/bin/tr '\t' _; fi ;;
display-message)
    if [ -f "$TMUX_TMPDIR/pane$4" ]; then printf '%s\n' "$4"; show "pane$4"; exit 0; fi
    echo "can't find pane: $4" >&2; exit 1 ;;
*) echo "unexpected: $*" >&2; exit 2 ;;
esac
