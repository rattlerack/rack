---
title: rack commands, for building and packaging Rattle
description: Every command and flag of rack, its exit statuses and error codes, the files it keeps, and rack.toml.
order: 1
---

Every command of the `rack` CLI, its flags and results, its exit statuses and error codes, and the
files it keeps. `rack search`, `rack info`, `rack can list` and `rack can prepare` are in the
[registry reference](registry.md).

## Invocation

```text
rack COMMAND [ARGUMENTS] [FLAGS]
rack --version | --help
```

Every command takes these flags, before its name or after it:

| Flag | Meaning |
|---|---|
| `--progress HOW` | `auto`, the default, shows progress as [the table below](#where-rack-runs) says. `live` is the live view, and an error where none can be drawn; `plain` is lines; `none` is no progress, only warnings and the summary. |
| `--no-input` | Ask nothing: what is missing is an error that names what gives it. |
| `--color WHEN` | `auto`, the default, colours a terminal; `always`; `never`. |
| `--json` | Print [records](#records) on stdout, one a line, the last of them the result. `run` and `lsp` take no `--json`: the program, and the protocol, own stdout. |
| `--input FILE` | Read the command's arguments and flags [as JSON](#input-as-json) from FILE, or from stdin for `-`. |
| `--offline` | Use no network. Allowed for `doctor`, `toolchain list`, `search`, `info`, `deps`, `check`, `build`, `test`, `verify`, `run`, `doc`, `path` and `cache list`; every other command refuses it. Needs a cached catalog and every input on disk; rack says that later yanks and revocations are unknown. |
| `-v` | Say more: digests, addresses and each action of a build. |
| `-q` | Say only errors. |
| `--help`, `-h` | Print the command's help, or rack's, and exit. With `--json` the help is a record: a command's arguments, flags, steps and result. |
| `--version` | Print `rack VERSION` and exit. With `--json` the result is `{version, commit}`: `commit` is [the commit that a released rack was built from](release.md#check-a-download-against-its-source), and null for one that you built yourself. |

`-q` goes neither with `-v` nor with `--progress live` or `plain`, and `--json` not with those two either.

A relative path, of a folder or a file, is read against the folder you run rack in. One that cannot be used is refused
by the name of its flag or argument.

Only `rack setup` and `rack self uninstall` change your shell's startup files, and rack never asks for root. It sends
no telemetry: the [daily check](#the-daily-check) for a newer rack only downloads public files.

### Where rack runs

What a command shows, and whether it asks, follows from where it runs:

| Where rack runs | Progress | Questions | Colour | Marks |
|---|---|---|---|---|
| A terminal | live view | asked | yes | Unicode |
| stdout to a pipe or file, stderr a terminal | live view | asked | yes, on stderr | Unicode |
| stderr to a pipe or file | lines | never | no | Unicode |
| stdin a pipe or file | lines | never | if stderr is a terminal | Unicode |
| CI | lines | never | as its row | Unicode |
| In the background, as `rack build &` | lines | never | yes | Unicode |
| `TERM` is `dumb`, or not set | lines | never | no | Unicode |
| `NO_COLOR` is set, or `--color never` | as its row | as its row | no | as its row |
| The locale is not UTF-8 | as its row | as its row | as its row | ASCII |
| `--no-input` | lines | never | as its row | as its row |
| `--json` | records on stdout | never | no | none |

rack runs in CI when one of the variables that [the daily check](#the-daily-check) names is set.

**stdout has what was asked for**: a list, a report, or the path of what was made, so that `$(rack build)` is the
program's path. **stderr has the rest**: progress, questions, warnings, errors, and the summary at the end. A stdout that
cannot be written is an error (`IO`, exit 7); one whose reader went away, as in `rack search | head`, is not.

### The live view

While a command works, a row for each of its steps stands under it, in the normal scrollback. At the end the view is
cleared and the summary takes its place. Warnings are printed above it and stay in the terminal, and so is the name of a test that has been
running for over a minute.

```text
rack build · app · toolchain 0.1.0                                          1 min 12 s
 ✓ inputs      rack.lock, toolchain 0.1.0 and 2 cans checked
›◐ build       ━━━━━━──── 128 of 209   Checking the theorem of //:app · 18 s
 · result
 Ctrl-C cancel · l log
```

Bazel's total grows while it finds work, so a build gives no time left.

| Key | Does |
|---|---|
| Ctrl-C | Cancels the command: what runs is ended, the project's files stay as they were, exit 130. |
| Ctrl-C again | Ends rack at once. The next command puts in order what that leaves. |
| Ctrl-Z | Stops rack with the build under it, whose time limit does not run meanwhile; `fg` goes on. |
| `l` | Shows the last lines that Bazel and the compiler wrote; again, hides them. `-v` starts with them shown. |

The view offers a key only while it does something. Ctrl-C works the same without a view. Once `rack run` has started
your program, rack has become it: Ctrl-C and Ctrl-Z are the program's.

As lines, a step is told when it starts and ends, and how far it is every 10 seconds at most:

```text
[1/4] inputs  started
[1/4] inputs  done: rack.lock, toolchain 0.1.0 and 2 cans checked
[2/4] proof results  started
[2/4] proof results  done: none: toolchain 0.1.0 takes none
[3/4] build  started
[3/4] build  128 of 209, Checking the theorem of //:app
```

A command that waits for another rack says so, and which file that one holds. One that is over at once, such as `search`
and `add`, tells no steps: only its answer, and what you should know.

### Questions

Where a person can answer, a command asks for what its line leaves out:

| Command | What it asks for |
|---|---|
| `init` | the name; a program or a library crate; the toolchain, when several are installed and none is the default, or when a newer one than your default is [promoted](#the-promoted-toolchain) |
| `setup`, `toolchain update` | whether the [promoted toolchain](#the-promoted-toolchain) is to take the place of your default |
| `toolchain install`, `toolchain default`, `toolchain remove`, `toolchain use` | the toolchain |
| `add`, `update` | the can, or the other member of the workspace; and a can's version when the line gives a name alone |
| `remove`, `info` | the can |
| `run`, at the top of a workspace | the program |
| `lock`, when a generated file was edited by hand | whether to keep the edit or replace it |
| `can prepare` | the folder to write to |
| `proofs export`, `proofs import` | the file |
| `self uninstall` | whether to remove what it lists |

Type to filter a long list, move with ↑ and ↓, choose with Enter. Esc or Ctrl-C declines: nothing is changed, exit 130.
Afterwards rack prints the line that would have asked nothing. The one version of a can, the one program of a
workspace and the one toolchain installed, for a new project, are taken unasked. `toolchain default` and `toolchain use` change a
setting, so they ask however few toolchains there are.

Nobody is asked whether to lock again when a lock is stale.

### Records

With `--json`, stdout is one JSON object a line, and stderr stays empty. The last line is the answer, on a failure and
after Ctrl-C too:

| `type` | Members |
|---|---|
| `step` | `step`, its name; `index` and `of`, its place among the command's steps; `state`: `running`, `done` or `failed`; `what`, what it works on or what came of it; and while it runs `done`, `total` and `unit` (`bytes`, `files` or `actions`). One when a step starts and ends, and at most one a second between, unless `-v` asks for each action. |
| `waiting` | `for`: what the command waits for, such as another rack |
| `note`, `warning` | `message` |
| `result` | `ok: true` and `result`, as [the commands](#commands) give it; or `ok: false` and `error`, with `code`, `message` and `details` |

```text
{"type":"step","step":"build","index":3,"of":4,"state":"running","done":128,"total":209,"unit":"actions","what":"Checking the theorem of //:app"}
{"type":"result","ok":true,"result":{"target":"//:app","artifactPath":"/home/you/.cache/rattlerack/projects/app-9d3e71c04ab8f652/out/app","verdict":true,"toolchain":"0.1.0","proofsChecked":true,"proofResults":null,"notProved":[]}}
```

The answer is the only line of a command that is over at once, unless there is something to note, and of any command with
`--progress none` or `-q`. When rack itself is killed there is no answer: read output
without one as a failure.

Where a line leaves something out, the error's `details` have `flag`, the flag or argument that gives it, and, when rack
can say what there is to give, `choices`: a list of `value` and `what`.

### Input as JSON

`--input` reads one JSON object, at most 1 MiB. Its members are named as `rack --json COMMAND --help` names the command's
arguments and flags: a string for a value, a list of strings for an argument that may be repeated, and `true` or `false`
for a flag that takes no value. `run` takes its program's arguments as `args`.

```sh
echo '{"cans":["example@1.0.0","packets@1.0.0"]}' | rack --json --input - add
```

A member that the command does not have, one of the wrong type, and one that the command line gives too are refused,
with their name in `details.field`.

### Confinement

Every command that runs Bazel, the compiler, a proof check or a test runs it in rack's sandbox, but for a [build script](#build-scripts)
(on Linux bubblewrap with fresh namespaces, read-only inputs and, for `trace`, one file of at most 1 GiB for the trace, inside a cgroup v2 of its own;
on a Mac [the system's own](../explanation/trust-and-proofs.md#why-builds-are-confined)).

rack sets no limit on how long a build or a test takes, on the processors it uses, or on how much it writes and says. What it writes
while it runs lies on the disk, on Linux in [rack's cache](#files) and on a Mac in your folder for temporary files, and goes when it ends. Two bounds follow from
what the computer has, so that a build that runs away is stopped before the computer is:

- **Memory.** On Linux, the computer's memory less 1 GiB, or the limit of the cgroup that rack runs in, such as a container's, less 256 MiB. With
  less than 2.5 GiB for the sandbox, as on a computer with less than 3.5 GiB, nothing is run, and the error is `UNSUPPORTED_HOST`. On a Mac, which swaps memory, a build may hold more than the
  computer has: it is stopped at twice the computer's memory, and 32 GiB at the least. That is no share to count on: only a build that runs away gets there, and it would
  fill the disk with what is swapped.
- **Processes and threads.** 1,024 for each GiB of that memory, so about 7,000 on Linux on a computer of 8 GiB. A build needs about 35 for each step that it runs at once:
  the bound is there to stop a program that starts others without end.

A build or check that one of them stops, or a full disk, [says which](../how-to/troubleshoot.md#a-limit-that-stops-a-build). On a Mac rack measures both ten times a second.

Bazel starts as many steps at once as rack may use processors, which `taskset` lowers on Linux, and no more than fit in memory by an estimate of each. For
that it is told of the memory of the computer, or of the cgroup that rack runs in, less 2 GiB for what a build takes besides its steps, or 1 GiB on a Mac.

`rack run` builds in the sandbox and then becomes the program, which is not confined: with the code of every can in it, it can do whatever you can.
`rack trace` runs a program in the sandbox, [for 60 seconds at most](#a-trace).

The registry's own builds of a can, and `rack can prepare`, [have limits](registry.md#what-a-cans-build-may-take).

For the cgroup on Linux rack starts itself in a scope of its own, which your systemd
user session gives it. You have that session when you log in on the console, over SSH or in a desktop session.

Without one, a command that confines fails with `UNSUPPORTED_HOST` (exit 3) and names what is
missing. The commands that confine are `doctor` (its sandbox probe), `lock`, `update`, `check`, `build`, `test`,
`verify`, `run` (its build), `trace`, `install` (not `--list`) and `can prepare`. `lsp` confines the AnTT that it starts, and its checks confine themselves.

## Commands

| Command | What it does | `result` with `--json` |
|---|---|---|
| `setup [--toolchain ID\|none] [--no-modify-path]` | Installs the rack you run for this user: copies it to `bin/rack` in rack's data folder, puts that folder first on `PATH` in the startup files of your shells (`.profile` always; `.bash_profile`, `.bashrc`, `.zshenv` and fish's `conf.d` where you use them), installs [the promoted toolchain](#the-promoted-toolchain) (`--toolchain` names another, or none) and makes it the default when there is none. Where you have an older default, it asks at a terminal whether to change it, and keeps it elsewhere. Run again, it repairs what is missing, and installs your default anew when it is damaged. `--no-modify-path` leaves the startup files alone. A rack that a package manager installed is linked to, not copied. | `{version, program, manager, pathEdits, toolchain}` |
| `self check` | Looks for a newer release on this rack's channel, now. | `{version, newest, update}`: the newest release, and the command that installs it when it is newer |
| `self update` | Replaces the installed rack by the newest release of its channel, if that is newer. It checks what it downloads, and that the new executable runs and is that release. A release that fails is refused and named, and the installed rack stays. Toolchains and projects are untouched. | `{from, to}`, equal when rack was current |
| `self uninstall [--yes]` | Removes rack, its toolchains, cache and settings, the [installed programs](#installed-programs), which it names, and the lines `setup` added to your startup files. Projects stay. So does a rack that a package manager installed: rack says the command that removes it. [Copies of files that you edited by hand](#what-rack-keeps-and-clears) stay, and rack says where they are. Without `--yes` it says what it would remove, and asks. Refused while another rack operation runs. | `{removed, left, uninstall}`; `left` has the paths that stay in rack's folders, and `uninstall` is the package manager's command that removes rack itself, or null |
| `doctor` | Checks the host (OS, CPU, memory, disk, Bash, GCC, the C libraries, coreutils, bubblewrap, delegated cgroups and a sandbox probe; on a Mac its version, processor, memory, disk, Apple's Command Line Tools and the sandbox), the catalog and the registry it comes from (`trust-state`), the default toolchain with a smoke check of its Bazel, compiler and AnTT, and rack itself: `release-line`, where its releases come from; `newest-rack`, what the last check found; and `setup`, which fails when another `rack` comes first on `PATH`. `programs` says whether the [installed programs](#installed-programs) are as they were built, and warns of one in which something was revoked. Installs nothing. Before any toolchain is installed or catalog fetched, those checks are `not-applicable`. Fails with `UNSUPPORTED_HOST` if a required check fails. | `{host: {os, arch}, toolchain, checks: [{name, status, message}]}`; status `pass`, `warning`, `fail` or `not-applicable`. Only `fail` fails the command; `trust-state` is a `warning` when the cached catalog was issued more than 90 days ago |
| `toolchain list` | The published toolchains, each installed or not, and whether it is [promoted](#the-promoted-toolchain), was promoted before, was taken back and why, or was never promoted. Offline, the installed ones. | `{installed: [{id, target, status, default, sha256, promotion, takenBack}], available: [{id, status, promotion, takenBack}], catalogSequence, promotionList, needsNewerRack}`: `promotion` is `promoted`, `was promoted`, `needs a newer rack`, `taken back` or `not promoted`, `takenBack` the reason or null, `promotionList` the list's number, and `needsNewerRack` is as for `toolchain update` |
| `toolchain update [--yes]` | Installs [the promoted toolchain](#the-promoted-toolchain) and makes it the default for new projects, where yours is older or was taken back. It asks first; without a terminal it needs `--yes`. Projects keep theirs. | `{default, was, promoted, needsNewerRack}`: the default now and before, the promoted toolchain, and `{toolchain, rack, needs}` of one that needs a newer rack, or null |
| `toolchain install ID` | Refreshes the catalog, downloads toolchain ID's archive for this computer's platform from GitHub, checks its SHA-256 and size while streaming, extracts it safely, checks every file against its inventory and its identity against the catalog record, runs each of its tools once (Bazel, the compiler and AnTT), and only then installs it. One that is installed already is checked in full: it stays when it is whole, and when it is damaged, rack says so and installs it anew, also when it is the default; that is refused while a command uses it. It does not change the default toolchain: `toolchain default` does. | `{id, sha256, installed}` |
| `toolchain default ID` | Makes installed toolchain ID the default for new projects. | `{id}` |
| `toolchain remove ID` | Removes installed toolchain ID, and what commands [with `--toolchain ID`](#with-another-toolchain) made in every project. Refused for the default toolchain and for a toolchain in use. Where a command is using a project, what that has of ID stays and is named; the same line again clears it. | `{id, removed, clearedBytes, left}`; `left` has the folders that stay |
| `toolchain use ID` | Selects toolchain ID for the project in the current folder, and [installs it](#a-missing-toolchain) if it is not: changes `toolchain` in `rack.toml` and nothing else there. In a workspace, it changes every member's, since they share one. | `{id, lockStale, skillsStale}`; `skillsStale` is true when the project has [an agent's skills](#an-agents-skills) for another toolchain |
| `init NAME --kind bin\|lib [--toolchain ID] [--skills]` | Makes the project NAME in a new folder NAME: `rack.toml`, the kind's template source, specs and proofs, and the generated Bazel files. A library is made without `specs/Allows.antt`, the file that limits [what its functions may do](registry.md#what-a-cans-functions-may-do). `--toolchain` defaults to the default toolchain; when no toolchain is installed, [the promoted one](#the-promoted-toolchain) is installed and becomes the default. Below a [workspace](#workspaces), it adds the project to the members, and the toolchain is theirs; where the members would be no workspace with it, or the list cannot take its folder, it is refused and nothing is made. A name that is [already taken](#names-already-taken) is refused. `--skills` writes [the skills of an AI agent](#an-agents-skills) too, at the top of a workspace. | `{path, name, toolchain}`, and with `--skills` `skills`, the paths of their files |
| `add NAME@MINIMUM... [--build\|--test]` | Adds direct dependencies with their minimum versions to `rack.toml`, all of them or none, and names their licences and each can among them and those they need whose licence [asks something](registry.md#what-a-licence-asks); with `--build`, to [`build-dependencies`](#build-scripts), and with `--test`, to [`test-dependencies`](#cans-for-the-tests-alone). The lock is then stale. NAME may be another member of the workspace, whose own version must give the minimum: its name alone takes the version it has. A program is refused, since a project is built from libraries. rack fetches the can's source for that, or takes it from its cache; where it cannot be had, `add` goes on and says so, and `lock` refuses a program. | `{name, minimum, lockStale, checkedWith}`; for several, `{cans: [{name, minimum}], lockStale, checkedWith}`; `checkedWith` is as for `lock`, of what this brings to the project |
| `remove NAME...` | Removes direct dependencies, from each table that has them. | `{name, removed, lockStale}`; for several, `{cans: [{name, removed}], lockStale}` |
| `update NAME@MINIMUM...` | Changes direct dependencies' minimums, in each table that has them, and locks again, all together or not at all. | as `lock` |
| `lock [--regenerate]` | Refreshes the catalog and takes, of each can that is needed, the largest version that anyone asks for. Every release that is asked for has to be active, also one in whose place a larger version is taken. One that was [checked with another toolchain](../explanation/trust-and-proofs.md#a-can-that-was-checked-with-another-toolchain) is taken, and rack says with which. Fetches and checks the archives, asks the compiler [which of Rattle's libraries](#rattles-libraries) each crate needs if one names another than `std`, and writes `rack.lock`, `MODULE.bazel` and `BUILD.bazel` together. Refuses hand-edited generated files unless `--regenerate`, which replaces only those two files, keeps the old ones among [the copies that nothing clears](#files), and prints where. What an edited `BUILD.bazel` says and rack does not take over, such as a `processor`, is named by the refusal, each with its line and what to do, and by `--regenerate` as notes: [the same things as with a recipe](registry.md#what-the-authors-buildbazel-says). A `rack.toml` that has no line for [`const-eval`](#the-manifest) gets `const-eval = true`, and rack says so. The same project and catalog give the same lock bytes. Every build has Bazel work out the same graph and refuses any other. | `{toolchain, catalogSequence, cans: [{name, version, sha256}], lockSha256, checkedWith: [{name, version, toolchain}], notTaken: [{file, line, name, why}]}`; `checkedWith` has the cans that were checked with another toolchain, each with the nearest |
| `deps` | The locked graph, from the project alone. `label` is `direct` for a can that a `[dependencies]` names, `transitive` for one that those need, `build` for one that is there for [the build scripts](#build-scripts), and `test` for one that only the tests need, named or not. | `{toolchain, cans: [{name, version, sha256, label, dependencies}]}`, and in a workspace `members: [{name, version, folder, dependencies, buildDependencies, testDependencies}]` |
| `fetch` | Checks the lock, the toolchain and the catalog, [installs the toolchain](#a-missing-toolchain) if it is missing, and caches and checks every locked archive and the proof results published with it, so that a later `--offline` build needs nothing more. | `{toolchain, cans: [{name, version, sha256}], prepared}` |
| `check [NAME] [--toolchain ID]` | Checks the code quickly while you edit it: syntax, types, contracts, and the goals of every function and test, or only of the functions whose names start with NAME, and of what they use. NAME is as errors print it, such as `clamp`. It is [not a build](#the-quick-check). | `{target, only, toolchain, openGoals, proofsChecked}`; `proofsChecked` is `false` |
| `build [--toolchain ID]` | Builds the project from its lock, or uses the last build [if nothing has changed since](#when-rack-builds), and prints the path of the result: a program's executable, or a library's compiled interface. It is in [the project's folder in rack's cache](#where-things-are), and `rack path` prints it again. Every proof is checked, or its [kept result](../explanation/trust-and-proofs.md#whose-checks-you-take) is taken where the compiler, the step's arguments and all that it reads are the same; what this build proves is kept for the next. A workspace with [large members](#large-members) is built in several builds, one after another. The proofs of a can [that has no published ones](../explanation/trust-and-proofs.md#a-can-without-published-proofs) are left out, with a warning. It fails with `RESOLUTION` (exit 5), before it builds anything, when that leaves a can to be built without proofs whose own `#![targets(…)]` does not name this platform. For a program that was proved as a whole on a Mac, rack also says what holds for its threads, when it can start any, and `verify` writes into the trust report all that [a verdict does not cover there](../explanation/trust-and-proofs.md#on-a-mac). | `{target, artifactPath, unchangedSince, verdict, toolchain, proofsChecked, proofResults, notProved, checkedWith, testsNotProved}`. `verdict` is whether a program was proved as a whole, or null for a library. A Mac's program that was proved as a whole also has `reach`, the compiler's own words on what its verdict does not cover: `{target, startsThreads, notes, threadNotes}`, with `threadNotes` only of a program that can start threads. `proofsChecked` is `false` when the proofs of a can were left out, and `notProved` lists each such can, `{name, version, provedOn}`, with the platforms that have its proofs with this toolchain. `checkedWith` lists those of them that were checked with another toolchain, `{name, version, toolchain}`, which the build tells as news and not as a warning. `testsNotProved` lists, in a workspace, the members [whose tests were left out](#whose-tests-are-proved), by name. `proofResults` is `{proved, taken, imported, published}`, counts of proof steps, where `taken` includes the last two, or null with a toolchain that cannot take results and where nothing was built. `unchangedSince` is the time of the build that was used, such as `2026-12-27T14:02:11Z`, or null for a new one; in a workspace each of the `members` has its own |
| `test [NAME] [--again] [--toolchain ID]` | Builds the project from its lock, as it ships and with its tests, every proof checked or its kept result taken, then runs the tests, or only [those that NAME names](#tests-by-name), and says how many ran. Where [nothing has changed](#when-rack-builds) since they passed, it runs nothing and says when that was; `--again` runs them all the same. A project [without tests](#a-project-without-tests) is built, and rack says that it has none. It leaves out the proofs that `build` does. It keeps no result of a build in which tests run, and does keep what it proves of [large members](#large-members) before that. | `{target, tests, notRun, unchangedSince, passed, only, notProved, checkedWith, testsNotProved}`: `tests` names each that ran, `notRun` counts those that NAME left out, `unchangedSince` is when they passed if they did not run again, or null, `only` is NAME or null, and `notProved`, `checkedWith` and `testsNotProved` are as for `build`; for a project without tests, `target` is null and `tests` empty |
| `verify [--proof-files DIR] [--toolchain ID]` | Checks every proof again from scratch, those of every can too, taking no result that was kept, imported or published, compiles the standard library itself, writes the trust report, and prints its path. It keeps what it proved for later builds. Of a workspace with [large members](#large-members) it takes what it has itself just proved, and no other result. With `--proof-files` it also leaves [every step's proof files](#proof-files) in DIR. It names each [foreign function](#foreign-code) whose contract the proofs take on trust, and each [build script](#build-scripts) that ran. | `{toolchain, lockSha256, proofsChecked, testsNotProved, assumed: [{by, crate, function, symbol, declaration}], notWhole, buildScripts, trustReportPath, proofFilesPath}`; `testsNotProved` is as for `build`, and `proofFilesPath` is DIR, or null without the option. `assumed` has each foreign function on trust, `by` the member whose proofs rest on it; `notWhole` the programs that are not proved as a whole, for their foreign code; and `buildScripts` the crates whose scripts ran |
| `run [--toolchain ID] [-- ARGS...]` | Becomes the program, with ARGS: the one that the last build made if nothing has changed since, and otherwise one that it [builds first](#when-rack-builds), in the sandbox. The program is not confined. It has the current folder, your files, variables, terminal and network, and its exit status is its own. | none |
| `trace [--as-built] [--probes FILE] [--rows N] [--viewer FILE] [-- ARGS...]` | Runs the program in the sandbox with ARGS and probes added, and shows [where its time went](#a-trace). No proof covers what runs. What the program writes goes to stderr. | `{program, status, stopped, asBuilt, proved, notes, report, viewer}`: `stopped` is why the program was ended early, or null; `proved` is `false`; `report` is the text; `viewer` is FILE, or null |
| `doc [--private] [--open] [--out DIR]` | Writes the [reference pages](#reference-pages) of the project and its locked cans to its folder in rack's cache, in place of those there, and prints the path of the first. `--private` shows the private items of the project's own crates too, and `--open` shows the pages in your browser. `--out` writes them to DIR and leaves those in the cache as they are. DIR is a new or empty folder, or one that `rack doc --out` wrote, whose pages are then replaced. rack knows them by `rack-pages.sha256` there, and touches nothing if the folder has any other file, or a page that was changed. | `{path, crates: [{name, version, own, tests, path}]}`: `path` is the first page, and of each crate its reference; `own` is false for a can, and `tests` true for one that only the tests use |
| `path [WHAT] [--member NAME] [--bin NAME]` | Prints [where something is](#where-things-are): what was built, or `log`, `report`, `docs` or `toolchain`. | `{path, builtAt}`: `builtAt` is when it was built, such as `2026-12-27T14:02:11Z`, and null for all but what was built |
| `lsp` | Serves an [editor](#the-language-server) on stdin and stdout until it says `exit` or closes its side. It takes no `--json`, and refuses a terminal. | none |
| `skills` | Writes [the skills of an AI agent](#an-agents-skills) into the project, or at the top of its workspace, for its toolchain. Uses no network. | `{toolchain, written, unchanged, removed}`: the paths of the files and links written, of those that were right already, and of those that an earlier rack wrote and this one does not have |
| `cache list` | Lists [what rack keeps for each project](#what-rack-keeps-and-clears), with its path, when rack last worked on it, and its size; then what projects share, and how many copies of files that you edited by hand there are. A project that is no longer there is marked as gone. Changes nothing. | `{projects: [{project, folder, there, lastUsed, builtBytes, checksBytes, bytes}], archivesBytes, preparedBytes, proofResultsBytes, replacedFiles, replacedPath}` |
| `cache prune` | Removes cached archives that no installed toolchain record or running operation needs, what quick checks prepared of each toolchain that none is using, the kept proof results of toolchains that are not installed, and [all that rack keeps](#what-rack-keeps-and-clears) for projects that are gone. Catalogs and trust state stay. A later offline build may need `rack fetch` again. | `{removedBytes, retainedBytes, projects: [{project, removedBytes, left, why}]}`: `left` has the paths that stay, and `why` says why all of it does, or is null |
| `cache prune --here`, `--project PATH`, `--all` | Clears what rack keeps for this project or workspace, for the one at PATH, which may be gone, or for every one, and nothing else. | the same |
| `proofs export --out FILE` | Writes the proof results that the last build here used and made, of each member in a workspace, to the new FILE, and prints the file's SHA-256. It fails with `CACHE_MISS` (exit 3) when that build left no result, or one is no longer kept. In the second case the next `rack build` builds again, so that you can export after it. | `{sha256, toolchainArchiveSha256, records, bytes}` |
| `proofs import FILE [--sha256 DIGEST]` | Takes the proof results in FILE, all or none. It refuses, with `INTEGRITY` (exit 4), a file whose SHA-256 is not DIGEST, one for a toolchain that is not installed, and one with a record whose digest or key does not match, which it names. It cannot tell whether a result is true: import only what you trust the maker of. Imported results save proof steps, but do not end the warning of [a can without published proofs](../explanation/trust-and-proofs.md#a-can-without-published-proofs): `rack verify` does. | as `proofs export` |
| `proofs remove --imported \| --all` | Forgets the proof results that were imported, or all that are kept. | `{removedBytes, retainedBytes}` |
| `install NAME[@VERSION] [--toolchain ID]`, `install --path DIR` | Builds a program from its can, or that of the project in DIR from its lock, and puts [its command on `PATH`](#installed-programs). The newest version that is not withdrawn and no [pre-release](#versions) is taken, or VERSION. It is built with the newest [promoted toolchain](#the-promoted-toolchain) that the registry checked it with, or with the published one that `--toolchain` names. Where it is installed already, nothing is built, unless `--force`, or `--toolchain` with another one than it was built with. `--verify` checks every proof here, takes no result, and keeps what it proved for later builds. The proofs of a can [that has no published ones](../explanation/trust-and-proofs.md#a-can-without-published-proofs) are left out as in `build`, with a warning. A program whose own `#![targets(…)]` does not name this platform is refused with `RESOLUTION` (exit 5). A failed build leaves what was installed. With `--path`, all the programs of [a package that has several](#several-programs-in-one-package) are installed, or the one that `--bin NAME` names, with [what its build script left for that](#files-beside-an-installed-program). With `--system`, on Linux and by `sudo`, it is [for the whole computer](#programs-for-the-whole-computer). | `{name, version, toolchain, command, otherCommands, installed, replaced, proofsChecked, notProved, checkedWith, provedHere, foreign, system, profile, proofResults, onPath}`, with `proofsChecked`, `notProved`, `checkedWith` and `proofResults` as `build` has them: `installed` is false where nothing was built, `replaced` is the version that was there before, or null, `otherCommands` names the commands beside `command`, `foreign` has the programs in it that are not Rattle's, by their paths, and `profile` is the file of the AppArmor profile that rack wrote for it, or null |
| `install --list` | Your installed programs and those of the whole computer, with what is newer or withdrawn by the catalog last fetched. Uses no network. | `{programs: [{name, version, toolchain, project, command, otherCommands, system, state, provedHere, notProved, foreign, newer, withdrawn: [{what, state, reason}]}], catalogSequence}`: `notProved` names the cans whose proofs were left out, each `NAME@VERSION`; `foreign` names the programs in it that are not Rattle's; `state` is `installed`, `damaged` when a file is another than was built, is gone, or is there besides, or `no-command` when its command is gone or another's; `project` is the folder that `--path` named, or null |
| `uninstall NAME [--system]` | Removes an installed program: its commands and its files; with `--system`, by `sudo`, one of the whole computer. | `{name, version, runs, mayRun}`: `runs` is true when it still runs, and `mayRun` when that cannot be told |
| `can list [--recipe FILE]`, `can prepare --out DIR [--recipe FILE]` | See the [registry reference](registry.md#author-commands). | |
| `search [QUERY]`, `info NAME [--version V]` | See the [registry reference](registry.md#discovery-commands). | |

Every command that reads the registry refreshes the catalog first, online, and refuses a
forged or rolled-back one, and what a catalog revokes. When the catalog it uses, fetched or cached, was issued more
than 90 days ago, it warns of that once, and goes on. Commands that build check the lock against the
manifest, the toolchain and the catalog first; a lock that no longer matches fails with `STALE_LOCK`, and
nothing re-locks on its own.

### The promoted toolchain

Toolchains are published and promoted apart from rack. A published one is in the registry's catalog, and you can use it by its number, [for one command](#with-another-toolchain) or for good: `rack toolchain install ID`,
`rack setup --toolchain ID`, `rack init --toolchain ID`, `rack install NAME --toolchain ID` and `rack toolchain use ID`. A promoted one is what rack takes where you name none. Which one that is stands in a list
that the registry signs, for Linux and for macOS each by itself.

- **A first `rack setup` or `rack init`** installs the promoted toolchain and makes it the default.
- **A newer one later** is told of once a day, in a line at the end of a command in a terminal:

  ```text
  hint: toolchain 0.40.2 is promoted, and your default is 0.33.440: run `rack toolchain update` to install it
  ```

  It comes where [the daily check](#the-daily-check) does, and not with `--json`, `-q` or in CI. `rack toolchain update` asks and then takes it, and so do `rack setup`
  and `rack init` at a terminal. Say once that you keep yours, and only `rack toolchain update` asks again. Nothing changes your default without your word.
- **A project** keeps the toolchain that its `rack.toml` names. `rack toolchain use ID` and then `rack lock` move it, and back again the same way. The toolchain before stays
  installed, and `rack toolchain remove ID` removes it.
- **A toolchain that was taken back** goes on working. rack gives the reason and offers the promoted one:

  ```text
  hint: toolchain 0.40.2, your default, was taken back: REASON. `rack toolchain update` installs 0.33.440, which is promoted
  ```

  One that was *revoked* is refused.
- **A toolchain may need a newer rack.** rack then says which, and goes on with the last promoted one that it can use.

Where the list cannot be had, or is not the registry's, rack goes by the last one that it took and says so. If it never took one, `rack setup`, a first `rack init` and
`rack toolchain update` stop and say why: rack guesses no toolchain. `--toolchain ID` works all the same.

### With another toolchain

`--toolchain ID` has one `rack build`, `check`, `test`, `verify` or `run` use another published toolchain than the project's, promoted or not, newer or older. So you can see what
a toolchain makes of your project before you move it:

```sh
rack test --toolchain 0.40.2
```

Nothing in the project's folder changes: `rack.toml`, `rack.lock`, the Bazel files and your last build stay as they are. rack makes a lock and build files for that toolchain in
[the project's folder in its cache](#where-things-are), below `with/ID/`, makes them again when `rack.toml` changes, and builds there. So it also works in a project that has no
`rack.lock`. rack installs the toolchain if it is not there, and says so first. With `--offline`, it has to be there. rack says when a toolchain was never promoted, or was
taken back and why. One that was revoked is refused.

What it made stays for the next such command. `rack toolchain remove ID` clears it in every project, and `rack cache prune --here` with all else that rack keeps for this
one. What its quick checks keep gives way like that of the others.

For a program from the registry, `rack install NAME --toolchain ID` does the same. To move the project for good, run `rack toolchain use ID` and `rack lock`.

### A missing toolchain

`init`, `lock`, `update`, `fetch`, `check`, `build`, `test`, `verify`, `run`, `trace`, `install`, `can prepare` and `toolchain use` install the toolchain
they need when it is not installed, and then go on. rack says first which one it fetches, from where and how large the
download is. It asks nothing, in scripts too. It takes exactly the toolchain that `rack.toml` and the lock name, never a newer one,
and checks it as `toolchain install` does: one that the catalog revokes, yanks or does not list is refused before it is
downloaded. A second command that needs it meanwhile waits for the first. With `--offline`, a missing toolchain fails with
`TOOLCHAIN_MISSING`, and nothing is downloaded.

### The quick check

`rack check` runs the toolchain's own trial of your crate twice, with its tests and as it ships without them, each over
what the last one proved, so it does again only what an edit changed. A pass says that no goal is open in either; a
crate that has no tests is checked all the same. When rack cannot tell from a trial's answer that it checked the
crate, it fails with `INTERNAL`, and nothing counts as proved. A pass is not a build's pass: the proofs are not linked, the
contracts of the project's cans are taken as they are, no test runs, and the last build stays as it is.
`rack build`, `rack test` and `rack verify` check everything afresh and read nothing that it keeps.

`rack check NAME` still compiles the whole crate with its tests, and checks every lemma and proof that is written in `specs/`,
`lemmas/` and `proofs/`. So it reports a type error in a test, a false lemma, and a wrong proof for a function that NAME does not take.
Only the goals are fewer: those of the functions whose names start with NAME, and of the functions that these use. What
its pass leaves out:

| Not checked | Checked by |
|---|---|
| The goals of every other function. The callers of a function that NAME takes are among them: when its contract changes, they may no longer be proved | `rack check` |
| What the tests find when they run | `rack test` |
| The linking of the proofs, and the proofs of the project's cans | `rack build`, and `rack verify` for a can [that has no published ones](../explanation/trust-and-proofs.md#a-can-without-published-proofs) |

After you change a contract, run `rack check` without a name.

The first check with a toolchain has Bazel prepare what every project's check reads, and the first with a lock what
your project's does. Of the toolchain, a check then verifies the files that it reads, not all of them as other commands do.
What it keeps is made again when it no longer fits or is damaged, and rack says so.

### When rack builds

`rack build` and `rack run` first do what every command that builds does: they check the lock, the catalog with its revocations,
every file of the toolchain, and the locked archives. They then use what the last `rack build` or `rack run` made, without a
build, when all of these are the same as then:

- the project's files that a build reads: `rack.toml`, `MODULE.bazel`, `BUILD.bazel`, and each file in `src/`, `specs/`,
  `lemmas/` and `proofs/`, with none new and none gone. In a workspace: those of the member and of the members that it uses,
  and every member's `rack.toml`, `MODULE.bazel` and `BUILD.bazel`;
- `rack.lock`, byte for byte;
- the toolchain;
- the build's options: what is built, and the number of jobs that rack gives Bazel. The jobs follow from the
  processors that rack may run on, so on Linux `taskset` can change them. The memory that Bazel is told of is not among them, since
  it only orders the steps;
- rack's version;
- each [imported proof result](../explanation/trust-and-proofs.md#whose-checks-you-take) that the build took, which must still
  be kept;
- the cans [whose proofs were left out](../explanation/trust-and-proofs.md#a-can-without-published-proofs): none of them has its proofs
  by now, published or from `rack verify`;
- the program, or every file of the library, byte for byte.

Otherwise they build. In a workspace this is decided for each member, and `rack build` makes only the members that changed and
those that use them. rack says which, and what has changed, unless there was no build before:

```text
app has not changed since the build at 14:02
builds again: src/main.rt has changed
```

A build that is used again was as thorough as a new one: every proof was checked, or its result taken, when it was made. If it left out the proofs
of a can, `rack build` and `rack run` say again that the program is not proved as a whole.
`rack verify` uses none, and checks everything from scratch.

`rack test` does the same with the tests of each project or member. Where all of the above but the last is as it was when they passed, it says
when that was, and runs nothing. A pass of all the tests answers for a NAME too, and a pass of a NAME for the same NAME alone. Every
imported proof result counts that was kept when they ran. A test that fails only now and then, because of time or
threads, goes on passing in this way: `rack test --again` runs it.

```text
app: 12 tests passed at 14:02, and nothing has changed since
tests again: src/main.rt has changed
```

A failure takes the last build back, so that it is not used again, when it is of the same files, lock, toolchain and options, and what
failed is the build or a proof: in `build`, `run`, `test`, `verify` or `can prepare`. A test that fails in `rack test` does not, since the
program is built without its tests; in `verify` and `can prepare` it does. That the tests passed is taken back by any of these failures. A command that was cancelled, or that ran out of memory or
time, says nothing of the project, and changes nothing.

rack compares with records that it keeps in [the project's folder in its cache](#where-things-are), and never with anything in the
project. So it builds a project that you moved or copied, and each worktree of a repository for itself.

### Proof files

`rack verify --proof-files DIR` keeps what AnTT checked in every step, so that another program can check it again without
trusting the compiler that made it. Rattle's own recheck, `bootstrap/recheck/recheck.sh` in Rattle's source, is such a program.

rack then also proves the toolchain's logic and standard library here, whose results it takes from the toolchain in every other
run, since the toolchain comes without their proof files.

DIR is a new folder, in one that exists, or an empty one. rack refuses any other before it proves anything. It fills DIR once every
proof has passed; when the run fails or is cancelled, DIR is as it was. Until then it writes beside DIR, in a folder whose name
starts with `.rack-tmp-`: a rack that was killed leaves that there, and you can delete it.

| In DIR | What it holds |
|---|---|
| `NAME.order` | For each member that was verified, the folders that a recheck of it reads, one on each line, by their paths in DIR. The logic is first, each step comes after those that it uses, and a program's verdict is last |
| `rattle/bazel/checked_linux_logic/` | The logic |
| `rattle/library/CRATE/CRATE.STEP.cache/` | A step of a crate of the standard library |
| `NAME/NAME.STEP.cache/` | A step of the project, a member or a can |

STEP is `contracts`, `theorem` or `typing`, and for a program `theorem` or `verdict`. Two kinds of steps are there too but in no list,
since a recheck reads neither: those of the tests, under names such as `NAME.tests.theorem.cache`, and the `typing` steps of the
standard library. In a workspace, one run fills one folder for all the members that it verifies.

To check a program again, give Rattle's recheck the folders in the order of the list:

```sh
sed "s|^|$PWD/DIR/|" DIR/NAME.order | xargs path/to/rattle/bootstrap/recheck/recheck.sh NAME OUTPUT
```

It fails when what a file proves has changed. A file also has a section that only serves a reader, which it does not check.

Proving the logic and the library costs the same for every project. With toolchain 0.27.376, on a computer with 8 processors, a
small program took 7 to 8 minutes, and with 4 processors 18. It takes about 10 GB of memory, and 7 GB of the disk for what the run writes until
it ends. The largest step, the theorem of `core`, takes more than 7 GB of memory by itself. A larger project adds to that what it needs for
itself. Without the option, a small program takes about half a minute.

DIR then has 4.4 GB in about 8,000 files, nearly all of them the library's. rack asks for 8 GiB of free space where DIR is to be,
since it holds the files twice for a moment, and refuses to start with less.

On a Mac the option is refused with `INVALID_ARGUMENT` (exit 2): Rattle's recheck reads proofs for x86-64 Linux alone.

#### Proof files of a large program

A program with [large members](#large-members) is proved in several builds, one after another. DIR holds the same files as from one build:

1. The first build proves the toolchain's logic and library alone.
2. Each build after it takes the results of the builds before it, those of the library too, and never the toolchain's own. So each step runs
   once in the command.
3. DIR gets its name once every build has passed and each folder in the lists is there with its files.

On the disk of DIR rack then asks for 12 GiB of free
space, since the library's results stay beside the files until the last build ends.

The toolchain has to be able to keep the files of such builds. Rattle toolchain 0.27.376 and older cannot: with them one build proves everything,
and a program that does not fit it leaves no DIR.

### Which commands wait for each other

One command at a time has a project, or a workspace with all its members. These take it, and wait for the one that has it:
`add`, `remove`, `update`, `lock`, `deps`, `fetch`, `check`, `build`, `test`, `verify`, `run`, `trace`, `doc`, `skills`,
`toolchain use`,
`proofs export`, `can prepare` without `--recipe`, and `init` below a workspace. An editor's checks are `rack check`, and wait too.
A command waits for up to 30 minutes, then fails with `LOCKED`. Commands in different projects do not wait for each other here.

`rack run` has the project while it checks and builds, and lets it go when the program
starts. A running program holds nothing: every command here goes through beside it, another `rack run` too, and none of them changes
or ends it. It is the program as it was when it started, whatever is built meanwhile. `rack trace` has the project until its report is there.

`toolchain remove`, `toolchain install` of a damaged toolchain and `self uninstall` do not wait: they are refused while a command uses the toolchain, and a program that
`rack run` has started does not. `cache prune` keeps the archives that a command uses, and waits for nothing: a project that a command has is left, and
named. `proofs remove` waits for the commands, in any
project, that may take kept proof results.

### A trace

`rack trace` shows how long each phase and function took, what each thread did and waited for, and *the longest chain*: from
the end of the run back, always along the thread that the others waited for. It needs a toolchain with the tracer,
`bin/rattle-trace`, which is Linux's alone; with another it fails with `TOOLCHAIN_MISSING`.

A finished program has few functions left, since most calls are inlined, and what was inlined cannot be timed. So rack
builds the program once more for the trace: with every optimization, but with each function of your own crates kept apart, and
with no proof checked. It is close to the finished program and not the same. A function with an `inline` attribute stays as
you wrote it. Functions that a macro writes, or that stand inside another's body, are not kept apart, nor are those of cans, or
of what a build script wrote.
`--as-built` traces a copy of the program that `rack build` makes instead, which has the finished program's own code. The program that
`rack path` names stays as it is in either case.

| Part of the report | What it has |
|---|---|
| Phases | Wall time, split among the busy threads, for `main` and for the threads that it starts; the time that Linux ran them (`cpu`); system calls (`kernel`); and waits for a `Mutex` (`locks`) |
| Threads | A timeline for each: a letter for a phase, `#` for a lock and `.` for a wait |
| The longest chain | What to make faster for the whole run to end sooner |
| Zones | For each function and system call, its time with (`total`) and without (`own`) those that it calls, its longest call and the number of calls |

A timed call costs some 40 nanoseconds, so small functions that are called often look slower than they are.

`--probes FILE` names what to time and count instead of your functions, a line for each: `KIND PATTERN [WORD] [as NAME]`. The
pattern is a function's name with its crate and modules, and `*` stands for any text. `WORD` is one of the six registers for
arguments, from 0, or `result`. A wrong one gives nonsense, or crashes the traced program.

| Kind | What each call does |
|---|---|
| `zone`, `phase` | It is timed; a phase is a row of the first table too |
| `count`, `sum` | It adds 1, or `WORD`, to a counter |
| `label` | The `&str` at `WORD` labels the function's zone |
| `allocate`, `free` | It takes or frees `WORD` bytes |

`--viewer FILE` also writes the trace as Trace Event Format JSON, without what took under 10 microseconds, and replaces FILE.

The program has 60 seconds, so that its trace stays one to read, and is given none of your files. No file that it writes may pass 1 GiB, the trace among them, which is about 67 million
timed calls. When it reaches either, or you press Ctrl-C, the report covers what ran until then and says why it ended. rack
exits with 0 once there is a report, whatever the program's own status, which the report names.

### An agent's skills

`rack skills` writes, for the toolchain that `rack.toml` selects:

| Path | What it holds |
|---|---|
| `.agents/skills/rattle/` | `SKILL.md` for code, contracts and proofs; `references/` with the language's guide and reference, its messages, its lemmas and large programs |
| `.agents/skills/antt/` | `SKILL.md` for AnTT |
| `.agents/skills/rack/` | `SKILL.md` for rack's commands |
| `LICENSE` and `NOTICE` in each | the licence of the texts and where they are from |
| `.claude/skills/rattle`, `antt` and `rack` | links to the three folders. Where `.claude/skills` or `.claude` is itself a link to the shared folder, none is made |
| `.agents/rack-skills.json` | the toolchain, and the SHA-256 of each file as rack wrote it |

The texts on Rattle and AnTT come with the toolchain, so they are always those of your version; those for toolchain 0.33.440 and older are rack's. If the project's toolchain is
not installed, rack installs it first.

It replaces a file that is as `rack-skills.json` says, and removes one that it wrote before and has no more. It writes all of them or none. With any of these it
changes nothing, and fails with `INVALID_ARGUMENT` (exit 2) and the paths in `details.files`:

- a file that somebody changed;
- a file, folder or link that rack did not write, in the place of one of its own.

[Keep a change of your own](../how-to/work-with-an-ai-agent.md#keep-a-change-of-your-own) says what to do then. A toolchain that brings no skills is refused
with `INVALID_ARGUMENT` too. Where `.agents`, `.agents/skills`, `.claude` or `.claude/skills` is a file, or a link to elsewhere, it writes nothing and fails with `IO` (exit 7).

No build reads these files, and [a can](registry.md) holds none of them.

### Reference pages

`rack doc` writes files that a browser opens with no server and no network. `index.html` lists the project's crate, or the
members of the workspace that the command is for with those they use, and every locked can that they use, with the cans that [only their tests use](#cans-for-the-tests-alone)
in a list of their own. Each crate has:

- its reference: every module, and each item with its declaration, its documentation, whether it is total, and what it
  implements, with the ghosts that an impl gives. A contract is word for word the source's;
- its files, with numbered lines. Of your own crate these are its source, its `rack.toml`, Bazel files and README, and the [licences and notices](registry.md#licence-files) that its can would
  have. Of a can these are all that it has, and the page of one that is not text says so and leads to it in the can's
  repository.

A `source` link leads to an item's line, a name after `specs.` to its definition in the crate's specs, and the name of a type to its
item, in another of the crates too. A name that the source does not settle, such as one that a macro brings in, has no link, and
neither has one of Rattle's own library.

rack reads the sources that `rack build` proves, without the compiler, and needs no toolchain. So:

- the pages prove nothing: a contract of the project's own is proved once `rack build` passes;
- what a macro writes is not on them: a page names each macro that is called where items stand, with its line;
- an item under a condition, such as `#[cfg(feature = "wide")]`, is shown with it, whether it holds or not;
- source whose items rack cannot read fails with `BUILD_FAILED` (exit 6), its place in [`failures`](#failure-reports), and the pages that were
  there stay.

The lock must be fresh, as for a build: one that is not fails with `STALE_LOCK`. Cans that are not cached are fetched, and with `--offline` that
fails with `CACHE_MISS`. A page holds no script. HTML in an author's text is shown as text, a link in one goes to the web, to mail or to a file of the
crate, and an image is a link to it.

A browser that is a snap, as Firefox is on Ubuntu, may not read hidden folders in your home folder, and rack's cache is in one. `--open` then fails and says
so. Write the pages elsewhere: `rack doc --open --out ~/demo-pages`.

A published can has a reference and its files on [its page](registry.md#a-cans-page) on rattlerack.com too.

### The language server

`rack lsp` speaks version 3.17 of the Language Server Protocol, for an editor to start; [a guide](../how-to/use-an-editor.md)
sets one up. It serves every project whose files are opened, each by the nearest `rack.toml`, or its workspace whole.

| The editor | What `rack lsp` does |
|---|---|
| opens the first file of a project, or saves one | Runs `rack --offline check`, with `--all` in a workspace, one at a time for each project. A save during a check has one more follow it. |
| | Marks each entry of the check's [`failures`](#failure-reports) at its line and column, and each of its goals on the goal's line. What has no place in a source file is marked in `rack.toml`, or `rack-workspace.toml`. A file that was edited since the check began keeps the marks it had. In a workspace, the files of the members that the check did not get to keep theirs too, and say that they are not checked. |
| | When the check fails for no fault of the code, such as `STALE_LOCK` or `TOOLCHAIN_MISSING`, marks the first line of the manifest and of every open file with that code and what to do, and shows it as a message once. |
| opens a `.antt` file | Starts the AnTT of the project's toolchain, confined with at most 8 GiB of memory and 4 cores, and passes hover, definition, formatting and semantic tokens on to it. It holds the toolchain, which cannot be removed meanwhile, and neither the project nor a check. |
| asks for the hover or the definition of a name in a `.rt` file | Answers from the source, with no check: the text of open files as they are, the cans of `rack.lock` from the cache, and the library of the project's toolchain. Hover gives the declaration with its contract, its conditions, whether it is total, its documentation and where it is from, in Markdown if the editor takes that. A can's files are laid out, read-only, in [the project's folder in rack's cache](#where-things-are) for a definition to open. A new `rack.lock` or toolchain counts from the next request on. The log says once what is missing. |
| asks for the hover or the definition of anything in the body of a function in a `.rt` file | Also asks `bin/rattle-names` of the project's toolchain, where it has one, for the type and for the item. It is given the crate's source files, as the editor has them, with the interfaces that the last check prepared for this `rack.lock` and toolchain, what the crate's [build script](#build-scripts) wrote for it, and its [features](#how-a-crate-is-compiled); before there are any, and while a check or another command holds the project and the program does not run yet, the source alone answers, and hover on a name says that what the types tell comes later. Where the toolchain has no such program the source alone answers, during a check and after it, and the log says so once. Where the source settles an item, that one is shown, and the log says if the program names another. The program is confined: it sees nothing of the project's folder and has no network, 1 GiB of memory and 1 core. One runs for each crate that is asked about, at most 4 at once, and ends after 5 minutes without a question. An answer that takes over 2 seconds, or 10 for the first, costs that answer and a new start; three ends within a minute leave the program alone until a file is saved. |
| asks which names can stand at a place in a `.rt` or `.rs` file (`textDocument/completion`) | Gives at most 200, the best first, and says with `isIncomplete` that there are more or that the next letter may bring others. In the body of a function `bin/rattle-names` lists them: it tries each with the compiler's own checker, and has 60 ms. Macros, and all names outside a body or where the program gives no list, are those that the source alone settles. Each entry has its signature or type, and the edit that puts the name in the place of the word there. A newer request for the same document has the older one answered at once with an empty list. |
| asks for more of such an entry (`completionItem/resolve`) | Adds its documentation, as hover shows it. |
| cancels a hover, a definition or a completion (`$/cancelRequest`) | Answers it at once with the error `RequestCancelled`. |
| opens a file of a can or of the toolchain | Answers hover and definition in it, and does not check it. |
| asks for the implementations of a function (`textDocument/implementation`) | Gives what `proofs/` declares for it: the answers to its goals, its proof by hand and its invariants. |
| asks for the declaration of a proof (`textDocument/declaration`) | Gives the function that it is about. |
| asks for code actions in a function | Offers to start the proof of a goal, where the last check gave a [`start`](#a-goal-under---json) and `proofs/` has no answer. |
| runs the command of that action | [Has the editor write the start](#the-start-of-a-proof). |

A name that neither the source nor the types settle, such as that of a function that a macro writes, leads nowhere: [the guide](../how-to/use-an-editor.md#see-what-a-name-leads-to) lists them.

It checks again by itself when `rack.lock`, the manifest at the project's top or the installed toolchains change.

#### The goals at a place

The protocol has no request for goals, so `rack lsp` has one of its own, for a panel beside the code. It says so with
`experimental.rackGoals` among its capabilities.

`rack/goals` takes a `textDocument` and a `position`, and answers for the function there, or for the function that the proof there is about:

| Field | What it holds |
|---|---|
| `rendered` | all of the below as plain text, for an editor to show as it is |
| `state` | what is known, as in the next table |
| `message` | the same in words, with why |
| `function` | its `name`, as the compiler has it, and `location`; null when no function is there |
| `goals` | the open goals, each with the parts that [`check --json`](#a-goal-under---json) gives, but with all that is known there in `known`; `answer`, the name of its proof; `location`, null once the function is edited; `canStart`, whether its proof can be started, or `whyNot`; `answered`, the location of an answer that `proofs/` declares and the check did not take, or null; and `lastSeen`, true for a goal that has an answer which does not check: it is as the last check before that listed it |
| `nearest` | the index of the goal nearest the position, or null |
| `moreGoals` | how many more the log has |
| `log` | the path of the check's log, or null when it left none |
| `errors` | the errors in the function without goals, and those in its proofs, each with `message`, `place`, `location` and `proof`, the proof's name |
| `advice` | what the compiler says about how to go on |
| `proofs` | what `proofs/` declares for the function, each with `name` and `location` |
| `functions` | where no function is: those of the file with open goals, each with `name`, `goals`, their number, and `location` |
| `checking` | whether a check runs: the rest is then the last one's |
| `edited`, `editedElsewhere` | whether this function, or something else of the project, was edited since the check |

| `state` | When |
|---|---|
| `openGoals` | the check listed open goals of the function |
| `noOpenGoal` | the check passed, and nothing was edited since. This alone says that no goal is open |
| `noneBeforeEdit` | the check passed, and something was edited since |
| `noneListed` | the check failed elsewhere and listed no goal of the function, which does not say that there is none |
| `proofFails` | a proof of the function's does not check |
| `doesNotCompile` | the code does not compile, so its goals are not known |
| `notChecked` | rack could not check the project; `message` says why |
| `notReached` | the check ended at the errors of another member of the workspace |
| `notCheckedYet` | no check has ended |
| `noFunction`, `noProject`, `unreadable` | the position has no function, the file is in no project, or its source does not read |

An editor that has `experimental.rackGoals` among its own capabilities is sent the notification `rack/goalsChanged` when a check starts and
when one ends: it then asks again.

#### The start of a proof

The command `rack.startProof` takes one argument with `uri`, the function's file, and `proof`, the goal's `answer`. It puts the goal's `start` into
`proofs/Lib.antt` with `workspace/applyEdit`, and shows it. The server writes no file: the text is in the editor, not saved, and undo takes it back.

| `proofs/Lib.antt` | What is written |
|---|---|
| is not there | the file, with the start |
| has the header that takes the target, `mod proofs ⦃this_target : ThisTarget⦄ where` | the imports that it lacks, after its last, and the proof at its end |
| lacks that header, and has only imports, as `rack init` makes it | the same, with the header above its first import |
| lacks it and has more, or has all else indented below it, which the compiler does not take | nothing: the header would change what it declares |

Text is only ever added. Nothing is written, and the command fails with the reason, when the function was edited since the check, when the compiler's
text is of a form that rack does not know, or when the comments of the file leave no line for it. When a file of `proofs/` declares an answer to the goal or to the whole function, saved or not, nothing is
written and that answer is shown. The action is offered only to an editor that takes edits with versions (`workspace.workspaceEdit.documentChanges`).

A new file in `proofs/` leaves `rack.lock` and the generated files as they are.

### Workspaces

A workspace is a folder with a [`rack-workspace.toml`](#the-workspaces-file), which lists the folders of its members:
projects that use each other from source, under one lock. rack finds it from a member's folder: it takes the nearest
one in the folder or above it. A project below a workspace that does not list it is refused.

| Command | In a member's folder | At the top, when the top is no member |
|---|---|---|
| `check`, `build`, `test`, `verify`, `doc` | for that member | for every member |
| `run`, `trace`, `can list`, `can prepare`, `add`, `remove`, `update` | for that member | refused, but for `run` and `trace` with `--member NAME`, and `can prepare` with [`--all` or `--member`](registry.md#several-members-at-once) |
| `lock`, `deps`, `fetch`, `toolchain use` | for the whole workspace | for the whole workspace |

| Flag | Meaning |
|---|---|
| `--member NAME` | With `check`, `build`, `test`, `verify`, `doc`, `run` and `path`: only for the member NAME. [`--bin NAME`](#several-programs-in-one-package) picks one of its programs. |
| `--all` | With `check`, `build`, `test`, `verify` and `doc`: for every member. |

Outside a workspace both are refused. `check NAME`, which checks some functions, takes one member.

A member is built with the members it uses, from their folders, with every proof of theirs [but those of their tests](#whose-tests-are-proved).
Members built together are built once, and [a large one](#large-members) in a build of its own. `check` checks them one after another, dependencies first, and stops at the first that
fails; the contracts of the members a member uses are taken as they are, as a can's are.

With `--json`, `build`, `test`, `verify` and `check` give a list `members` in a workspace, for one member too: each has
its `name` and the fields that a project alone has at the top (`target`, `artifactPath`, `tests`, `notRun`). The rest stays at the
top. A member's target is `@NAME//:NAME`, and errors name files from the workspace's top, such as `crates/wire/src/lib.rt`.

#### Whose tests are proved

A test is proved too: that it keeps to the contracts of what it calls. `build`, `test` and `verify` prove the tests of the members that
they are for, and leave out those of the members below. Nothing in a member rests on the tests of another, so its own proofs hold all the same,
and a false proof or contract in a member below still fails the command.

| Command | Proves | Runs |
|---|---|---|
| `rack test --member app` | `app`, its tests, and the members it uses without their tests | the tests of `app` |
| `rack test --all` | every member and its tests, each once | the tests of every member |

`build` and `verify` prove the same, and run no test. What only the tests of a member below need, a can or another member, is no part of the
command either. rack says how many members it left the tests of, as in `every proof checked, without the tests of 2 members below`, and counts none
that has no tests. `--json` names them in `testsNotProved`, and the trust report of `rack verify` marks each "without its tests".

A toolchain has to be able to leave a crate's tests out. Rattle toolchain 0.3.58 cannot, so with it the tests of the members below are proved too.

#### Large members

What a build proved counts once all of it has passed. So that a large crate's proofs are not lost with a failure in another crate, `build`, `test` and `verify` prove a member with
`large = true` in its `rack.toml` in a build of its own, after the members that it uses. Members that are not large share a build, so a
workspace without a large one is built at once.

Say that `js` and `webapi` are large, `html` is used by `webapi`, and `worker` uses `webapi`. `rack build --all` then makes four builds:

| Build | Members |
|---|---|
| 1 | `html`, and any other that uses no large one |
| 2 | `js` |
| 3 | `webapi` |
| 4 | `worker` |

- **What a build proved** is given to those after it, so nothing is proved twice. To start another build and take what is there costs a minute or two for a few small members, and
  several minutes where there is much to take.
- **For one member**, `rack build --member worker`, the large members below it are proved first in the same way, without their tests, unless
  their results are kept.
- **`rack verify`** gives a build only what the same command has proved before it. No kept, imported or published result is taken, and the
  trust report says in how many builds everything was proved.
- **`rack test`** first proves what other members need of a large one, in builds that run no test, and keeps those results. Then it runs the tests.
- **`rack verify --proof-files`** makes the same builds, after one more that proves the toolchain's logic and library alone
  ([how](#proof-files-of-a-large-program)). With Rattle toolchain 0.27.376 or older it makes one build of all.

When a proof is false or a member does not compile, rack stops at that build. The members of the builds before it are built, and the next
command does not build them again; `notBuilt` in [the failure](#failure-reports) names those that rack did not get to. A test that fails does not
keep the tests of the other builds from running.

This needs a toolchain that can take proof results. With another, such as 0.3.58, all members are in one build.

**For a can**, `large = true` has its programs proved and tested one after another too, by `rack can prepare` and by the registry, which checks such a can on a computer with more memory. The registry proves every can below the one that it checks too, and each large one of them in a build of its own first.

### Tests by name

`rack test NAME` runs one test, or a few:

- When NAME is a test's whole name, as rack prints it, such as `wire::tests::adds`, that test alone runs.
- Otherwise every test whose name contains NAME runs: `adds` runs `wire::tests::adds` and `wire::tests::adds_twice`.

It takes one NAME. In a workspace, each member that the command is for matches it against its own tests, and one that has
none runs none.

The project is built and every proof checked as without NAME, so it fails with `PROOF_FAILED` for a false proof anywhere in
the project. What is shorter is the run of the tests, and what you read of it. rack names the tests that ran, and says how many
did not. A test that was left out cannot fail the command, so run `rack test` before you rely on the project.

A NAME that no test has fails with `INVALID_ARGUMENT`, and so does one that only tests with `#[ignore]` have. The error
lists the project's tests, the closest first. It comes after the build, since the compiler is what knows every test, unless all
the tests have passed and nothing has changed since.

### How long tests may take

As long as they need: rack ends none for its time. It names a test that has run for a minute, so that you see which it is, and Ctrl-C ends it with the others.
The tests of a crate run one after another.

The registry [gives one test 60 seconds](registry.md#what-a-cans-build-may-take), so split a test of a can that needs more into several.

### A project without tests

A project needs no test: what is proved of it does not rest on one. A test is a function with `#[test]`, in any file under
`src/`. When no source there shows a test, `rack lock` writes a `BUILD.bazel` with no test target, since Rattle's rule for tests
refuses a crate that has none. A `#[cfg(test)]` counts as showing one, so take it away with the last test.

`rack test` then builds the project with every proof checked, says that it has no tests, and succeeds. `rack verify` says it in the
trust report, and `rack can prepare` builds the can. Each of them, and `rack build`, asks the compiler too, which sees what macros write. When a
macro of another crate writes a test that no source shows, they fail with `TEST_FAILED`, because the test would not run: write
`#[test]` on a function in `src/`, and run `rack lock`.

Your first test makes `BUILD.bazel` out of date, and commands that build fail with `STALE_LOCK` until you run `rack lock`. So does
taking the last one away.

### Where updates come from

A released rack is updated from the channel it was released on, `release` or `nightly`, which `rack doctor` names in its
`release-line` line. A rack built from source has none: it checks for nothing, and `self check`
and `self update` say so and fail with `INVALID_ARGUMENT`. So does `self update` on a rack that is not set
up, and on one that a package manager installed, naming that manager's command.

### The daily check

At most once a day, when a command ends, rack starts `rack self check --background`: a process of its own, at
the lowest priority, which the command does not wait for. It looks where `self update` does,
asking once and giving each request 10 seconds, and records the newest release. When that is newer than
your rack, a later command in a terminal says so on stderr, at most once a day, but not with `--json` or `-q`:

```text
hint: rack NEWEST is available (this is VERSION): run `rack self update` to update
```

The same process fetches the list of [promoted toolchains](#the-promoted-toolchain), and where a program is installed the catalog, so that rack learns what was revoked. When that is an
[installed program](#installed-programs), a can in it or the toolchain that built it, the next command in a terminal says so on stderr, at
most once a day, with the reason and the command that removes the program:

```text
warning: the installed NAME VERSION was revoked: REASON: `rack uninstall NAME` removes it
```

It goes by the catalog fetched last, so it says it with `--offline` too, and in a rack built from source; but not with `--json` or `-q`, in CI, or after
`run`. The program still starts.

rack never updates itself on its own. No newer rack is looked for or told of:

- in CI: when `CI`, `GITHUB_ACTIONS`, `GITLAB_CI`, `BUILDKITE`, `JENKINS_URL`, `TF_BUILD` or
  `TEAMCITY_VERSION` is set, to anything but `false` or `0`;
- with `RACK_SELF_UPDATE_CHECK=off` (`on` is the default, and any other value an error);
- with `--offline`, and by `rack run`, `rack setup` and `rack self`;
- by a rack built from source.

A check that fails says nothing. It is recorded for `rack doctor`, and tried again a day later.

## Exit statuses and error codes

| Exit | Codes | Meaning |
|---|---|---|
| 0 | | Success. |
| 2 | `INVALID_ARGUMENT`, `INVALID_MANIFEST` | The command line, or `rack.toml`, is wrong. |
| 3 | `UNSUPPORTED_HOST`, `TOOLCHAIN_MISSING`, `CACHE_MISS` | A host prerequisite, the toolchain or a cached input is missing. |
| 4 | `NETWORK`, `SIGNATURE`, `INTEGRITY`, `REVOKED` | A download failed, or what was downloaded or cached is not authentic, intact, current or allowed. |
| 5 | `YANKED`, `STALE_LOCK`, `RESOLUTION` | The dependency graph cannot be resolved, or the lock does not match. |
| 6 | `BUILD_FAILED`, `PROOF_FAILED`, `TEST_FAILED` | The build, a proof or a test failed. |
| 7 | `IO`, `LOCKED` | A file could not be read or written, or another rack operation holds the lock. |
| 8 | `POLICY` | A can breaks the registry's publication policy. |
| 9 | `INTERNAL` | A defect in rack. |
| 10 | `UNFINISHED` | The build, a proof, a test run or a check was ended before it had an answer: by a signal, a limit or a crash, or it could not start. It decides nothing about the code or its proofs. |
| 130 | `CANCELLED` | You cancelled the command with Ctrl-C, or declined its question. |

Once `rack run` has started the program, the exit status is the program's own.

### Failure reports

A failure prints `error:` with what is wrong, what is known of it on the lines below, and, where there is something to do
next, a `hint:`. Where it names a log that `rack path log` finds, a line says how to read it: `less "$(rack path log)"`.
A build, proof or test that fails (exit 6) says what in your code failed. The text gives each failure under
the message; `--json` gives them in `error.details`:

| Field | What it holds |
|---|---|
| `failures` | up to 20 failures, in the order reported; left out when neither the compiler nor the test runner names one |
| `moreFailures` | a number: how many more the log has; left out when there are none |
| `log` | the file that holds the whole message |
| `diagnostics` | without `failures`: the part of Bazel's output that says what went wrong |
| `exitCode` | a number: Bazel's exit status; left out by `check`, which runs no Bazel |
| `notRun` | a number, from `test NAME`: how many tests NAME left out; left out itself when there are none |
| `notBuilt` | from `build`, `test` and `verify` in a workspace with [large members](#large-members): the members that rack did not get to, with commas between |
| `notChecked` | from `check` in a workspace: the members after the one that failed, which it did not get to, with commas between |
| `logNotKept` | in place of `log`: why the reports could not be written |
| `signal` | with `UNFINISHED`: the name of the signal that ended the step, such as `SIGTERM`, when one did |
| `limit` | with `UNFINISHED`: `scratch`, when the [disk was full](../how-to/troubleshoot.md#a-full-disk), or a registry's build [wrote more than it may](registry.md#what-a-cans-build-may-take) |
| `scratchLeft` | a number: the fewest bytes that were free where the command wrote; left out when 1.6 GiB always were |

What was ended before it had an answer (exit 10) names what ended it, and has no `failures`.

A failure of the compiler, a proof's included, has `message`; `file`, `line` and `column` when the compiler gives
them; [`goals`](#a-goal-under---json), up to 10; `moreGoals`, how many more the log has; `advice`, what the compiler says below the
goals about how to go on, such as an invariant to give; without goals, the rest of the message in
`text`; and `note`, what rack itself says of it, where [it knows the cause](../how-to/troubleshoot.md#build_failed-proof_failed-test_failed-exit-6). The error's own `message` is then the first of these notes.
A failure of a test has `test`, its name; `reason`, the test runner's, such as `panicked`;
`message`, `file`, `line` and `column`, the panic's, when the test prints them; `output`, the end of what the test
printed otherwise; `note`, for one that panicked without a message, what that can be; and `declaredFile` and
`declaredLine`, where the project declares it. A field with nothing to hold is left out. Long lines and long texts are cut, and say so: the log has them whole.

### A goal under --json

An entry of a failure's `goals` has the goal for a person in `text`, and the same in its parts, in the compiler's own words, for a program:

| Field | What it holds |
|---|---|
| `name` | the goal's name, such as `returns`. The function's name, a dash and this is the name of its answer in `proofs/` |
| `line` | the line of the code that has to meet it |
| `text` | what is not proved, where, and why, in at most 20 lines of 400 characters |
| `statement` | what has to hold |
| `names` | what the names in it stand for, such as `value = args.value` |
| `why` | why it is open, with values that break it when the prover can tell that it is false; left out when the prover says nothing |
| `known` | what is known where the goal stands beyond what is known at the goals before it: with theirs, in order, it is all that is known. Where nothing more is, it is left out. A line `-- no longer known: NAME` takes back an earlier one |
| `cut` | true when one of these four is not whole, and left out otherwise |
| `start` | what the compiler gives to start the goal's proof from, never cut. It gives this for one goal of a function: that of the next comes once this one is answered |

`statement`, `names`, `why` and `known` have at most 200 lines of 4,000 characters each. A longer line ends in ` …`, and a longer part in a line that
says how many more the log has. Those of all the goals of one failure have at most 64 KiB together: the part that goes beyond ends in `… the rest is in
the log`, and so do those after it. `cut` is true for each of these goals.

### Where the reports are

They are in `reports/`, in [the project's folder in rack's cache](#where-things-are). `rack path log` prints the path of the one to read.
Each command replaces its own files there, whether it succeeds or fails. `can prepare --recipe` writes them to `reports/` in its `--out` folder:

| File | Written by | What it holds |
|---|---|---|
| `proof-results.json` | `build`, `run` | of the last build that ran, each proof step with its key, and where its result was taken from: `own`, `imported`, `published`, or null when it ran; and in `notProved` the cans whose proofs were left out, and in `testsNotProved` the members [whose tests were](#whose-tests-are-proved) |
| `build.log` | `build`, `run`, `can prepare` | all that Bazel and the compiler wrote |
| `test-build.log` | `test`, `can prepare` | the same, for the build of the tests |
| `test.log` | `test`, `can prepare` | all that the tests and their runner wrote; absent when the tests did not run, or there are none. In a workspace, `test.NAME.log` for each member NAME that `test` tested |
| `verify.log` | `verify` | all that Bazel and the compiler wrote |
| `check.log` | `check` | all that the compiler wrote; absent when the check passed |
| `trace.log` | `trace` | the same, for the build of the trace |
| `build-events.json`, `test-events.json`, `verify-events.json`, `trace-events.json` | the same commands | Bazel's build events |

The logs hold what was written as it was, so they name files by their paths inside rack's sandbox: there,
`/scratch/workspace` is the project, or holds each member NAME of a workspace in `.rack/members/NAME` there, which Bazel calls
`external/can.NAME+`. `check.log` names them from the project's folder.

`install` and `uninstall` have the program that they are for, and wait for another that has it. `install --path` takes the project too, while it builds.

### Installed programs

`rack install` puts the files of a program in `programs/NAME/VERSION/` of rack's data folder, and its command in `bin/` there, which
`rack setup` puts on `PATH`. The command is a link into the program's folder, and is switched in one step once everything is
there. An install that is cut off leaves the version before or the new one, never a mixture.

- **What it is built from.** The can's source, checked against its digest in the catalog; the versions of its cans that its `rack.toml`
  asks for, as when it was published; and the newest toolchain that the registry checked it with and that is not withdrawn. The
  tests are not built, and the cans that [only they need](#cans-for-the-tests-alone) are neither fetched nor proved.
- **A file that is not rack's.** Where one is in the command's place, nothing is built and it stays.
- **Another command of the same name.** rack says what the name ran until now, or what comes before it on `PATH`.
- **An old version that still runs** keeps its files until rack next installs or uninstalls a program. A program may hide from your other processes; rack then asks Linux
  whether a file of it is being executed. Linux 6.11 to 6.11.10, 6.12 and 6.12.1 do not say: there the files stay while any process of yours hides, and rack says so.
- **A failed build** leaves its logs in `installing/NAME/reports/` of the cache, and the message names the one to read. `rack cache prune` removes them.
- **What stays.** `cache prune` and `toolchain remove` leave installed programs as they are: they need neither to run.

#### Files beside an installed program

What a program needs beside it, such as another program in C, fonts or other data, its [build script](#build-scripts) leaves in the folder that the variable
`RACK_INSTALL_DIR` names. `rack.toml` has no line for it. [The guide](../how-to/install-files-with-a-program.md) has an example.

- **rack installs that folder whole,** at the same top as the programs of the package: a file `share/a.ttf` there lies in `share/` beside them. It keeps each file's digest, and
  updates and removes all of it together. Names may be any, but no two may differ only in upper and lower case, which a Mac takes for one. A file can be started where it could be in that folder, and a link is followed and may not lead out.
- **The command** is the file at the top with the package's name, whether that is `src/main.rt`'s program or one that the script left. The others are then on nobody's `PATH`.
  Where there is no such file, each program of the package is a command, as with Cargo.
- **The folder is empty** each time that the script starts. rack runs the script again when what it left there is not as it was. No build reads it.
- **`rack run` starts a program without that folder:** only the installed program has it.
- **What Rattle did not make is not proved.** rack names the programs among it as `foreign`.
- A file that the script leaves where a program of the package goes is refused.

### Programs for the whole computer

`sudo rack install --system NAME`, or with `--path DIR`, installs a program for every user of a Linux computer:

| What | Where |
|---|---|
| its files | `/opt/rattlerack/programs/NAME/VERSION/`, which everybody can read and root alone can write |
| its commands | `/usr/local/bin/`, a link for each; a file there that is not rack's stays, and nothing is installed |
| its profile, where you ask for one | `/etc/apparmor.d/rack-NAME` |

- **Who builds.** You do: rack starts itself again as the person who typed `sudo`, with their rights, home folder and session and with none of root's. So a build script never
  runs as root. root takes what was built, checks that it is a program and lies in its own folder, and puts it in place. That the program is what its source
  gives, root takes from you, as with `sudo make install`. A root that nobody is behind, as in a container, builds by itself, and then a build script has root's rights.
- **What is not built again.** Where you have the program by its name in your own place, in the version and with the toolchain that would be taken now,
  root takes a copy of that. It is built where a file of yours is no longer as it was built, something in it was revoked, you ask for `--force`, or you ask for
  `--verify` and not every proof of yours was checked here. With `--path` it is built from the project as it is now, by `build`'s rules, which make nothing again that did not change.
- **Which rack.** root runs only a rack that nobody but root can change, by its file or a folder above it. rack refuses another, and says how to give root a copy.
- **The profile.** With `--allow-user-namespaces`, the program gets one where Linux has the setting `kernel.apparmor_restrict_unprivileged_userns`, whether or not it is on.
  Elsewhere none is needed, and rack says so. The profile is rack's own text. It lets the commands of the program make user namespaces, in each version, and
  keeps nothing else from them. It holds before a command leads to the program, and goes with it. If AppArmor refuses it, what was installed stays.
  Where that setting is on and a program is installed without a profile, for you or for all, rack says after the install which command gives it one, since it cannot tell whether the program needs it.
- **An update** is the same command again, with the same options: without `--allow-user-namespaces` the profile goes, and rack says so.
  The commands that `rack install --list` gives have the option where the program has a profile, and `--verify` and `--bin NAME` where it was installed with them.
  `sudo rack uninstall --system NAME` removes it all. `rack self uninstall` leaves these programs.

## Files

| Path | What it holds |
|---|---|
| `$XDG_DATA_HOME/rattlerack/` (default `~/.local/share/rattlerack/`) | `bin/rack`, the installed rack, and the commands of installed programs; `env` and `env.fish`, which put `bin/` on `PATH`; `setup.json`, what `rack setup` did; `toolchains/ID/`, each installed toolchain, read-only; `installs/ID.json`, its install record; `programs/NAME/VERSION/`, each [installed program](#installed-programs), and `VERSION.json` beside it, what it was built from; `replaced/NAME-ID/`, for each project copies of the files that you edited by hand and rack replaced. Nothing clears them, since nobody can make them again |
| `$XDG_CACHE_HOME/rattlerack/` (default `~/.cache/rattlerack/`) | `cas/sha256/DIGEST`, checked archives; `prepared/DIGEST/`, what quick checks read of a toolchain, about 1.1 GB; `proofs/DIGEST/`, the proof results kept for a toolchain, at most 10 GiB for all: `own/`, `imported/` and `published/`; `projects/NAME-ID/`, [what rack makes for each project](#where-things-are); `scratch/`, on Linux, what a build writes while it runs; `installing/NAME/`, where `rack install` builds; `catalog/SEQUENCE.json`, the catalogs, and `platforms/SEQUENCE.json`, the platform list of each, which gives every toolchain's archive for each platform; `cans/SEQUENCE.json`, the list beside each of [the cans that older racks do not know](registry.md#a-can-that-an-older-rack-does-not-list); `promotions.json`, the newest list of promoted toolchains, and `promoted-toolchain.json`, when rack last told of one and which you declined; `trust-state.json`, the newest catalog's number and digest; `self-update.json`, what the last check for a newer rack found, and `self-update.log`, what it printed |
| `$XDG_CONFIG_HOME/rattlerack/config.json` (default `~/.config/rattlerack/`) | the default toolchain |
| `PROJECT/rack.toml` | [the manifest](#the-manifest) |
| `PROJECT/rack.lock` | the portable lock: catalog sequence and digest, toolchain, the project's manifest and generated files by digest, every selected can and its digest; commit it |
| `PROJECT/MODULE.bazel`, `PROJECT/BUILD.bazel` | generated from the manifest and lock; commit them or regenerate them |
| `PROJECT/.agents/`, `PROJECT/.claude/` | after `rack skills`: [the skills of an AI agent](#an-agents-skills); commit them |

In a workspace, `rack.lock` is at its top, beside `rack-workspace.toml`, and members have none.

A cache on another disk than your home folder's works as well: set `XDG_CACHE_HOME` to a folder there. What quick checks keep takes
the most room, from tens to hundreds of megabytes for each project.

### Where things are

A project holds only what you commit. All that rack makes for it goes to a folder of its own in rack's cache,
`$XDG_CACHE_HOME/rattlerack/projects/NAME-ID/`, where NAME is the name of the project's folder and ID is made from its whole path. Do
not build that path yourself: rack prints it.

| Command | Prints the path of |
|---|---|
| `rack path` | what the last build that passed made: the program, or a library's compiled interface. stderr says when that was. At the top of a workspace, name the member with `--member NAME` |
| `rack path log` | the log of the last command that failed, until that command passes; if none failed, the last log |
| `rack path report` | the trust report of the last `rack verify` |
| `rack path docs` | the first of the [reference pages](#reference-pages) |
| `rack path toolchain` | the folder of the installed toolchain that the project selects: `rattle/library/` there has the sources of the standard library, and `bin/` the compiler and AnTT |

It prints one path on stdout and nothing else there, so that a script can use it:

```sh
cp "$(rack path)" ~/programs/demo
```

It waits for no other command, so it answers while a build runs, and it makes and installs nothing. What is not there fails with
`CACHE_MISS` (exit 3), and the message says which command makes it. A toolchain that is not installed is `TOOLCHAIN_MISSING` (exit 3).

| In the project's folder | What it holds |
|---|---|
| `out/` | what was built: `NAME`, or `NAME.EXT` for each file of a library. Beside a program that was proved as a whole on a Mac, `NAME.verdict.reach.json` has what its verdict does not cover, and beside one with foreign code there, `libNAME_image.dylib` has that code |
| `scripts/` | what the last run of each [build script](#build-scripts) left, and the compiled script |
| `reports/` | [the logs](#where-the-reports-are) and the trust report |
| `check/` | what the quick check keeps for the next one |
| `doc/` | the reference pages |
| `builds/` | records of the last build of each member and of the last pass of its tests, by which rack tells [whether to build or test](#when-rack-builds) |
| `with/ID/` | of commands [with another toolchain](#with-another-toolchain): the same folders, and in `files/` its lock and build files |
| `editor/` | for `rack lsp`: `cans/`, the files of the locked cans, read-only, and how AnTT finds the project's files, while it runs |
| `project.json` | the project's path, and when rack last worked on it |

Only you can read the folder. To let somebody else run a program, copy it out.

Each folder on disk is a project of its own. Two worktrees of a repository, or a project and its copy, never take each other's builds,
logs or records. A project that you move is new to rack, which builds it again.

Where a project has a `.rack/` of an earlier rack, the first command that works on the project removes it and says so. rack reads nothing
in it. It moves copies of files that you edited by hand to `replaced/`, and leaves files there that rack did not make.

### What rack keeps and clears

What rack makes for a project stays as long as the project does. `rack cache list` shows how much that is:

```text
PROJECT                LAST USED             BUILT     CHECKS      TOTAL
/home/you/demo         14:02                2.1 MB   131.0 MB   133.4 MB
/home/you/old (gone)   09:40 on 2026-11-12  1.0 MB    94.2 MB    95.3 MB
For all projects: archives 906.5 MB, prepared toolchains 1204.3 MB, proof results 8192 bytes
```

A project is gone when its folder is not there, or has no `rack.toml` or `rack-workspace.toml` any more. One that you moved is gone from
its old place.

| What | Cleared by |
|---|---|
| all that rack keeps for a project that is gone | `rack cache prune`; or rack itself, once it is 7 days since a command worked on the project, so that a disk that is not plugged in loses nothing at once |
| what quick checks keep | rack itself, where that of all projects together takes more than 10 GiB, or leaves less than 10 GiB of the disk, free or held by rack's other files. That of the least recently used goes first, and the next check there prepares it again |
| all that rack keeps for a project of yours | `rack cache prune --here`, `--project PATH` or `--all` |

rack tidies by itself at the end of `check`, `build`, `test`, `verify`, `fetch` and a `run` that built, and says what it cleared. Nothing of rack
runs in the background for it.

Some things stay, whatever you clear:

- copies of files that you edited by hand, in `replaced/`. `rack self uninstall` leaves them too, and says where they are;
- what a command is using, and files that an editor has open;
- a change of a project's files that rack was cut off in. rack finishes it first, and where it cannot, since the project is gone or a file was edited
  meanwhile, it leaves the files and names them.

## The workspace's file

`rack-workspace.toml` lists a workspace's members, in TOML, at most 64 KiB:

```toml
schema = 1
members = [
    "crates/wire",
    "crates/policy",
]
```

| Field | Value |
|---|---|
| `schema` | `1` |
| `members` | the members' folders, each with a `rack.toml`, at most 256: paths from this file with `/` between names, no `..`, no link and no pattern. `"."` is the file's own folder. |

A member's name is the one in its `rack.toml`, whatever its folder is called. A member may lie below another, but not in
its `src/`, `specs/`, `proofs/` or `lemmas/`. rack refuses the workspace, naming the members, when a folder is listed twice,
two members have one name, they select different toolchains, one depends on a member that is a program or that is older than
it asks for or of another major version, or they depend on each other in a cycle.

In a member's `dependencies` and `test-dependencies`, a member's name is that member, never a can of the registry, and so it is for a can that asks
for the name.

## The manifest

`rack.toml` is a project's one manifest, in TOML, at most 64 KiB:

```toml
schema = 1
name = "frames"
kind = "lib"
version = "0.1.0"
toolchain = "0.1.0"
description = "Frames over packets"
homepage = "https://example.org/frames"
license = "Apache-2.0"

[dependencies]
packets = "1.0.0"
```

| Field | Value |
|---|---|
| `schema` | `1` |
| `name` | a lowercase letter, then up to 47 of a–z, 0–9 and `_`, the last not `_`; not [a name already taken](#names-already-taken) |
| `kind` | `"bin"` or `"lib"` |
| `version` | the project's own [version](#versions) |
| `toolchain` | the toolchain's id |
| `description`, `homepage`, `license` | one to 256 characters, an HTTPS URL, and an SPDX licence expression, such as `"MIT OR Apache-2.0"`: [the licences that a can may be under](registry.md#licences). Only publishing needs them. rack 0.409 and older refuse a `rack.toml` whose `license` is not Apache-2.0, MIT, BSD-2-Clause, BSD-3-Clause, ISC or Zlib |
| `license-files` | licences, notices and the like that lie in other folders of the repository, by their paths from its root, such as `["third_party/zlib-LICENSE"]`: [a can has them too](registry.md#licence-files). May be left out, and needs rack 0.500 or newer |
| `const-eval` | `true` lets a constant or a static [use another crate's code and layout](../how-to/everyday-work.md#use-another-crate-in-a-constant), and lets proofs know its value. `rack init` writes it, and `rack lock` adds it where the file has no line for it. For a crate that has no use for it, it changes nothing. `false` turns it off, and stays |
| `large` | `true` when [proving the crate takes more memory than there is](../how-to/troubleshoot.md#a-limit-that-stops-a-build): its theorem is then proved with 4 threads in place of 12, and no other theorem beside it, and in a workspace the crate has [a build of its own](#large-members). It changes nothing of what is proved; may be left out when it is `false`. It needs rack 0.337 or newer, and so does whoever uses [a published can with it](registry.md#a-can-with-a-key-that-an-older-rack-does-not-know) |
| `links` | for a crate with a [build script](#build-scripts): [the C library that it alone brings](#one-crate-for-each-c-library), such as `"z"` for libz, of letters, digits, `_` and `-`; may be left out |
| `crate-features`, `crate-edition`, `crate-env` | [how the crate is compiled](#how-a-crate-is-compiled); each may be left out |
| `dependencies` | each direct dependency's minimum [version](#versions), by name, in any number; may be left out |
| `build-dependencies` | the same for the cans that [the build script](#build-scripts) uses. One of them may be in either of the other tables too |
| `test-dependencies` | the same for the cans that [only the tests need](#cans-for-the-tests-alone); a can is here or in `dependencies`, not in both. It needs rack 0.320 or newer |

rack refuses any other key, a key given twice and a value of the wrong type, naming the field and its line.
`rack add`, `remove`, `update` and `toolchain use` change only the entry they are about: the layout and the
comments stay as you wrote them. The lock names the manifest by its content, so spacing, key order and
comments never make it stale, and neither does the project's own `version`; any other changed value does.

### How a crate is compiled

Three lines say what Cargo or the author's own `BUILD.bazel` would. They do no more than `crate_features`, `crate_edition` and `crate_env` do there:

```toml
crate-features = ["std", "simd"]
crate-edition = "2021"

[crate-env]
CARGO_PKG_VERSION = "1.2.3"
```

| Line | What it does |
|---|---|
| `crate-features` | each is true in `cfg(feature = "..")` in the crate's `.rs` files, and the crate's [build script](#build-scripts) finds `CARGO_FEATURE_` with its name. Without the line none is true, and code under one is left out. At most 64, each of letters, digits, `_`, `-`, `+` and `.` |
| `crate-edition` | the edition that the crate's `.rs` files were written for: `"2015"`, `"2018"`, `"2021"` or `"2024"`. Before 2024 some temporaries, such as a lock's guard, are dropped later. Without the line the rules are those of 2024 |
| `crate-env` | what `env!` and `option_env!` find, beside what the crate's build script gives them. At most 64, each value one line of at most 1024 bytes without `"` and `\` |

They are for this crate alone, and for its tests: nobody who uses the crate can choose others. `rack lock` writes them into `BUILD.bazel`, which a can has too, so whoever takes the can builds and proves the crate with the same.

`crate-env` cannot name a variable that the compiler, rack or Bazel sets itself. These are refused:

- `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_LINKS`, `CARGO_MANIFEST_PATH`, `CC`, `DEBUG`, `HOME`, `HOST`, `NUM_JOBS`, `OPT_LEVEL`, `OUT_DIR`, `PATH`, `PROFILE`, `RUSTC`, `RUSTFLAGS`, `TARGET`, `TEST_TMPDIR` and `TMPDIR`;
- every name that begins with `ANTT_`, `BAZEL_`, `CARGO_CFG_`, `CARGO_FEATURE_`, `DEP_`, `DYLD_`, `LD_`, `RACK_`, `RATTLE_` or `XDG_`.

These lines need rack 0.500 or newer, and so does whoever uses [a can with one of them](registry.md#a-can-that-an-older-rack-does-not-list).

### Versions

A version is `MAJOR.MINOR.PATCH`, three numbers without leading zeros, as Cargo and crates.io have it ([Semantic Versioning 2.0.0](https://semver.org/)). Two things may follow:

| | Example | |
|---|---|---|
| a pre-release | `0.1.0-preview.23`, `1.0.0-rc.1` | parts of letters, digits and hyphens, with dots between them, after `-`. It comes before its release |
| build metadata | `2.0.9+zstd.1.5.5` | the same, after `+`. It is part of the version, and has no part in the order nor in what a dependency takes |

Pre-releases are ordered by their parts, the first that differs deciding: numbers as numbers, words by their characters, numbers before words, and fewer parts before more. So
`0.1.0-preview.9` comes before `0.1.0-preview.23`, and that before `0.1.0`.

A dependency's minimum takes a later version of the same major number. It takes a pre-release only when it names one of the same three numbers: `0.1.0-preview.9` takes `0.1.0-preview.23` and
`0.1.0`, and `0.1.0` takes no pre-release. Where one crate asks for `1.1.0-rc.1` and another for `1.0.0` of the same can, no version suits both, and `rack lock` names the two and stops with `RESOLUTION` (exit 5).

Where no version is given, the newest is the greatest that is no pre-release, or where a can has pre-releases alone, the greatest of those. `rack install NAME` takes no pre-release: name its version.

No two versions of a can differ only in what follows the `+`, or only in upper and lower case: the second is refused. Each number may have up to 64 bits. A version has at most 86 bytes, because files that are
published for it have it in their names. The id of a toolchain is three numbers alone.

rack 0.409 and older take three numbers alone, of nine digits at most, [and do not find a can with another version](registry.md#a-can-that-an-older-rack-does-not-list).

### Several programs in one package

As with Cargo, a package of `kind = "bin"` may have more programs than `src/main.rt`: each file `src/bin/NAME.rt`, and each folder
`src/bin/NAME/` with a `main.rt`, is a program NAME. `rack.toml` needs no line for them. `src/main.rt` may then be missing.

NAME may have hyphens. In Rattle and in proofs the crate of `src/bin/page-worker.rt` is then `page_worker`; `--bin`, the build script and `rack install` call it `page-worker`.

```text
flint/
  rack.toml
  build.rt              the build script, for all of them
  src/main.rt           the program flint
  specs/  proofs/       those of src/main.rt
  src/bin/worker/
    main.rt             the program worker
    page.rt             a module of worker
    specs/  proofs/     those of worker
  src/bin/tiny.rt       the program tiny, which has neither
```

**Each program is a crate of its own,** with its own name, specifications, proofs and tests. So each has its own limits on
[what its functions may do](registry.md#what-a-cans-functions-may-do). **Only a program in a folder of its own, `src/bin/NAME/`, can have specifications, limits and proofs;** one that is a single file, `src/bin/NAME.rt`, has none. They share no code: what two of them need goes into a library, such as another member of a
[workspace](#workspaces). `specs/`, `proofs/` and `lemmas/` at the package's top are those of `src/main.rt`, and are refused where there is none.

**A program is built and proved with the cans that its own files name, and with no other of the package's.** A source names a can by a path, such as
`tincan::seal`, and a file of specifications or proofs by `Rattle.tincan`.

The [build script](#build-scripts) runs once, for all of them, and each finds what it wrote. What it has linked goes to the programs whose sources have foreign code,
and `cargo::rustc-link-arg-bin=NAME=FLAG` to the program NAME alone.

| Command | Programs |
|---|---|
| `check`, `build`, `test`, `verify`, `doc` | all of the package, or the one that `--bin NAME` names |
| `run`, `trace`, `path` | the one that `--bin NAME` names, which may be left out where there is only one |

`rack.lock` and the generated Bazel files are the package's. Its `BUILD.bazel` has the rules of `src/main.rt` and the build script alone, and in the value `PROGRAMS` [the libraries](#rattles-libraries) of each other program,
which rack lays out in a folder of its own as it builds. With `large = true` each has [a build of its own](#large-members), one after another, so that they never need their memory at once.
With `--json`, `build`, `test`, `verify` and `check` give a list `members` with each program, as in a workspace.

rack refuses what it would otherwise not build: a file or folder in `src/bin` that is no program, a folder `src/bin/NAME/` without a `main.rt` beside the file `src/bin/NAME.rt`, a program with two roots, two whose crates would have one name, such as `a-b` and `a_b`, and one with the name of its package, of a member or of a can that the package uses. 

**Such a package is [published](../how-to/publish-a-can.md) as it is.** Its can has all of its programs and its build script. The registry builds, proves and tests each program, and `rack install NAME`
installs them together, as `rack install --path` does from the folder.

### Build scripts

A `build.rt` beside `rack.toml` is the crate's build script. rack compiles it and runs it before the crate, as Cargo does with `build.rs`, and
`rack.toml` needs no line for it. [How to write one](../how-to/write-a-build-script.md) has an example. It needs a toolchain that
can run one: `rack lock` refuses another by its name. **An older rack does not know of the file:** yours does if `rack add --help` names `--build`. An older one's `rack lock` writes a `BUILD.bazel` without the
script, and the build then fails where the crate needs what the script makes. Run `rack lock` with a newer one to put that right.

**It is not confined as you build.** It runs with your rights, your variables and the network, and may start any program of the computer. Only its compiling and the
rest of the build are in [the sandbox](../explanation/trust-and-proofs.md#why-builds-are-confined). It is not proved.

**In `rack can prepare` and at the registry it is confined.** There each script, the crate's own and those of the cans below it, runs in the sandbox:

| It has | It has not |
|---|---|
| the files of its can, in a copy that it may change | any other file of yours |
| the system's programs, libraries and headers, those in `/usr` or, on a Mac, Apple's Command Line Tools | what lies elsewhere, such as in `/opt` or your home folder |
| the variables below, and `PATH`, `HOME` and `TMPDIR` of the sandbox's own | your variables, `CC` among them |
| what the scripts of the crates that it uses left, to read | the network |
| what was [downloaded for it](#downloads-of-a-confined-script) | |

rack takes what it wrote to `OUT_DIR` and `RACK_INSTALL_DIR`: files and links among them, at most 16384 and 1 GiB together, with no two names that differ in case alone. It has 2 hours. A library is
looked for in its can's folder, `OUT_DIR` and the system's folders, and a `cargo::rustc-link-search` of any other is refused. What such a run left is kept for no other command.

**When it runs.** `check`, `test`, `build`, `run`, `verify` and `install --path` run it, and so does [an editor](../how-to/use-an-editor.md) that checks
the project. `add`, `lock` and `fetch` do not. It runs again when its text, a crate that it uses or the toolchain has changed, or something that it named:

| It printed | It runs again when |
|---|---|
| `cargo::rerun-if-changed=PATH` | the file holds something else, or a file in that folder does or comes or goes; and each time if there is nothing of that name |
| `cargo::rerun-if-env-changed=NAME` | the variable has another value |
| neither | any file of the crate has changed, but for hidden ones and other crates' folders |

rack compares what files hold and never their dates. `rack verify` always runs it, with an empty `OUT_DIR`. In a workspace, the scripts of the members
below run too, and first.

**What it is told.** It starts in the crate's folder, with `OUT_DIR`, [`RACK_INSTALL_DIR`](#files-beside-an-installed-program), `CARGO_MANIFEST_DIR`, `TARGET`, `HOST`, `NUM_JOBS`, `PROFILE`, `OPT_LEVEL`, `DEBUG`,
`CARGO_PKG_NAME`, `CARGO_PKG_VERSION` with its `_MAJOR`, `_MINOR`, `_PATCH` and `_PRE`, and `CARGO_CFG_UNIX`, `CARGO_CFG_PANIC` and `CARGO_CFG_TARGET_` with `ARCH`, `OS`,
`ENV`, `FAMILY`, `VENDOR`, `ENDIAN` and `POINTER_WIDTH`. Each of the crate's [features](#how-a-crate-is-compiled) is a variable that begins with `CARGO_FEATURE_`. A crate with `links` finds its library in `CARGO_MANIFEST_LINKS`, and a crate that uses
one finds [what that says of it](#one-crate-for-each-c-library) in variables that start with `DEP_`.

**What it says.** Of the lines that it prints, rack reads those that start with `cargo::`, or `cargo:` as Cargo first had it:

| Line | What rack does |
|---|---|
| `cargo::rustc-env=NAME=VALUE` | gives the crate the variable, for `env!`. It cannot pass on the path of `OUT_DIR` |
| `cargo::rustc-cfg=NAME` or `NAME="VALUE"` | sets the condition, in `.rs` files alone |
| `cargo::rustc-link-lib=KIND=NAME` | links the library: `static`, `dylib` or, on a Mac, `framework`. Without a kind, the linker chooses |
| `cargo::rustc-link-search=PATH` | looks for libraries in the folder |
| `cargo::rustc-link-arg=TEXT`, `cargo::rustc-link-arg-bins=TEXT` or `cargo::rustc-link-arg-bin=NAME=TEXT` | gives the linker the option, for the crate's own program and its tests. A build by Bazel alone gives the tests none |
| `cargo::rustc-flags=-L PATH -l KIND=NAME` | the same as `rustc-link-search` and `rustc-link-lib` |
| `cargo::rustc-link-arg-cdylib=TEXT` | nothing, with a warning: rack makes no shared library |
| `cargo::rustc-link-arg-tests=TEXT` | nothing, with a warning: the tests take what the program takes |
| `cargo::warning=TEXT` | shows the text, each time that the crate is built, where the crate is the project's own or a member of its workspace. A can's warnings are not shown to whoever uses it, as with Cargo |
| `cargo::error=TEXT` | shows the text, and the build fails |
| `cargo::metadata=KEY=VALUE`, or `cargo:KEY=VALUE` with a key that is none of these | tells [the scripts of the crates that use this one](#one-crate-for-each-c-library). Without `links` in `rack.toml` it tells nobody, and for the first form a warning says so |

A line that starts with `cargo::` and that rack does not know is an error. When a script fails, the build stops, and rack shows what it printed.

**What it leaves.** Its files are in `OUT_DIR`, a folder in [rack's cache](#files). A link there may not lead out of the folder, and a name there may have
no colon, backslash or control character. The next run finds the files again, unless they were changed meanwhile.

**Of a can.** A can that you use may have a build script too. It runs on your computer as a project's own does, and before those above it: its author's code then has
your rights as you build, and not only as you run the program. `rack verify` names it. It runs in a copy of the can, unpacked anew for each run, and its warnings are
not shown. What it wrote is proved here where it differs from what it wrote at the registry; where it is the same, the published [proof results](../explanation/trust-and-proofs.md#whose-checks-you-take)
serve as for any can.

**Libraries.** A static library that the script made lies in `OUT_DIR`. One that it found elsewhere on the computer is copied in, since the build does not see
your files. C++'s library is linked only if a line asks for it: `cargo::rustc-link-lib=stdc++`. A script that links something needs [an `extern "C"` block](#foreign-code)
in its crate.

#### Downloads of a confined script

The can `fetch` finds a file that was downloaded before in the folder that `FETCH_DIR` names. `rack can prepare --downloads DIR` gives a script the files of DIR, each as
`DIR/SHA256/NAME`, with the last part of its address for NAME: the layout in which `fetch` keeps them where `FETCH_DIR` is set for a build, as in `FETCH_DIR=~/downloads rack build`. `FETCH_OFFLINE` is `1`, so `fetch` names the address of a file that
is not there.

#### One crate for each C library

A program can have a C library once. If two crates each brought their own copy, the linker would take the first and say nothing. So a crate that brings one says so in
`rack.toml`, as in Cargo, and every other crate that needs the library uses that crate:

```toml
name = "zlib_sys"
links = "z"

[dependencies]
```

- **Two crates with the same `links`** are refused by `rack lock`, which names both and who uses each. Capital letters make no difference, nor does `-` in the place of `_`.
  All members of a workspace count, and all cans of the lock, those of build scripts and tests too.
- **What its script says** by `cargo::metadata=include=/path` is in the variable `DEP_Z_INCLUDE` for the scripts of the crates that name this one in their `[dependencies]`, and for
  no others. Library and key are in capitals, with `_` for `-`. Those scripts run after it, and again when it left something else.
- **`links` needs a `build.rt`**, and `rack lock` refuses it without one.

Whether crates say so or not, rack compares the static libraries that the scripts had linked into one program. Two of one name from two crates are an error of the build, which names both
crates, unless they are the same file.

### Rattle's libraries

Every crate has `std`, and `core`. The toolchain has more: `alloc`, `access`, `arena`, `bump`, `global`, `heap`, `os` and `process`. Write `use alloc::vec::Vec;` and run
`rack lock`: it asks the compiler which of them the crate needs, and gives it those. `rack.toml` needs no line.

- **What only the tests name is given to them alone.** So a program above the crate has none of it.
- **What the [build script](#build-scripts) names is given to that.** It always has `process`. A script may also write a part of the crate's source: the next build then asks again, uses the answer, and says
  that `rack lock` writes it down.
- **What a proof imports,** as in `from Rattle.arena.specs use block`, is given too where `std` does not bring it: `arena`, `bump` and `process`.

`BUILD.bazel` has the answer, so commit it. A build takes it from there and asks nothing. `rack lock` asks again only when your source, `rack.toml`, a can, the toolchain or what a build script left has changed since, or when the crate did not compile. When your source comes to need another library, the build says so, and `rack lock` puts it right.
A crate that does not compile yet can be locked: it keeps what it had, and rack says to run `rack lock` again.

In a `.rs` file, `alloc` and `core` are other names of `std` if the crate's root is a `.rs` file too. Elsewhere `alloc` is Rattle's own, which has no `String`, for one: that is `std::string::String`.

A toolchain from before 0.33 cannot be asked. Each crate then keeps what its `BUILD.bazel` gives it.

### Foreign code

A crate may declare functions of C in an `unsafe extern "C"` block, and call them. rack sees that in `src/`, and `rack lock` writes a `BUILD.bazel` that has the program
linked by the C compiler; `rack.toml` needs no line for it. Functions of the C library need no more. Others come from [a build script](#build-scripts). It needs
a rack that knows build scripts, and a toolchain that can run one. `extern "Rust"` is refused, since only rustc links that.

The foreign code of a can counts as the program's own. `BUILD.bazel` names each crate that has any, and rack holds that against the cans' sources each time that it builds:
`rack lock` puts right what is no longer so.

| The program | What is proved |
|---|---|
| calls C | the program as a whole, with the contract of each foreign function taken on trust. `rack verify` lists them |
| has an `extern "C" fn`, which C can call | each of its crates by itself, and not that they fit together. rack says so each time |
| is built on a Mac, with any foreign code | the same as the row above. One that C can call does not build there |

**Starting programs.** The toolchain's crate `process` has `Command`, as Rust's `std::process` does. Any crate can use it: write `use process::Command;`, and `rack lock`
[gives it to the crate](#rattles-libraries). It starts programs by the C library, so every program above the crate calls C, and `rack verify`
lists what the proof assumes of that. If only the crate's tests start programs, the programs above it call none. `std::process` is another module, with `exit` and `ExitCode`, and is no foreign
code. An older toolchain has no `process`, and `rack lock` says so.

On a Mac the foreign code is in a library beside the program, `libNAME_image.dylib`. `rack run` and `rack install` keep the two together. Do so too if you copy
the program.

### Cans for the tests alone

```toml
[test-dependencies]
snakebyte = "1.0.0"
```

The crate's tests, those in `#[test]` functions and `#[cfg(test)]` modules, can use such a can as they use any other. The crate itself cannot: naming the
can outside the tests is an error of the build.

They are resolved, locked and fetched together with the other dependencies, in the project itself and in its
[workspace](#workspaces): a member's tests may use another member, and a cycle through them is refused as any other is. Whoever uses the
published crate gets it without its tests, and neither locks, fetches nor proves the cans that only they need. So it is with a program that `rack install` takes
from the registry.

A library needs a toolchain that can leave its tests out. Rattle toolchain 0.3.58 cannot, and `rack lock` refuses the table with it, naming the
toolchain. A program can be built and tested with any toolchain, but [published](registry.md) only with one that can.

A can of the tests [without published proofs](../explanation/trust-and-proofs.md#a-can-without-published-proofs) costs a program nothing: `rack build` proves the program as a
whole all the same, and the warning says that only your tests use the can.

### Names already taken

A project and a can have one rule for names, so that a crate can be published as a can under the name it has.
`rack init` refuses these, for a program too, and says whose the name is; so do `rack can prepare` and the
registry:

| Names | Why |
|---|---|
| Rattle's keywords, such as `match`, `type` and `ghost` | the name is a crate's in Rattle code |
| `rattle`, and the crates of Rattle's library: `std`, `core`, `alloc`, `access`, `arena`, `bump`, `global`, `heap`, `os`, `process`, `third_party`, and any other the toolchain has | Rattle builds no crate on another of the same name |
| the Bazel modules the toolchain bundles, such as `zlib` and `protobuf`, and `bazel_tools` | nobody should have to ask which is meant |
| `rack`, `catalog`, `can`, `cans`, `antt` | rack's own, or an address of its registries |
| a name that ends in `_test` | `NAME_test` is a project's tests |

`rack lock` refuses a name edited into `rack.toml` when it is one of the toolchain's crates.

State folders are private to the user (mode 0700). rack reads only `HOME`, `PATH`, the `XDG_RUNTIME_DIR`,
`XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_CONFIG_HOME` variables, those of [the daily check](#the-daily-check), and, for
how it speaks, `TERM`, `NO_COLOR` and the locale's `LC_ALL`, `LC_CTYPE` and `LANG`.
