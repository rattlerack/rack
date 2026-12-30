---
title: Build a Rattle project offline and on another host
description: Build a Rattle project from its lock with no network, and get the same build on another computer.
order: 12
---

This guide is for building a project from its lock with no network, and for reproducing a build on
another machine or in another folder. It assumes [rack and its toolchain](install-rack.md).

## Keep what a build needs under version control

Commit `rack.toml`, `rack.lock`, `MODULE.bazel`, `BUILD.bazel` and the project's `src/`, `specs/`,
`proofs/` and `lemmas/`, and a [`build.rt`](write-a-build-script.md) with all that it reads. rack puts nothing else into the project. The lock pins the
catalog, the toolchain and every can of the graph by SHA-256, so the same files build the same
graph anywhere.

Change the graph only on purpose: `rack add`, `rack remove` and `rack update` change the manifest, and
`rack lock` resolves again. A build never re-locks: a manifest that no longer matches its lock fails
with `STALE_LOCK`.

## Prepare for offline work

While online, in the project:

```sh
rack fetch
```

rack refreshes the catalog, installs the locked toolchain if you lack it, checks the lock against both, and caches every locked
archive, checked. Nothing else is needed to build offline later, for as long as you like, unless
`rack cache prune` removes the archives: run `rack fetch` again if it has.

## Build offline

```sh
rack --offline build
rack --offline test
rack --offline verify
rack --offline run
```

Each refuses to use the network and fails with `CACHE_MISS` (exit 3) if an input is missing. Offline, rack
cannot learn of a yank or a revocation issued since the catalog it has, and says so; it still
refuses anything that catalog revokes. Once the catalog was issued more than 90 days ago, rack also says
[how old it is](../explanation/trust-and-proofs.md#an-old-catalog); go online now and then to refresh it. `rack lock`, `rack fetch` and `rack toolchain install` refuse `--offline`.

## Reproduce a build on another host

On the other host, install rack, then from a clone of the project:

```sh
rack fetch
rack build
cmp rack.lock ORIGINAL/rack.lock
```

`rack fetch` also installs the toolchain that the lock names, if the host lacks it. `rack build` builds exactly the locked graph, and `cmp` shows the lock is the same bytes. Every build
runs in the sandbox at the same internal paths, whatever folder the project is in (on a Mac they are the same for one user); to compare the
results, compare the executables' SHA-256 (`sha256sum "$(rack path)"` on each host).
Only hosts of one platform can give the same executable: a Mac's is another program than Linux's, from the same lock.

On Linux the two are the same bytes though the hosts have different distributions, versions of GCC and C libraries:
Rattle's own compiler links a program that has no foreign code. One that [calls C](../reference/cli.md#foreign-code) is linked by the host's GCC, with the host's C library, so two
hosts give it the same bytes only if they have the same of both.

## Check that nothing reached the network

`--offline` already forbids downloads. To see it for yourself, unplug the host's network cable and turn
its Wi-Fi off, at the host and not over SSH, and run the offline build again: it passes the same way.
The sandbox never has a network of its own: builds and tests always run without one. A [build script](write-a-build-script.md) runs outside it, so whether a
project with one builds offline, and gives the same bytes elsewhere, is for the script to see to.
