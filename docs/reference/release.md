---
title: Platforms and limits of the Rattle toolchain
description: The platforms rack supports, what is installed with the Rattle toolchain, the limits rack holds to, and how to check a download against its source.
order: 2
---

What rack runs on, what is installed, and the limits rack holds to.

## Supported platform

Linux on x86-64 with AVX2, and macOS on Apple silicon.

### Linux

rack is tested on Ubuntu 24.04, Debian 12 and Debian 13. It runs on
any distribution that has what a build needs, and `rack doctor` warns that it is not tested there:

- a systemd user session, whose `user@.service` delegates the cpu, memory and pids controllers of
  cgroup v2 (those of the tested distributions do);
- Linux 5.14 or later;
- bubblewrap 0.7 or later, with user, mount, PID and network namespaces available to the user who runs rack;
- Bash, GNU coreutils and GCC, in `/usr/bin` or `/bin`;
- glibc with its development files, libstdc++ and libgcc;
- 12 GiB of memory for complete checked builds. `rack doctor` passes a host that reports at least 11 GiB,
  since a machine's firmware and kernel keep some of its memory for themselves;
- 10 GiB of disk for rack: free space and what its installed toolchains and cache already take, together.

### macOS

- a Mac with Apple silicon, and macOS 27 or later;
- Apple's Command Line Tools;
- 12 GiB of memory, and 10 GiB of disk, counted as on Linux.

What differs from Linux:

| | On a Mac |
|---|---|
| What a proof covers | The contracts, and each function's machine code. Not the start, memory, threads, link and macOS's own library. [Trust and proofs](../explanation/trust-and-proofs.md#on-a-mac) says more |
| The proofs of cans | Published after those for Linux. rack builds with a can whose proofs are not published for a Mac, proves your own code against what it promises, and [warns of it by name](../explanation/trust-and-proofs.md#a-can-without-published-proofs). `rack verify` proves everything on your Mac, and later builds take that |
| Which cans build | Each whose source names `aarch64-macos` or no platform. One whose author names Linux alone does not, and rack says so before it builds |
| Speed of a build | Several minutes, where Linux takes about one. `rack check` answers in about one, once it has prepared the project |
| Speed of what you build | Slower than on Linux: the code is not optimized |
| The sandbox | The same rules, held in other ways, and three are [weaker](../explanation/trust-and-proofs.md#why-builds-are-confined) |
| In an editor | [The source alone answers](../how-to/use-an-editor.md#see-what-a-name-leads-to), so no types are shown, and no names after a `.` |
| `rack.lock` | The same file on both. A project locked on one builds on the other, if its cans build there |

There is no Windows build, none for Linux on Arm or for Intel Macs, and no option to build without the sandbox. On any other
host `rack doctor` says what is missing, and the commands that confine refuse to run.

## What is installed

| | What it is | Size |
|---|---|---|
| rack | One program, static on Linux, with the licences of what it uses | at most 20 MiB |
| The toolchain | The Rattle compiler, AnTT, Bazel and its rules, the standard library with its proof results, the Bazel modules a build needs, every upstream licence and notice, and the toolchain's proof report | a download of about 0.9 GB, about 3.8 GB installed |

The toolchain is built from RattleRack's own fork of Rattle, [github.com/rattlerack/rattle](https://github.com/rattlerack/rattle), whose history says what differs from upstream; its proof report names the commit. Linux's and a Mac's are made from the same commit and have one version. Its version is RattleRack's own number, not a version of the Rattle
language. Each rack installs the one toolchain it was released with, and several toolchains can be installed side by side.

rack keeps the toolchain's archive in its cache, so the two take about 4.4 GiB together.

## Limits

| | Limit |
|---|---|
| Toolchain archive | 1.5 GiB packed, 8 GiB installed |
| Can archive | 16 MiB |
| Project | 64 KiB manifest, 4 MiB lock, 256 resolved cans |
| Cache | 12 GiB of cached archives by default; installed toolchains and project outputs are separate. rack refuses new data before passing the cap or the free disk, and says how to clean up (`rack cache prune`) |
| Sandbox | 32 GiB of memory, or [on Linux what the computer can give](cli.md#confinement) if that is less, 12 cores (on a Mac, Bazel is told how many to use and nothing holds it to that), 1024 processes and threads, 16 GiB of output and scratch; 4 hours a build, 60 seconds a run |
| Catalog | 500 releases. It does not expire, and rack says so when it was issued more than 90 days ago |

RattleRack guarantees no service level.

## Check a download against its source

Every archive and package of rack names the commit it was built from. With curl, jq and git, in an empty folder, you can check the newest
release from the outside.

1. Download its files, and compare each with the SHA-256 that the release's manifest gives. On a Mac, `shasum -a 256` stands for `sha256sum`:

   ```sh
   curl -fsSLO https://release.rattlerack.com/rack/manifest
   jq '.channels.release | .versions[.latestVersion].platforms[].installers[]' manifest > files.json
   jq -r .path files.json | xargs -n 1 curl -fsSLO
   jq -r '"\(.sha256)  \(.name)"' files.json | sha256sum --check
   ```

2. Read the commit in the archive for Linux. The one for a Mac, `rack-*-darwin-arm64.tar.gz`, has the same file:

   ```sh
   tar -xzOf rack-*-linux-x86_64.tar.gz rack/sbom.spdx.json | jq -r '.packages[] | select(.name == "rack") | .sourceInfo'
   ```

3. Compare it with the branch `release` of rack's repository, which stands on the commit of the newest release, and the published source with
   the files of that commit:

   ```sh
   git clone https://github.com/rattlerack/rack source
   git -C source rev-parse origin/release
   version=$(jq -r .channels.release.latestVersion manifest)
   gzip -dc "rack-$version-source.tar.gz" > source.tar
   git -C source archive --prefix="rack-$version/" origin/release | cmp - source.tar && echo "the same source"
   ```

A rack that is installed names its commit too: `rack --version --json` gives it as `commit`. If it gives none, that rack is an older one, or one
that you built yourself. The file `sbom.spdx.json` is beside the program: apt puts both in `/opt/rack`.

These steps show that you have the files RattleRack released, which commit they say they were built from, and what the source is at that commit. They do
not build rack again, so they do not show that the program came from that source.

### The compiler

Each toolchain is a release of [github.com/rattlerack/rattle](https://github.com/rattlerack/rattle/releases), `toolchain-VERSION`, whose tag is on the
commit that its compiler was built from. `PROOF-REPORT.md`, in the toolchain's archive and at the top of the installed toolchain, names that commit under
"Source", and says what is proved on that platform, and what is trusted without a proof. In a project, this prints where it is:

```sh
echo "$(rack path toolchain)/PROOF-REPORT.md"
```
