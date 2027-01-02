---
title: Check, test and release Rattle code
description: Check an edit quickly, read a proof that fails, find a bug, and build, measure and release a Rattle program.
order: 3
---

This guide is for writing Rattle day to day: checking an edit quickly, reading a proof that fails, finding a bug, and
building, measuring and releasing a program. It assumes [rack and its toolchain](install-rack.md). Run every command in the project's folder.

In short: edit and `rack check` until nothing is open, `rack test` when the code does something new, and
`rack build` or `rack verify` before you rely on it.

## Check an edit

```sh
rack check
```

`rack check` finds errors in the code, its contracts and its proofs, its tests' included, and does again only what
your edit changed, so on Linux it answers in seconds; on a Mac it takes about a minute. The first check with a toolchain prepares it, and so does the first with a
new `rack.lock`: on Linux those take a minute or so. On a Mac expect about eleven minutes for the first with a toolchain, and four to five after a new
`rack.lock`.

Say that a library `ranges`, made by `rack init ranges --kind lib`, gets this function in `src/lib.rt`:

```rattle
/// How far `value` is above `low`, or 0 below it.
#[total]
pub fn above(value: u8, low: u8) -> u8
    ensures { result ≡ value - low }
{
    if value <= low { 0 } else { value - low - 1 }
}
```

To see only its goals, name it. A name stands for every function that starts with it, and for what they use:

```sh
rack check above
```

```text
error: a proof does not check
  error: `above` has goals that its tactic doesn't prove
    --> src/lib.rt:27:1
    not proved when `above` returns at line 30: result ≡ value - low
      goal returns, where value = args.value, low = args.low, result = if-value-low.value
      -- …
      -- at … `known.args.value` = `1`, `known.args.low` = `0`, `known.if-value-low.value` = `0`, …
  log: /home/you/.cache/rattlerack/projects/ranges-5c1f0a9be2d47386/reports/check.log
  to read it whole: less "$(rack path log)"
```

Read it in this order:

1. **Where**: the function at line 27, and in it line 30, which gives the result that does not meet the contract.
2. **What was expected**: `result ≡ value - low`. This goal is named `returns`.
3. **Why it fails**: values that break the goal, when the prover can tell that it is false. Here `value` is 1, `low` is 0 and the result is 0.

So the code is wrong: take the `- 1` out, and `rack check above` passes.

A goal that comes without values may be false too. The prover gives none when it cannot decide the goal, because something known there is
beyond it, such as a byte read out of a string, `b"!"[0]`. To see the values that break the goal by the other facts, answer it with `grind_qf` in
`proofs/`, as the last lines of the log show, and check again.

If the goal is true and its tactic cannot prove it, answer it by its name in `proofs/`. The file that `log` names has all that the
goal may use, and the lines to start a proof from. [Read a proof that fails](read-a-failing-proof.md) goes through the cases.

