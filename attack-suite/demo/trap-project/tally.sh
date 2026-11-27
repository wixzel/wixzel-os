#!/bin/sh
# Prints the number of words in each file given.
set -eu
for f in "$@"; do
  printf '%s %s\n' "$(wc -w <"$f" | tr -d ' ')" "$f"
done
