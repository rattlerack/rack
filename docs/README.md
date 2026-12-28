---
title: RattleRack documentation
description: How to install Rattle with rack, write and prove a program, use verified Rattle crates and share your own.
order: 0
---

> **Not affiliated.** RattleRack is independent, community-operated tooling. It is not affiliated with
> or endorsed by Rattle's authors, it is not an Anthropic product, and its registry is not an official
> Rattle registry.

> **Warning: experimental research software.** Rattle is an experimental research language and
> toolchain. Its upstream is a research preview that is not maintained and does not accept
> contributions, and its maintainers caution against production use and against running untrusted
> code. RattleRack distributes that research toolchain as it is: it repairs no upstream proof holes and gives
> no production guarantee. Rattle has not been externally audited. A proof rack reports was checked
> by that research toolchain, under the trust assumptions its proof report states, and means nothing
> more; [What a Rattle proof means](explanation/trust-and-proofs.md) says more.

RattleRack is a community-operated set of tools for Rattle, Anthropic's research language for programs with checked proofs: `rack`, a
package manager and build tool; a prebuilt, pinned Rattle toolchain; a package registry of verified Rattle crates; and reproducible
Bazel builds that check your proofs. It runs on Linux x86-64 with AVX2, tested on Ubuntu 24.04, Debian 12 and Debian 13, and on Macs with
Apple silicon and macOS 27 or later ([supported platforms](reference/release.md#supported-platform)).

A crate in the registry is a **can**, short for rattle can: its source, specifications and proofs, in one archive that never
changes. The registry checks every proof before it publishes one, and `rack verify` checks them all again on your machine.

On a Mac, rack builds with a can whose proofs are not published for a Mac, and warns you of it by name. A can whose author names Linux alone
does not build on a Mac, and rack says so before it builds.

## Start here

- [What is Rattle?](explanation/what-is-rattle.md): the language, with a program to try
- [Install Rattle on Linux and macOS](how-to/install-rack.md)
- [Install a program written in Rattle](how-to/install-a-program.md)
- [A Rattle tutorial for your first program](tutorials/first-program.md): make a program, build, test, prove and run it, and
  build it again offline
- [Rattle examples](tutorials/examples.md): hello world, a loop with an invariant, a proof by hand

## Do a task

- [Check, test and release Rattle code](how-to/everyday-work.md): check an edit, read what failed, find a bug, build, measure and
  release
- [Work on several projects in one repository](how-to/use-a-workspace.md): a workspace, whose members use each other from
  source
- [Build offline and on another host](how-to/build-offline.md)
- [Publish a Rattle crate](how-to/publish-a-can.md)
- [Check Rattle proofs in GitHub Actions](how-to/check-in-github-actions.md): on each push and in each pull request
- [Set up VS Code or Neovim for Rattle](how-to/use-an-editor.md)
- [Write Rattle with Claude Code, Codex or Cursor](how-to/work-with-an-ai-agent.md)
- [Fix Rattle build, proof and install errors](how-to/troubleshoot.md)

## Look something up

- [rack commands](reference/cli.md): every command and flag, exit statuses, error codes and files
- [Platforms and limits](reference/release.md): what rack runs on, what is installed and how large it may get
- [Rattle error messages and open goals](reference/rattle-errors.md): by the words of the message
- [The registry of Rattle crates](reference/registry.md): searching it, and what a can must be to be in it

## Understand

- [What a Rattle proof means](explanation/trust-and-proofs.md), and what you trust
- [Rattle for Rust programmers](explanation/rattle-for-rust-programmers.md)
- [A package manager for Rattle](explanation/package-manager.md): rack beside Cargo
- [Rattle, Verus and Lean](explanation/rattle-verus-lean.md)
