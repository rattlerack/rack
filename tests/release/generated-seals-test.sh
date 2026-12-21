#!/bin/bash
# Copyright 2026 RattleRack contributors
# SPDX-License-Identifier: Apache-2.0

# Tests that every generated MODULE.bazel and BUILD.bazel the repository commits (the example, the seed
# libraries and their submissions' sources) ends with a seal that holds: the SHA-256 of every byte before the
# seal line, as rack lock writes it (crates/project/src/generate.rs). A generated file edited without rack
# keeps a stale seal, and rack lock then refuses it as edited by hand.
#
#   generated-seals-test.sh

set -euo pipefail
export LC_ALL=C
repo=$(realpath "$(dirname "$0")/../..")
prefix='# rack-generated sha256:'
failures=0 count=0
while IFS= read -r -d '' file; do
  count=$((count + 1))
  seal=$(tail -n 1 "$repo/$file")
  body=$(head -n -1 "$repo/$file" | sha256sum | cut -d ' ' -f 1)
  if [ "$seal" = "$prefix$body" ]; then
    echo "ok   $file"
  else
    echo "FAIL $file: its seal is not the SHA-256 of the bytes before it"
    failures=$((failures + 1))
  fi
done < <(cd "$repo" && git ls-files -z -- '*MODULE.bazel' '*BUILD.bazel' | xargs -0 grep -lZ -- "^$prefix" || true)
[ "$count" -gt 0 ] || { echo "FAIL no generated file found"; exit 1; }
[ "$failures" = 0 ] || { echo "$failures of $count failed"; exit 1; }
echo "generated-seals-test passed ($count files)"
