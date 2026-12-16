set -eu
cd "$(dirname "$0")"
sleep() { [ "${LANGSPAN_NO_ANIMATION:-}" = 1 ] || command sleep "$1"; }
printf '\033[?25l'
trap "printf '\033[?25h'" EXIT
printf '\033[H\033[2J'
cat 01-welcome-80x24.txt
sleep 1.400
printf '\033[H\033[2J'
cat 02-found-tools-80x24.txt
sleep 1.400
printf '\033[H\033[2J'
cat 03-connected-80x24.txt
sleep 1.000
printf '\033[H\033[2J'
cat 04-progress-swarm-80x24.txt
sleep 1.600
printf '\033[H\033[2J'
cat 05-map-same-file-80x24.txt
sleep 1.700
printf '\033[H\033[2J'
cat 06-map-breaking-change-80x24.txt
sleep 2.000
printf '\033[H\033[2J'
cat 07-drawer-80x24.txt
sleep 1.700
printf '\033[H\033[2J'
cat 08-progress-resumed-80x24.txt
sleep 1.300
printf '\033[H\033[2J'
cat 09-checks-green-80x24.txt
sleep 1.400
printf '\033[H\033[2J'
cat 10-shipped-80x24.txt
sleep 1.500
