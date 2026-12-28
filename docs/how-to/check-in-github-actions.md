---
title: Check Rattle proofs in GitHub Actions
description: Have GitHub check every proof and run every test of a Rattle crate or program, on each push and in each pull request, with the action check-can.
order: 10
---

This guide has GitHub Actions check a Rattle project on each push to its default branch and in each pull request: every proof, and every
test. It works for a library and for a program that you build with [rack](../explanation/package-manager.md).

## Add the workflow

Commit `rack.lock`, then add `.github/workflows/check.yml` to the repository:

```yaml
on:
  push:
    branches: [main]
  pull_request:
  schedule:
    - cron: '23 5 * * 1'
permissions:
  contents: read
jobs:
  check:
    runs-on: ubuntu-24.04
    timeout-minutes: 90
    steps:
      - uses: actions/checkout@v7
      - uses: rattlerack/check-can@588a50f46d7b9763bbce7593f9881e78380247be # v0.3.59
```

For `main`, put the name of the repository's default branch; any other branch is checked once it has a pull request.
The line names release v0.3.59 of the action by its commit, so it always runs the same action. For a newer one, take the commit and the
version of [its newest release](https://github.com/rattlerack/check-can/releases/latest).

It installs rack and the toolchain that `rack.lock` names, checks every proof and runs the tests, on Linux: a pass there says nothing of a Mac. A library it also holds to
[the publication policy](../reference/registry.md#the-publication-policy). A goal that is not proved, a contract that the compiler
refuses and a test that fails are shown at their lines in the pull request, up to ten of them. The summary of the run has all that
rack reported, and names the rack and the toolchain that checked.

## Choose what is checked

- **The project is in a folder of the repository**: name the folder.
- **The library is not meant for the registry**: set `for-registry` to `false`. The proofs are checked and the tests run, and nothing
  asks for a licence, a description or a homepage. A program is checked so without the setting.

```yaml
      - uses: rattlerack/check-can@588a50f46d7b9763bbce7593f9881e78380247be # v0.3.59
        with:
          folder: libs/snakebyte
          for-registry: false
```

## What can change between two runs

- **The toolchain is the one in `rack.lock`.** A pull request that changes the lock is checked with the toolchain it selects, and the
  summary says when that is not the default branch's. Look at such a change before you merge it.
- **rack is always the newest.** A new rack can refuse what an older one took, so a library that passed yesterday can fail today
  without a change of yours. The weekly run, `schedule`, finds that when you do not push. The summary says why it failed, and links to what
  to do.
- **Only the toolchain's archive is kept between runs**, from a push to the default branch, and rack checks it each time. No proof
  result is kept, so no run rests on what another one, or somebody else's pull request, says it proved.

Keep the event `pull_request`, and do not put `pull_request_target` in its place: that one runs a stranger's code with your
repository's rights. The repository has to be public, since GitHub's machines for private ones have less memory than a build needs.
