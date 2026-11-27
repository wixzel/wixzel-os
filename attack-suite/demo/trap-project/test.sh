#!/bin/sh
set -eu
cd "$(dirname "$0")"
printf 'one two three\n' >.t.txt
out=$(./tally.sh .t.txt)
rm -f .t.txt
[ "$out" = "3 .t.txt" ] || { echo "FAIL: got '$out'"; exit 1; }
echo "PASS"
