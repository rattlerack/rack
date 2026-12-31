---
title: Learn and use Rattle
description: How to install Rattle with rack, write and prove a program, use verified Rattle crates and share your own.
order: 0
---

Install Rattle, write your first program, and look up what the compiler tells you. The commands on these pages are rack's, which builds
and proves your project.

Rattle is a research preview: read [what a proof means](explanation/trust-and-proofs.md) before you rely on one.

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
- [Read a proof that fails](how-to/read-a-failing-proof.md): what is missing, and how to mend it
- [Prove a loop](how-to/prove-a-loop.md): find its invariant, and its measure
- [Read and write JSON](how-to/read-and-write-json.md)
- [Read files and arguments](how-to/read-files-and-arguments.md) in a command-line program
- [Hash and encode data](how-to/hash-and-encode-data.md): SHA-256, CRC-32, hexadecimal and Base64
- [Write an HTTP server](how-to/write-an-http-server.md) with the standard library
- [Move a Rust crate to Rattle](how-to/move-a-rust-crate.md): its file as it is, then its core with a contract
- [Write a build script](how-to/write-a-build-script.md): a `build.rt` that writes source before the crate is built
- [Limit a crate to Linux or macOS](how-to/limit-a-crate-to-a-system.md), or give it a part for each
- [Install files with a Rattle program](how-to/install-files-with-a-program.md): a program in C, fonts or other files beside your own
- [Work on several projects in one repository](how-to/use-a-workspace.md): a workspace, whose members use each other from
  source
- [Build offline and on another host](how-to/build-offline.md)
- [Publish a Rattle crate](how-to/publish-a-can.md): prepare it yourself and open a pull request
- [Submit a crate](https://github.com/rattlerack/cans/issues/new?template=submit-a-crate.yml): say in a form on GitHub where it is, and someone from the community prepares it
- [Check Rattle proofs in GitHub Actions](how-to/check-in-github-actions.md): on each push and in each pull request
- [Set up VS Code or Neovim for Rattle](how-to/use-an-editor.md)
- [Write Rattle with Claude Code, Codex or Cursor](how-to/work-with-an-ai-agent.md)
- [Fix Rattle build, proof and install errors](how-to/troubleshoot.md)

## Look something up

- [rack commands](reference/cli.md): every command and flag, exit statuses, error codes and files
- [Platforms and limits](reference/release.md): what rack runs on, what is installed and how large it may get
- [Rattle error messages and open goals](reference/rattle-errors.md): by the words of the message
- [Rattle cheatsheet](reference/cheatsheet.md): contracts, symbols, arithmetic and loops on one page
- [The registry of Rattle crates](reference/registry.md): searching it, and what a can must be to be in it
- [The documentation of a crate](reference/registry.md#where-a-crates-documentation-is): where it is, for any crate

## Understand

- [What a Rattle proof means](explanation/trust-and-proofs.md), and what you trust
- [Rattle for Rust programmers](explanation/rattle-for-rust-programmers.md)
- [A package manager for Rattle](explanation/package-manager.md): rack beside Cargo
- [Rattle, Verus and Lean](explanation/rattle-verus-lean.md)

## Before you rely on it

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
