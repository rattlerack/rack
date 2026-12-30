---
title: Rattle package manager and crate registry
description: Add a crate to a Rattle project, lock its version, build offline and publish your own. rack's commands beside Cargo's.
order: 3
---

A Rattle project names the crates it uses in `rack.toml`, and `rack.lock` fixes the version of each. `rack add` adds one from
[the registry](https://rattlerack.com/cans), which has checked its proofs before publishing it.

Rattle's own release has no package manager; rack is made by RattleRack, independently of Anthropic.
[Rattle's README](https://github.com/anthropics/rattle#open-questions) says: "Rattle currently assumes a monorepo-like setup
driven by Bazel and doesn't provide any package registry."

## Add a crate to a project

```sh
rack search base64
rack add basilisk@0.8.150
rack lock
rack build
```

`rack search` looks through the names and descriptions in the registry. `rack add` writes the crate and the lowest version
you accept into `rack.toml`. `rack lock` settles on a version of each crate and writes `rack.lock`, which you commit. The same lock
gives the same build on another computer, and [offline](../how-to/build-offline.md).

[On a Mac](../reference/release.md#macos), rack builds with a crate whose proofs are not published for a Mac, proves your own code against what it promises, and
[warns you of it by name](trust-and-proofs.md#a-can-without-published-proofs). A crate whose author names Linux alone does not build on a Mac, and rack says so before
it builds.

A crate in the registry is called a **can**. It holds source, specifications and proofs, and never changes. The registry checks every
proof before it publishes one, and `rack verify` checks them all again on your machine. A can may bring [a build script](../reference/cli.md#build-scripts), which runs on your machine with your
rights as one of a Cargo crate does, and no proof covers what it does.

## Cargo and rack

| To | With Cargo | With rack |
|---|---|---|
| Install the compiler | `rustup toolchain install` | `rack setup` |
| Start a project | `cargo new demo` | `rack init demo --kind bin` |
| Add a dependency | `cargo add NAME` | `rack add NAME@MINIMUM`, then `rack lock` |
| Check quickly | `cargo check` | `rack check` |
| Build, test, run | `cargo build`, `cargo test`, `cargo run` | `rack build`, `rack test`, `rack run` |
| Check every proof afresh | | `rack verify` |
| Read the documentation | `cargo doc --open` | `rack doc --open` |
| Install a program | `cargo install NAME` | [`rack install NAME`](../how-to/install-a-program.md) |
| Publish | `cargo publish` | [A form or a pull request](../how-to/publish-a-can.md) |
| Manifest and lock | `Cargo.toml`, `Cargo.lock` | `rack.toml`, `rack.lock` |
| Run a program before the crate is built | `build.rs` | [`build.rt`](../how-to/write-a-build-script.md) |

Three things work otherwise:

- **Versions.** Cargo takes the newest version that fits. rack takes the lowest that satisfies every crate in the project, so a new
  release changes nothing until you ask for it. Both take a [pre-release](../reference/cli.md#versions) only where a crate names one.
- **One version of each crate.** Where two crates need different major versions of a third, rack says so and stops.
- **The sandbox.** Every build, test and run is [confined](trust-and-proofs.md#why-builds-are-confined): no network, and none of your files. Only a [build script](../how-to/write-a-build-script.md), a project's own or a can's, is not.

Underneath, rack writes the Bazel files and runs Bazel, so there is none for you to write.
[The command reference](../reference/cli.md) has every command.

## Other package managers

The community has made several, each with its own packages and format:

- [maraca](https://github.com/apenugon/maraca)
- [rattle-pm](https://github.com/Zdgsd/rattle-pm)
- [rattle-scales](https://github.com/adamm285-dev/rattle-scales)
- [rattlebell](https://github.com/rattlebell/rattlebell)
- [Rattlery](https://github.com/rattlery/rtly), whose command is `rtly`
- [snekpm](https://github.com/snekpm/snekpm)

## Next

- [Install Rattle and rack](../how-to/install-rack.md)
- [Publish a Rattle crate](../how-to/publish-a-can.md)
- [What is Rattle?](what-is-rattle.md)
