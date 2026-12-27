---
title: RattleRack documentation
description: How to install rack, write and prove a Rattle program, use verified Rattle libraries and share your own.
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
> more; [Trust and proofs](explanation/trust-and-proofs.md) says what it does mean.

RattleRack is a set of developer tools for the Rattle language: `rack`, a package manager and build tool; a prebuilt,
pinned Rattle toolchain; a package registry of verified Rattle libraries; and reproducible Bazel builds that check every proof.
It runs on Linux x86-64 with AVX2, and is tested on Ubuntu 24.04, Debian 12 and Debian 13
([supported platform](reference/release.md#supported-platform)).

A crate in the registry is a **can**, short for rattle can: its source, specifications and proofs, in one archive that never
changes. The registry checks every proof before it publishes one, and `rack verify` checks them all again on your machine.

## Start here

- [Install rack and the Rattle toolchain](how-to/install-rack.md)
- [Your first Rattle program with rack](tutorials/first-program.md): make a program, build, test, prove and run it, and
  build it again offline

## Do a task

- [Developing Rattle projects with rack](how-to/everyday-work.md): check an edit, read what failed, find a bug, step through a program, build, measure and
  release
- [Work on several projects in one repository](how-to/use-a-workspace.md): a workspace, whose members use each other from
  source
- [Build offline and on another host](how-to/build-offline.md)
- [Submit a crate](how-to/publish-a-can.md): share a Rattle library
- [See errors and unproved goals in your editor](how-to/use-an-editor.md): VS Code, Neovim and others
- [Set up a project for an AI agent](how-to/work-with-an-ai-agent.md): Claude Code, Codex, Cursor and others
- [Troubleshoot rack](how-to/troubleshoot.md)

## Look something up

- [rack commands](reference/cli.md): every command and flag, exit statuses, error codes and files
- [Platform, contents and limits](reference/release.md): what rack runs on, what is installed and how large it may get
- [The registry of cans](reference/registry.md): searching it, and what a can must be to be in it

## Understand

- [Trust and proofs](explanation/trust-and-proofs.md): what a checked proof means, and what it does not
