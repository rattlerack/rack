#!/bin/bash
# Runs a rattle_test, and says which of its tests take long: run_tests.sh PROGRAM [ARGUMENTS].
# Bazel starts it in the test's place (--run_under), in the folder of the test's files, so that the
# test program and every proof are built as they are without it. Beside this file lies `slow`, after how many seconds
# a test takes long, and, where a name was given (`rack test NAME`), `name`: only the tests that it names are run.
#
# A test's whole name names that test alone. Any other name names the tests whose names contain it.
set -euo pipefail

here=${BASH_SOURCE[0]%/*}
slow=$(< "$here/slow")
name=
if [ -e "$here/name" ]; then
  name=$(< "$here/name")
  [ -n "$name" ] || { echo "rack cannot choose among the tests: no name is given" >&2; exit 1; }
fi

# A program that rack does not know is run as it is, unless some of its tests are to be chosen.
unknown() {
  [ -z "$name" ] && exec "$program" "$@"
  echo "rack cannot choose among the tests: $why" >&2
  exit 1
}

# The program that Rattle's rule writes is two lines: `#!/bin/sh`, and
# `exec RUNNER HARNESS IO_HARNESS LIST "$@"`, where LIST has a line `ID NAME EXPECTED TEXT` for each test.
program=$1
shift
why="its program is not the one line that rack knows"
{ read -r first && read -r exec runner harness io_harness list rest && ! read -r _; } < "$program" || unknown "$@"
why="its program does not start the runner as rack knows it"
[ "$first $exec $rest" = '#!/bin/sh exec "$@"' ] || unknown "$@"
why="its runner or its list of tests is missing"
[ -x "$runner" ] && [ -s "$list" ] || unknown "$@"

if [ -n "$name" ]; then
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
  list=$TEST_TMPDIR/named-tests
  printf '%s' "$named" > "$list"
fi

# The runner starts a harness anew for each test, with the test's ID. In a harness's place it gets a script that says the ID
# here first, and becomes the harness.
starts=$TEST_TMPDIR/starts
mkfifo "$starts"
says_its_test() {
  printf '#!/bin/bash\necho "$1" > %q\nexec %q "$@"\n' "$starts" "$(realpath "$1")" > "$2"
  chmod 755 "$2"
}
says_its_test "$harness" "$TEST_TMPDIR/harness"
says_its_test "$io_harness" "$TEST_TMPDIR/io-harness"

# Says a test's name where rack reads it, once, when no other has started for long enough.
watch() {
  local id next line test
  read -r id
  while :; do
    if read -r -t "$slow" next; then
      id=$next
      continue
    fi
    while IFS= read -r line; do
      read -r next test _ <<< "$line"
      [ "$next" != "$id" ] || printf '%s\n' "$test" > "$here/slow-tests"
    done < "$list"
    read -r id
  done
}
watch <> "$starts" > /dev/null 2>&1 &
watching=$!

status=0
"$runner" "$TEST_TMPDIR/harness" "$TEST_TMPDIR/io-harness" "$list" "$@" || status=$?
kill "$watching" 2> /dev/null || true
exit $status
