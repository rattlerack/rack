---
title: Work on several Rattle projects in one repository
description: Make a workspace of Rattle projects that use each other from source, and move a Bazel repository into one.
order: 11
---

This guide is for a repository that holds several Rattle projects that use each other: how to make it a workspace, work
on its members and publish them. It assumes [rack and its toolchain](install-rack.md). The [reference](../reference/cli.md#workspaces) has each command's rules.

## Make the workspace

In the repository's top folder, write `rack-workspace.toml`:

```toml
schema = 1
members = []
```

Then make each project where you want it. `rack init` adds it to the list:

```sh
mkdir -p crates && cd crates
rack init frames --kind lib
rack init sender --kind bin
```

A project that is already there needs only a line in the list, such as `"crates/frames"`. Remove its `rack.lock`:
the workspace has its own, at the top.

## Let one member use another

In the member's folder, add the other by its name and version, as you would a can:

```sh
cd sender
rack add frames@0.1.0
rack lock
```

`sender` is now built with `frames` as it is in its folder. The one `rack.lock` at the top holds the cans that all the
members take from the registry, each in one version. Commit it.

Run `rack lock` again when a member's `rack.toml` or the list changes. An edit of the code needs no new lock.

When a member needs something new of another, raise that one's version, and the minimum that the member asks for. Members
that ask for an earlier version of the same major go on as they are.

## Work on one member, or on all

| To | Run |
|---|---|
| check an edit | `rack check` in the member's folder |
| test the member | `rack test` there |
| see what an edit broke in the others | `rack check --all`, then `rack test --all` |
| build everything | `rack build` at the top, or `rack build --all` anywhere in it |
| build one member from elsewhere | `rack build --member frames` |
| run a program | `rack run` in its folder, or `rack run --member sender` |

`rack check` takes the contracts of the members below as they are. After an edit of a contract, check the members that
use it too: `rack check --all`.

`rack build` prints where each program and compiled library is, and `rack path --member sender` prints one of them again.

A build proves only what changed. It takes the [kept result](../explanation/trust-and-proofs.md#whose-checks-you-take) of every other
proof step, whether an earlier build was of one member or of all. After an edit to a member's body, only that member is
proved again; after an edit to its contracts, those that use it are too. `rack verify` proves every member it is asked for, and all
below them, from scratch.

A command for one member leaves out [the tests of the members below it](../reference/cli.md#whose-tests-are-proved): they are neither proved nor
run. rack says so at the end. Before you rely on the whole workspace, run `rack test --all`.

## When the workspace is too large for one build

One build has [16 GiB of scratch space](troubleshoot.md#a-build-that-fills-its-scratch-space) for all that it proves. When a build fills it, rack says what takes most of it. Where that is a member, put this in
its `rack.toml`, above `[dependencies]`, and run `rack lock`:

```toml
large = true
```

rack then proves [that member in a build of its own](../reference/cli.md#large-members), after those it uses, and `rack build --all`,
`rack test --all` and `rack verify --all` go through the workspace one build after another. You run the same commands as before.

## Publish a member

A member that you do not publish needs nothing: it builds, tests and verifies as the others do.

To publish several members at once, prepare them [with one command](publish-a-can.md#several-crates-that-use-each-other), `rack can prepare --all`.

To publish one alone, publish the members that it uses first. In the member's folder, once it is [ready to
publish](publish-a-can.md) and committed:

```sh
rack can prepare --out ~/prepared/frames
```

rack refuses a member that depends on one that is not published. A library `parser` that uses `frames` would get:

```text
parser depends on frames 0.1.0, a member of this workspace that is not published: publish it first
```

It builds the member with the published version of what it uses, not with the folders. If that fails where
`rack build` passes, the member needs something of another that is not published yet: publish that one in a new version, and
raise the minimum.

## Move an existing Bazel repository, one crate at a time

A repository with a `MODULE.bazel` of its own can keep it while its crates become members, those that use no other crate
first. rack writes nothing at the repository's top but `rack.lock`. For a crate that has not moved and uses a
member, name the member's folder in the repository's `MODULE.bazel`:

```python
bazel_dep(name = "can.frames", repo_name = "frames")
local_path_override(module_name = "can.frames", path = "crates/frames")
```

The crate then depends on `@frames//:frames`. Do so for each member that the member uses, too. In the repository's
`REPO.bazel`, ignore the member's folder, or `//...` builds it a second time as a package of the repository's own:

```python
ignore_directories(["crates/frames"])
```
