#!/bin/sh
# Runs `rack` on each line of `cases` (its arguments, separated by single spaces;
# "(none)" for none) in an empty environment and records its exit status, standard output and
# standard error as NNN.exit, NNN.stdout and NNN.stderr. Usage: make.sh PATH-TO-RACK SCRATCH
set -eu
rack=$1
scratch=$2
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$scratch/home" "$scratch/cwd"
n=0
while IFS= read -r line; do
  n=$((n + 1))
  id=$(printf '%03d' "$n")
  if [ "$line" = "(none)" ]; then set --; else set -- $line; fi
  status=0
  (cd "$scratch/cwd" && env -i PATH=/usr/bin:/bin HOME="$scratch/home" "$rack" "$@" >"$here/$id.stdout" 2>"$here/$id.stderr") || status=$?
  echo "$status" >"$here/$id.exit"
done <"$here/cases"
