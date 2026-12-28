---
title: A Rattle tutorial for your first program
description: A Rattle tutorial for beginners. Make a small program with a contract, have its proofs checked, test it, run it, and build it again offline.
order: 1
---

In this Rattle tutorial you make a small program with a contract, have its proofs checked, test it and run it.
The contract is its claim: that it exits with status 0. Then you take its executable out, and build it
again from a copy of the project, with no network at all. You do not write Rattle
code: `rack init` writes the program.

It takes about ten minutes on a computer with four cores. Much of it is the checked builds: the first `rack test` and the first
`rack build` each take from half a minute to a minute or so, by how fast the computer is. When nothing has changed since, rack uses what it
has, and answers in seconds. `rack verify` checks every proof from scratch. On a Mac the first test and the first build take about five
minutes each and `rack verify` about eight, so allow an hour there.

## Before you start

You need rack and the toolchain: see [Install Rattle on Linux and macOS](../how-to/install-rack.md). Check that all is ready:

```sh
rack doctor
```

Every check passes, and the last lines remind you that Rattle is experimental research software.

## Make the program

Make a new program project called `demo` in your home folder:

```sh
cd ~
rack init demo --kind bin
cd ~/demo
ls
```

rack made `rack.toml`, the manifest, which names the program, its kind, its version and the toolchain it
uses; `src/main.rt`, the program, with its model in `specs/` and its proofs in `proofs/`;
`MODULE.bazel` and `BUILD.bazel`, which rack generates and you never edit; and a `README.md` and a
`.gitignore`. All of these are yours to commit: what rack builds goes to a cache of its own, not here.

Read the program:

```sh
cat src/main.rt
```

`clamp` raises a number to a lower bound or lowers it to an upper one, and its `ensures` line says so,
in the words of the model in `specs/Lib.antt`. `main` calls it and returns 0 if the answer is right,
and its own `ensures` line says that it always returns 0. The build proves both before there is an
executable.

## Lock it

```sh
rack lock
```

`rack lock` fetched the registry's catalog and wrote `rack.lock`, which names the toolchain by its archive's
SHA-256 and the catalog it was resolved from. The program uses no crate from the registry, so
the lock names none.

## Test, build and run it

```sh
rack test
```

rack checked every proof of the program, then ran the tests: it prints
`demo: 1 test passed, every proof checked`. Build the program:

```sh
rack build
```

It prints where the executable is, a path in rack's cache. `rack path` prints it again whenever you need it. Run the
program in rack's sandbox. Nothing has changed since
the build, so `run` starts the program that is there and says when it was built. After a change it builds and checks
the program again first:

```sh
rack run
```

The program prints nothing: it exits with status 0, as its contract says. Check every proof once more
from scratch, and read the report of what was checked and what that trusts. On a Mac a proof
[covers less](../explanation/trust-and-proofs.md#on-a-mac) than on Linux:

```sh
rack verify
less "$(rack path report)"
```

Press `q` to leave `less`.

## Take the executable out

The executable is a native program, yours to run where you like. Copy it out of rack's cache, to a
folder of programs of your own:

```sh
mkdir -p ~/programs
cp "$(rack path)" ~/programs/demo
~/programs/demo; echo $?
```

It prints `0`, the program's exit status. Outside rack's sandbox it runs like any other program you
start.

## Build it again from a copy

What a build reads of a project is its manifest, its lock, its generated Bazel files and its sources.
Copy only those to a new folder; `README.md` and `.gitignore` stay behind, since no build needs them:

```sh
mkdir ~/demo-copy
cp -r rack.toml rack.lock MODULE.bazel BUILD.bazel src specs proofs ~/demo-copy/
cd ~/demo-copy
```

Fetch every locked input:

```sh
rack fetch
```

Now take the network away: unplug the network cable and turn Wi-Fi off. If you reach the computer over
SSH, leave it connected, or you lose your session: `--offline` alone keeps rack off the network. Build
and test exactly the locked graph:

```sh
rack --offline build
rack --offline test
"$(rack path)"; echo $?
cmp rack.lock ~/demo/rack.lock && echo "the same lock"
```

Both pass, and the last two lines are `0` and `the same lock`. Nothing was resolved again: rack built from the lock and refused
anything that did not match it. It used only what `rack fetch` had cached and the proofs that this computer had checked before, and said
that, offline, it cannot learn of revocations issued since it last fetched the catalog. Connect the computer to the network again.

## What you did

You installed a checked toolchain without building a compiler, built and tested a program with every
proof checked, ran it confined and unconfined, and reproduced the build from the project's files
alone, offline. Next:

- [Rattle examples](examples.md): a loop with an invariant, and a proof by hand
- [Check, test and release Rattle code](../how-to/everyday-work.md): the quick check, and reading what failed
- [Build offline and on another host](../how-to/build-offline.md)
- [Publish a Rattle crate](../how-to/publish-a-can.md)
- [What a Rattle proof means](../explanation/trust-and-proofs.md): what those proofs mean, and what
  they do not