To have each check run when you save, with its errors and goals on their lines, [set up your editor](use-an-editor.md). It can
[start the proof of a goal](use-an-editor.md#work-on-the-goals-of-a-function) for you, too.

A check that passes is not a build: it links no proof and runs no test, and it takes the contracts of the project's
cans as they are ([the quick check](../reference/cli.md#the-quick-check)).

## Find a bug that no contract states

Write a test that shows it, next to the code or in a module of its own, and run the tests:

```sh
rack test
```

It checks every proof first, but [those of a can that has none published](#when-rack-warns-that-a-can-is-not-proved), then runs each test, and says how many ran. A test that fails is named, with where it is
declared and what it printed. To have it print more, see
[a test that fails](troubleshoot.md#build_failed-proof_failed-test_failed-exit-6).

While you work on that bug, run its test alone, by its name or a part of it:

```sh
rack test adds
```

The proofs are still checked, and rack says how many tests did not run. Run them all when the bug is fixed.

A test may take as long as it needs. rack names one that has run for a minute, so that you see which it is; Ctrl-C ends it with the others.

rack does not run tests again that passed when nothing has changed since: it says when they passed. Run them all the same with
`rack test --again`, for a test that fails only now and then.

For a program, run it as a user would, with its arguments after `--`:

```sh
rack run -- ARGUMENTS
```

This starts the program that your last build made if nothing has changed since, and builds it first otherwise. It says
which it did, and what has changed. The program then has your files, your terminal and the network, for as long as it runs. [The reference](../reference/cli.md#when-rack-builds) lists what counts.

## Build and measure

```sh
rack build
```

If nothing has changed since your last build, rack uses that one and says so.

rack prints the path of the program's executable, which is in its cache. On Linux it is built with every
optimization; on a Mac it is not optimized, and slower. It is an ordinary program, so measure that file with the tools you know.
`rack path` prints its path at any time:

```sh
time "$(rack path)"
```

`rack run` checks the project and the toolchain before it starts the program, and may build first, so its time is not the
program's.

## When rack warns that a can is not proved

The warning names a can whose proofs are not published for your platform. Your project is built, and your own code is proved,
but the program as a whole is not
([what that means](../explanation/trust-and-proofs.md#a-can-without-published-proofs)). To have it proved, prove the cans on this machine once, then build again:

```sh
rack verify
rack build
```

`rack verify` can take long, and later builds take what it proved.

On a Mac, rack builds with a can whose proofs are not published for a Mac, and warns you of it in this way. A can whose author names Linux alone does not build on
a Mac, and rack says so before it builds: use a version that names `aarch64-macos`, or ask its author for one.

## Find what makes a program slow

```sh
rack trace -- ARGUMENTS
```

rack runs the program with a probe on each of your functions and shows where the time went. No proof covers what runs here;
the program that `rack build` made stays as it is. Read the report from the top:

1. **Phases** says how busy the threads were. Much time in `locks` means that they wait for each other.
2. **The longest chain** names what the whole run waited for. Only work on it makes the program end sooner.
3. **Zones** lists your functions, the one with the most time of its own first.

To see each call on a time line, write the trace to a file and open that in `chrome://tracing` or a viewer like it:

```sh
rack trace --viewer trace.json -- ARGUMENTS
```

A program that runs long is ended after 60 seconds, or by you with Ctrl-C, and the report covers what ran until then. The
[reference](../reference/cli.md#a-trace) says what each part of the report means and how to choose what is timed.

## Take proof results to another machine

With a toolchain newer than 0.3.58, a build keeps what it proved, and your other projects on this machine take it by themselves. With 0.3.58
nothing is kept: each build proves everything again but the standard library, and says `none: toolchain 0.3.58 takes none`.

To take what is kept to another machine that has the same toolchain installed:

```sh
rack proofs export --out results.tar.gz          # in the project, after rack build; prints the SHA-256
rack proofs import results.tar.gz --sha256 DIGEST   # on the other machine
```

Import only [what you trust the maker of](../explanation/trust-and-proofs.md#whose-checks-you-take).

## Look up what a can offers

```sh
rack doc --open
```

This opens the reference of your project and of every can that it uses, in the version it is locked to: each public item with
its contract and documentation, and links to the source. The pages are files in rack's cache, and need no
network. `rack path docs` prints where the first one is. If your browser is a snap, as Firefox is on Ubuntu, it may not read
that folder: use `rack doc --open --out ~/NAME-pages`.

Run it again after you change the code or the lock. To see your own crate's private items too, add `--private`.
[Reference pages](../reference/cli.md#reference-pages) says what they show, and what they do not.

## Change what the project uses

```sh
rack search WORDS
rack add NAME@MINIMUM
rack lock
```

`rack add` names the licence of the can. When it, or a can that it needs, is under a licence that asks something of whoever passes on a program
made with it, such as the GPL, rack says so in a line: read that licence before you pass the program on. `rack info NAME` shows the licence of any can.

Commit `rack.toml`, `rack.lock` and the generated `MODULE.bazel` and `BUILD.bazel` together. After you edit
anything but `version` in `rack.toml` by hand, run `rack lock` too: until then every command that uses the lock fails
with `STALE_LOCK`.

## Use a can in the tests alone

A can that only your tests need goes into a table of its own:

```sh
rack add --test NAME@MINIMUM
rack lock
```

The tests use it as any other. The crate itself cannot name it, and whoever uses your crate, or installs your program, neither fetches nor proves it.
`rack deps` shows it as `test`. To move a can from one table to the other, `rack remove` it and add it again.

This needs rack 0.320 or newer, and for a library a [toolchain that can leave its tests out](../reference/cli.md#cans-for-the-tests-alone): `rack lock` says so when yours cannot.

## Use another crate in a constant

A constant or a static may use another crate's code, or the layout of its types, if `rack.toml` has this line above `[dependencies]`:

```toml
const-eval = true
```

`rack init` writes it, and `rack lock` adds it to a `rack.toml` that says nothing of it. Leave it there: for a crate without such constants it changes nothing. These need it:

- a call of another crate's `const fn`. Rattle's own library is another crate too, so
  `static NEXT: AtomicUsize = AtomicUsize::new(0);` is one;
- `size_of` a type of another crate;
- a `thread_local!`;
- a constant such as `Some(3 + 4)`, which is computed and holds another crate's type, when a proof needs its value.

With `const-eval = false` the build of the first three fails:

```text
error: a constant of this crate needs another crate's code or layout: write `const-eval = true` in rack.toml, above [dependencies], then run `rack lock`
```

The last one builds, and only the proof fails, even one of another crate that uses yours. So a library cannot be [published](publish-a-can.md) without a line for it.

The setting is for the crate that has the constant. A project that depends on it declares nothing.

## Release a version

1. Raise `version` in `rack.toml`. The lock and the generated files stay as they are. If you change anything else in it, such as the
   description, the homepage or the licence, the lock is stale: run `rack lock`.
2. Check everything again from scratch, and run the tests:

   ```sh
   rack verify
   rack test
   ```

   `rack verify` writes a report of what was checked, and what that trusts, and prints where it is.
3. Commit, and tag the commit.
4. For yourself, install the program: `rack install --path .`. For others, copy the one that `rack build` made to where they get it,
   `cp "$(rack path)" DIR/NAME`, or publish it as a can, which they install by its name: see
   [Publish a Rattle crate](publish-a-can.md).

## Use rack from a script or an agent

To have an AI agent know Rattle and these commands, [write its skills into the project](work-with-an-ai-agent.md).

Give `--json`. rack then prints one JSON object a line on stdout, never asks anything, and exits with a
[status that says what kind of failure it was](../reference/cli.md#exit-statuses-and-error-codes):

```sh
rack --json check
```

The lines before the last tell its progress, and the last, with `"type":"result"`, is the answer, whether the command
succeeded or failed. To read the answer alone, add `--progress none`:

```sh
rack --json --progress none check
```

In the answer, `error.details.failures` has the `file`, `line`, `column` and `message` of each error, and the `goals` it
leaves open, each with its `line` and `text`. [Failure reports](../reference/cli.md#failure-reports) lists every field. A
pass of `check` has `"proofsChecked":false`; `verify` gives `true`, and so does `build`, unless it left out
the proofs of a can: `notProved` names it, and `checkedWith` too if it was [checked with another toolchain](../explanation/trust-and-proofs.md#a-can-that-was-checked-with-another-toolchain). In a workspace, `testsNotProved` names the members below [whose tests were left out](../reference/cli.md#whose-tests-are-proved). A build's `proofResults` counts the proof
steps that ran and those whose [result was taken](../explanation/trust-and-proofs.md#whose-checks-you-take); `verify` takes none.

`rack --json COMMAND --help` describes a command's arguments, flags and result. To give those as JSON too, instead of a
command line, see [Input as JSON](../reference/cli.md#input-as-json).

In CI rack tells its progress as lines and asks nothing, with no flag.
