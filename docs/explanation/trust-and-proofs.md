---
title: What a Rattle proof means, and what you trust
description: What a checked Rattle proof means, what it does not mean, and what you trust when you use rack.
order: 5
---

What you trust when you use rack, what a proof it reports means, and what it does not mean.

## What you trust

Using rack, you trust your own project, your computer and its operating system, the toolchain you installed, and the
cans you add. A can is in the registry because the community merged
[its pull request](../how-to/publish-a-can.md#submit-it). `rack info NAME` says who owns a
can and where its source is.

rack checks what it downloads, and refuses anything that was changed on the way or that the registry has withdrawn.
That says where a file came from. It does not say that the code in it is safe.

## An old catalog

The catalog is the registry's list of toolchains and cans. It does not expire: a new one is issued when something changes, so
an old one may well be the newest there is, and what it lists stays usable, online and offline. When the catalog rack uses
was issued more than 90 days ago, rack says so in one line and goes on, and `rack doctor` shows a warning.

The line is there because rack cannot tell the two reasons for an old catalog apart. Either nothing has changed, or newer
catalogs do not reach you: your machine has long been offline, or something on the network holds them back. In that case
a release revoked since is still allowed. If you did not expect an old catalog, compare its number with the one that rack
gets on another network before you rely on it. rack still refuses everything that a catalog it has seen revokes, whatever its age.

Offline, rack uses the catalog it has, and cannot know of a revocation issued since; it says so.

## What a proof means

When rack says a build passed with every proof checked, it means that the pinned Rattle compiler and
AnTT, the proof checker the toolchain carries, checked each contract and proof of your project and of
every can it locks, under the trust assumptions the toolchain's `PROOF-REPORT.md` states, and that the
tests passed. Some of those checks may have been made earlier, or by someone else: the next section says whose. When a build [leaves out the proofs of a can](#a-can-without-published-proofs), it says so instead. `rack verify` checks them all again from scratch and writes a trust report naming the
toolchain and the lock it checked.

It does not mean:

- that the compiler, AnTT or Rattle's logic are correct: Rattle is a research preview that has not
  been externally audited, and a defect in the toolchain can let a false proof pass;
- that a contract says everything you would want: a proof shows the code meets its contract, not
  that the contract is complete;
- that a can is free of malicious behaviour: proof checking a malicious can is not a security
  review. The registry builds each can itself before it publishes it, and never accepts a proof result from an author;
- that a program can do no harm when it runs. `rack run` starts it as you would start any other program: with the code of every can in it, it can do
  whatever you can. Only what rack builds and tests is confined.

## Whose checks you take

Checking a proof can take minutes, and its answer does not change while the compiler, the step's arguments and
everything it reads stay the same. So a build takes a result that was made before, under a key that is the digest of
all of those. The key makes a stale result impossible to find. It does not make a result true: **whoever made it is
trusted to have checked the proof.** Who that is depends on where the result came from.

| Results | Made by | Taken by | What you trust |
|---|---|---|---|
| The standard library's and logic's | the toolchain's builder | every command, `rack verify` too, but not with `--proof-files` | that the toolchain was built as its proof report says |
| Your own, from earlier builds and `rack verify` | rack on this machine | `rack build`, `test`, `run`, and what `check` prepares | your account and the disk that keeps them; the toolchain's compiler and rules, as in any build |
| Published with a can | the registry, when it checked the can on that platform | the same commands, by default; those for a Mac [follow](#on-a-mac) | that the registry really checked the can |
| Imported | whoever wrote the file | the same commands, once you run `rack proofs import` | the maker of the file, and how it reached you |

The toolchain also brings the standard library's compiled interfaces: the signatures and types that your code is checked against. A build takes those
too, and trusts the toolchain's builder that they were compiled from the source beside them. rack checks every file of the toolchain before a build, and refuses one
that was changed, by its name.

**`rack verify` takes none but the toolchain's.** It proves the project and all its cans itself, and compiles the standard library itself too. Run it before you rely on a
build whose results came from elsewhere. With [`--proof-files`](../reference/cli.md#proof-files) it takes not even those, and keeps
what AnTT checked, so that a program that does not trust the compiler can check it again.

**Your own results** are for your account alone, and nothing that runs in the sandbox can make a false one. A
result is added only by a run in which the sandbox runs no code of a project, such as `rack build` and `rack verify`. `rack test` runs such code there, so it may take results and
adds none. A [build script](#why-builds-are-confined) runs outside the sandbox, with your rights: one that means harm can write a false result, for your other projects too. A defect in the compiler that let a source run code would break this, as it would break the build itself; the difference
is that the false result could then reach your other projects. `rack verify` would still find it.

**Published results** mean that your first build of a can does not prove it: you take the registry's word that it did.
Without these results your own machine would catch a can whose proofs do not hold; with them, `rack build` does not, and
`rack verify` still does. `rack build` says how many results it took from the registry, and
`proof-results.json`, beside [the logs](../reference/cli.md#where-the-reports-are), names each. The catalog names the can's proof report by its digest, and the report names the
results by theirs, so nobody between the registry and you can change them, and rack refuses, by the can's name, any that do not match.

**Imported results** are checked for damage, not for truth. rack refuses a file or a record whose digest or key does not match,
and names it. `--sha256` ties the file to the digest that the export printed, so that it is the file you were promised. None of
that helps if its maker lied. Import from your own machines, or from someone you would let build for you;
`rack proofs remove --imported` takes them all back, and `rack build` and `rack run` then build again what took one.

With a toolchain whose rules cannot take results, every build proves everything but the standard library.

## A can without published proofs

The registry publishes the proof results of a can for each platform by itself, so a can may have none for yours yet. Then rack does not prove
the can on your computer, which could take hours. It builds it, proves your own code against what the can's contracts promise, and warns of each
such can by name, in every build and test. The warning names the platforms that the can is proved on, if there are
any. A can whose results are published for your platform gives no warning.

A can may say in its source [which platforms it supports](../how-to/limit-a-crate-to-a-system.md), in `#![targets(…)]`: `x86_64-linux` is Linux, and `aarch64-macos` a Mac. One that leaves yours out cannot be built without its proofs. A
build that needs that stops before it starts, and names each such can: its author has to add your platform, in a new version.

What you trust is then more: **nobody has checked on your platform that such a can keeps its promises**, and the proofs of your own code hold
only if it does. A program that uses one, itself or through another can, is not proved as a whole. Rattle gives its verdict, which reaches the
machine code, only to a program whose libraries are all proved. Of a build without it, Rattle's own documentation says that it "guarantees
nothing, and safe code in it can corrupt memory". rack says so at the end of the build, and `--json` has `"proofsChecked":false`, with the cans in `notProved`.

A can that [only your tests use](../reference/cli.md#cans-for-the-tests-alone) is no part of the program, which is proved as a whole without that can's proofs. What the tests show then rests on a can
that nobody has checked on your platform. The warning says that only your tests use it, and `notProved` names it too.

`rack verify` proves everything, those cans too, and keeps the results for your account; `rack install --verify` does the same for a program that you install. From then on your builds take them, without a warning,
and the program is proved as a whole again, until you use another version of the can or of one below it, or another toolchain. Imported results
save `rack build` work, but do not end the warning: rack cannot tell from them that a can was proved whole.

With a toolchain whose rules cannot take results, nothing is left out: every build proves the cans too.

## A can that was checked with another toolchain

The registry checks each can with one toolchain or several. Your project may use a can that was checked with others than its own, older or newer. rack says it
when you add the can, in `rack lock`, and where a build or a test leaves its proofs out:

```text
almanac 0.5.92 was checked with toolchain 0.33.440, and you're running 0.40.2
```

It is information, and the command goes on as always. The can's proofs hold as they were checked, with the toolchain that the line names. Your toolchain compiles the can, and proves your own code
against what its contracts promise, but has not proved the can itself. So a program that uses it is not proved as a whole with your toolchain yet, and
the end of the build says which proofs were no part of it. `rack verify` proves them here with your toolchain, as for [a can without published
proofs](#a-can-without-published-proofs). The line also goes, with no new lock, once the registry has checked the can with your toolchain.

With `--json` these cans are in `checkedWith`, each with the nearest toolchain that it was checked with. A can that was checked only with a toolchain that
was revoked since is refused: no check of it counts.

## Programs that call C

A program may call [functions of C](../reference/cli.md#foreign-code). No proof looks at that code. Rattle proves the program as if each function kept the contract that its `extern`
block declares, and **one false contract voids the whole proof**. `rack verify` names each of them, and its trust report has them in full, as the compiler read them.
Trusted too are the C library, the C compiler and linker, and whatever else the libraries do: C code can write anywhere in the program's memory.

Where C can call the program, and on a Mac with any foreign code, Rattle proves each crate by itself and nothing of the whole. rack builds such a program, and says each time that nobody has
checked that its crates fit together.

## Why builds are confined

Building a project runs code: Bazel rules, the compiler, and in tests and `rack trace` the program's own.
rack runs these in a sandbox: fresh user, mount, PID, IPC, UTS, network and cgroup
namespaces, a read-only view of the toolchain, the project's inputs and the downloaded archives, one
folder to write in, which goes with it, one file for the trace of `rack trace`, no network, no home folder, no credentials and no host sockets, inside a cgroup of its
own with [no more memory than the computer has](../reference/cli.md#confinement). A host where rack cannot set that up is
refused rather than used unconfined.

**`rack run` confines the build, and not the program.** The program has your files, your network and your terminal, as under `cargo run`, and can do
whatever you can, and so can the code of every can in it.

**A build script is the other exception.** A project's [`build.rt`](../how-to/write-a-build-script.md) is compiled in the sandbox and runs outside it, with
your rights and the network, as `build.rs` does under Cargo: what it is for, such as calling the computer's own tools, the sandbox forbids. So building a
project that has one trusts its author as running their program does, and so does building one that uses a can with one: `rack verify` names each that ran. The proofs trust it too, for it could change the toolchain or the kept results that a
verdict rests on. What it writes for the crate is compiled and proved in the sandbox as the crate's own source is.

At the registry, and in `rack can prepare`, build scripts run in the sandbox too, [with no network and none of your files](../reference/cli.md#build-scripts). So no
author's script can change what the registry says of another's can, or of its own. That says nothing of what the script does on your computer.

On a Mac the system's own sandbox does this. A build reads the system's programs and libraries, Apple's Command Line Tools and what it is
given; it writes a disk image that is gone when it ends; and it reaches none of your files, no network, no keychain, clipboard or
settings, and no program or process of yours. Three things are weaker than on Linux:

- **Memory and processes.** macOS does not limit them for a group of processes, so rack measures ten times a second and ends a build that is
  over. Processors are not limited.
- **What a build can see.** The names of the programs you run, your user name, whether a file of a given path exists, and where disk
  images are attached. It can read none of them.
- **Paths.** They differ between two users, so two Macs may give different bytes for one project.

## On a Mac

A verdict covers less than on Linux. It proves that the program's code, before it is translated, meets its contracts on a model of macOS, and
that the translation of each function to machine code is right on a model of Apple's processors. It does not cover the executable as a
whole: how the program starts, its memory and threads, how it is linked, and macOS's own library are trusted, not proved. A program that
calls foreign code, or has an `asm fn`, gets no verdict on macOS.

Three things follow from that, or come with it:

- **The order in which threads see each other's memory is not proved.** On Linux it is, on a model of x86. On a Mac it rests on the instructions that Arm has for this
  order, and is tested.
- **A check trusts the model of Apple's processors** that comes with the toolchain, as it trusts that of x86 on Linux. Where the model is wrong, so may be a verdict.
- **Whether macOS's `poll` always returns is not known.** That a total program ends is proved on the assumption that such a call returns. On a Mac no total program makes
  it: the library's functions that call `poll` are partial there.

The registry checks the proofs of a can on Linux first, and publishes those for a Mac later. rack builds with a can whose proofs are not published for a Mac,
proves your own code, and [warns you of the can by name](#a-can-without-published-proofs). A can whose author names Linux alone does not build on a Mac, and
rack says so before it builds. To have a program proved as a whole, as far as a verdict reaches on a Mac, run `rack verify` once, then `rack build`.

## The research status

RattleRack is independent and community-operated, not affiliated with or endorsed by Rattle's authors. It maintains a fork of Rattle, so that it serves more platforms than upstream's: its compiler, logic and standard library differ from
upstream's in places, and upstream has neither checked nor endorsed them. Rattle's maintainers caution against production use and against
running untrusted code. RattleRack inherits that caution and adds no guarantee to it: use it for
research and controlled development.
