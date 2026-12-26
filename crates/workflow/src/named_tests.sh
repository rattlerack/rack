#!/bin/bash
# Runs a rattle_test with those of its tests that a name names: named_tests.sh PROGRAM [ARGUMENTS].
# Bazel starts it in the test's place (--run_under), in the folder of the test's files, so that the
# test program and every proof are built as they are for all the tests. The name is in the file
# `name` beside this one.
#
# A test's whole name names that test alone. Any other name names the tests whose names contain it.
set -euo pipefail

refuse() {
  echo "rack cannot choose among the tests: $1" >&2
  exit 1
}

name=$(< "${BASH_SOURCE[0]%/*}/name")
[ -n "$name" ] || refuse "no name is given"

# The program that Rattle's rule writes is two lines: `#!/bin/sh`, and
# `exec RUNNER HARNESS IO_HARNESS LIST "$@"`, where LIST has a line `ID NAME EXPECTED TEXT` for each test.
program=$1
shift
{ read -r first && read -r exec runner harness io_harness list rest && ! read -r _; } < "$program" || refuse "its program is not the one line that rack knows"
[ "$first $exec $rest" = '#!/bin/sh exec "$@"' ] || refuse "its program does not start the runner as rack knows it"
[ -x "$runner" ] && [ -s "$list" ] || refuse "its runner or its list of tests is missing"

whole= part=
while IFS= read -r line; do
  read -r _ test _ <<< "$line"
  if [ "$test" = "$name" ]; then
    whole+=$line$'\n'
  elif [[ $test == *"$name"* ]]; then
    part+=$line$'\n'
  fi
done < "$list"
named=${whole:-$part}

# rack reads from this log which tests ran, and refuses a name that no test has.
if [ -z "$named" ]; then
  echo "no test here has the name"
  exit 0
fi
printf '%s' "$named" > "$TEST_TMPDIR/named-tests"
exec "$runner" "$harness" "$io_harness" "$TEST_TMPDIR/named-tests" "$@"
