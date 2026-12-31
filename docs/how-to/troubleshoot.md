---
title: Fix Rattle build, proof and install errors
description: What each error of rack, the Rattle compiler and the proof checker means when you install, build or prove, and what to do about it.
order: 17
---

Find the error code or the message that rack printed below, with its cause and what to do. With `--json`
the code is `error.code` and the details are in `error.details`. The full list of
codes and exit statuses is in [the command reference](../reference/cli.md#exit-statuses-and-error-codes).

Start with `rack doctor`: it checks the host, rack itself, its catalog and the default toolchain, and names
each check that fails.

## UNSUPPORTED_HOST (exit 3)

The host cannot confine a build, so rack refuses it rather than build unconfined.

- **"could not start a scope of its own"**: rack starts itself in a scope of your systemd user session, and there is none, or no
  `systemd-run`. Log in on the console, over SSH or in a desktop session, rather than through `su` or `sudo`. A minimal Debian
  also lacks the session's bus: `sudo apt-get install -y dbus-user-session`, then `systemctl --user start dbus.socket`.
  Logging out and in again may not be enough: systemd keeps your session for some seconds, and while you are logged in elsewhere.
- **"the cpu/memory/pids controller"**: your user manager is not delegated that controller. The
  `user@.service` of Ubuntu 24.04, Debian 12 and Debian 13 delegates all three; check that nothing overrides it
  (`systemctl cat user@.service`).
- **bash, gcc, coreutils**: the tool is not in `/usr/bin` or `/bin`. A build runs in the sandbox, which finds
  programs only there, so one elsewhere on your `PATH` does not count. On Ubuntu and Debian:
  `sudo apt-get install -y bash gcc coreutils`.
- **libraries**: GCC does not find a file of the C libraries, which the message names with its package. On
  Ubuntu and Debian: `sudo apt-get install -y gcc libc6-dev`. A distribution whose C library is not glibc cannot
  run the toolchain.
- **bubblewrap missing, or older than 0.7**: `sudo apt-get update && sudo apt-get install -y bubblewrap`.
- **"cgroup.kill"**: the kernel is older than Linux 5.14. Install a newer one.
- **the sandbox probe fails to make namespaces**: the kernel does not let this user make user
  namespaces. On Ubuntu, AppArmor can restrict them (`sysctl kernel.apparmor_restrict_unprivileged_userns`);
  bubblewrap needs them allowed. Allowing them is your host's security decision, not rack's.
- **"the sandbox cannot use FILE, as FOLDER is closed to it"**: rack's own program, its toolchain or its cache lies in a folder that
  others may not pass, such as another user's home. This happens to `root`: it passes such a folder itself, but the sandbox has none
  of its rights. Run rack as the owner of that folder, or keep what the message names where other users may pass, such as
  `/usr/local/bin` for the program. A project may lie in such a folder: the sandbox reads a copy of it.
- **os**: a warning, not a failure: rack is not tested on this distribution. The other checks say whether it has
  what a build needs.
- **cpu, memory, disk**: on Linux, rack needs x86-64 with AVX2, with 12 GiB of memory
  for complete checked builds and 10 GiB of disk for rack: free, or already holding its toolchains and cache.
  `doctor` reports what this host has. Its memory check fails below 11 GiB, since a machine with 12 GiB
  reports somewhat less.
- **"nothing is run confined with less than"**: the computer, or the cgroup or container that rack runs in, has too little memory for any build. The
  message says which, and how much it has. Give the container more.
- **On a Mac**, `doctor` checks macOS 27 or later, Apple silicon, memory, disk, Apple's Command Line Tools (`xcode-select --install`) and the
  system's sandbox. "processes of a sandbox outlived it" names a folder that rack uses again only once they are gone: restart the Mac if they stay.
- **setup**: another `rack` comes before the installed one on `PATH`, or the installed one is gone. Remove
  the other, or run `rack setup` again.

## TOOLCHAIN_MISSING (exit 3)

A command that needs a toolchain installs it when it is missing, so this means one of three things:

- **"--offline keeps rack off the network"**: the toolchain that the project's lock names is not on this computer. Go online
  and run `rack fetch` once.
- **"the catalog lists no toolchain"**: the id after `--toolchain`, or in `rack.toml`, is none that was published.
  `rack toolchain list` shows those that are.
- **several toolchains are installed, and none is the default** for `rack init`: give one with `--toolchain ID`, or choose the
  default with `rack toolchain default ID`.

## CACHE_MISS (exit 3)

An input is not in the cache, or the cache is full.

- **offline**: an offline build needs every locked input cached. Go online and run `rack fetch`.
- **"would pass its cap" or "bytes free"**: the cache holds 12 GiB of archives at most, and rack does
  not fill the disk. Run `rack cache prune`, which removes archives that no installed toolchain and no
  running operation needs and what rack keeps for projects that are gone, or free disk space. Pruned archives are fetched again when
  needed. `rack cache list` shows which projects take the most, and `rack cache prune --project PATH` clears one of them.

## NETWORK (exit 4)

A download failed after its retries. rack downloads over HTTPS only, directly from four hosts: the catalog and the cans
from `cans.rattlerack.com`, toolchains from `github.com`, which sends each download on to
`release-assets.githubusercontent.com`, and rack itself from `release.rattlerack.com`. It uses no proxy, and follows
redirects only to those hosts, so a firewall must let all four through.
Check the connection and try again; nothing partial was kept.

## SIGNATURE, INTEGRITY (exit 4)

What rack fetched or found cached is not what the registry published: a catalog that is not the
registry's, one that rolls back or rewrites an earlier one, one without the two lists signed with it, an archive with another
SHA-256, an archive with a link or a path outside its folder, or an installed toolchain whose files changed.
rack used none of it. Do not work around it: if it persists, report it to the registry's maintainers
with the command's `--json` output.

**"installed toolchain ID is damaged"**: files of the toolchain are gone or changed since it was installed, as after a full
disk or a deletion by hand. Run `rack toolchain install ID`, which the message names: it says that the toolchain is
damaged and installs it anew, also when it is the default, which it stays. `rack setup` does the same for the toolchain
that rack ships with. A toolchain in which nothing changed is only checked.

**"can NAME@VERSION has an invalid rack.toml: line N: KEY: is not a known field"**: nothing is wrong with the can. Its author used
a key that your rack is too old to know, such as [`large`](../reference/cli.md#the-manifest). [Update rack](install-rack.md#update-and-remove) and
run the command again. If you have the newest rack, report it as above.

**"two crates bring the C library NAME, and only one may"**, from `rack lock`: both crates say `links = "NAME"` in their `rack.toml`, and a program can have the library once. The
message says who uses each. Have them use the same one: take another version of a can above, or replace your own crate for the library by the can.

**"is linked with two static libraries called NAME that are not the same"**: the build scripts of the two crates that it names each bring one. If it is the same library, one crate
[should bring it for both](write-a-build-script.md#share-a-c-library-with-other-crates). If they are two, give one another name.

**"another toolchain ID than the one this rack ships with"**, from `rack setup`: each rack is built for one archive of
its toolchain, by its SHA-256, and the registry's catalog lists another archive under the same version. A
published toolchain never changes, so either the catalog or your rack is not genuine. rack itself is
set up, and no toolchain was fetched. [Install rack](install-rack.md) again. If the message stays, report it to the registry's
maintainers, and wait for their answer before you install that toolchain.

## "catalog N is D days old"

A warning, not a failure: the catalog rack uses was issued more than 90 days ago, and rack went on. If you
are offline, go online: any command that reads the registry fetches the newest one. If you are online, the
registry serves this one as its newest, most likely because nothing in it has changed.
[An old catalog](../explanation/trust-and-proofs.md#an-old-catalog) says what it can mean otherwise.

## "no room to keep N of M new proof results"

The build passed. The disk is short, so rack kept fewer results, and proves those steps again next time. Free disk space.
`rack proofs remove --all` frees what the kept results take.

## REVOKED (exit 4), YANKED (exit 5)

A revoked release or toolchain is never used, whatever lock names it; `rack info NAME --version V` shows the
reason. Move to another version: `rack update NAME@MINIMUM`. A yanked release is not selected by a new
lock; a lock made while it was active still builds, with a warning.

## STALE_LOCK (exit 5)

`rack.toml` (but for the project's own `version`), the generated Bazel files or the toolchain no longer match `rack.lock`. Run `rack lock`, and
review and commit the new lock. If you edited `MODULE.bazel` or `BUILD.bazel` by hand, `rack lock`
refuses: undo the edit, or run `rack lock --regenerate`, which replaces only those two files, keeps
your versions and prints where they are. They are never cleared. Before you do, read what the refusal lists: what your `BUILD.bazel` says and rack does not take over. Where it names a line for
`rack.toml`, such as `const-eval = true`, write that first.

## RESOLUTION (exit 5)

The graph cannot be resolved: a can or version does not exist, a minimum version is yanked or
not checked with your toolchain, two cans need different major versions of a third, or the graph has a
cycle or passes 256 cans. The message names the can. Change the minimum (`rack update`), or
choose a version `rack info NAME` lists as active for your toolchain.

"your project uses a can that does not support" your platform: the can's source names other platforms alone, and its proofs are not published for
yours, so it [cannot be built](../explanation/trust-and-proofs.md#a-can-without-published-proofs). Use a version that names yours, or ask its author for one.

## BUILD_FAILED, PROOF_FAILED, TEST_FAILED (exit 6)

Your code does not compile, a contract or proof does not check, or a test fails. rack prints what failed
and where, and `log`, the file that holds the whole message. `rack path log` prints its path again later.
[Failure reports](../reference/cli.md#failure-reports) lists the fields and files.

**A proof or the compiler**: each error comes first with its file and line, then each goal that is not
proved, with the line of the code that has to meet it and why it does not hold:

```text
error: a proof does not check: //:wire.tests (RattleTheorem)
  error: `frame-body_length` has goals that its tactic doesn't prove
    --> src/frame.rt:19:1
    not proved when `frame-body_length` returns at line 28: (n : ℕ) → result ≡ Some n → (0 < n) × (n ≤ 16777216) × …
      goal returns-clause-fits
      -- The hypotheses hold, and the goal fails, where it asks for `n ≤ 16777216`, at `n` = `16777217`
  exitCode: 1
  log: /home/you/.cache/rattlerack/projects/wire-3f9a1c0b7d2e4a58/reports/build.log
```

[Rattle error messages and open goals](../reference/rattle-errors.md) has the messages by their words. If the goal is false, fix the code or its contract. If it is true, answer it by its name in `proofs/`: the log has the
facts the goal may use and the lines to start from.

**A goal whose name ends in `-effects`**, or one such as `add-allowed` in Rust's dialect: the function does more than its crate's
`specs/Allows.antt` lets it, as one that uses the heap does where the file says `no_more`. No contract is at fault. Change the line in that file:
[Say what its functions may do](publish-a-can.md#say-what-its-functions-may-do). If the call is to a can that has no such file,
the can's author has to add it, or your function needs `unrestricted`.

**"the C library ssl is not on this computer, or not where the linker looks"**: a build script asks for a library of the system. Install the package that has it for
compiling. On Ubuntu and Debian its name ends in `-dev`: that of OpenSSL is `libssl-dev`. If you wrote the script, look at how it spells the library's name.

**A sentence of rack's own**: where the cause is what the crate is given and not its code, rack says so first, with what to do, and the compiler's words stand below it:

```text
error: `alloc` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`
  error: nothing named `alloc` is in scope
    --> src/lib.rt:1:5
    |
    1 | use alloc::vec::Vec;
    |     ^^^^^
```

| rack says | What to do |
|---|---|
| "is a library of the toolchain that BUILD.bazel does not give this crate yet" | Run `rack lock`, which asks the compiler for the libraries that the crate needs and writes them there. Leave the file itself as it is |
| "toolchain ID does not have" a library | The library came with a later toolchain: select one with `rack toolchain use` |
| "is a library of the toolchain that this crate is given, and the name of something else in it" | A module of yours has the library's name. Write `self::heap` or `crate::heap` for yours. If you no longer use the library, `rack lock` takes it away |
| "needs another crate's code or layout" | Set `const-eval` in `rack.toml`: [Use another crate in a constant](everyday-work.md#use-another-crate-in-a-constant) |
| "the proof does not know the value of" a constant, as a hint | The same, in the crate that declares the constant: [A constant without a value](../reference/rattle-errors.md#an-open-goal-with-a-constant-that-has-no-value) |
| "rack gives a crate no variables but those of its build script" | `env!` finds only what a `build.rt` sets, and not `CARGO_PKG_VERSION`: [What a build script says](../reference/cli.md#build-scripts) |
| "rack gives no AnTT library beside Rattle's" | Copy the files that you need of the other library into `proofs/` |
| "rest on the axiom" | Prove it without the axiom: rack accepts none, that of the excluded middle included |
| "Rattle's `alloc` has no `string`" | Take it from where the message says. Rattle's library [is not Rust's](../explanation/rattle-for-rust-programmers.md) |
| "the can NAME is broken" | Nothing in your code is wrong, and no edit of it helps. Use another version of the can, and tell its author what the message says |

**"rack has no features yet"**, a warning of `rack lock`: a `.rs` file has code under `#[cfg(feature = "..")]`. rack sets none of Cargo's features, so that code is left out, and nothing else says so. The
warning names the first place in each crate. [Move a Rust crate](move-a-rust-crate.md) says how to keep such code.

**A test**: each test that failed is named, with the runner's reason, what the test printed and where the
project declares it:

```text
error: tests failed: //:wire_test failed
  FAILED wire::tests::counters_are_canonical: panicked
    the test is at src/tests.rt:119
    it gave no message or line: outside an unconfined crate a failed assertion, a `panic!` and an `abort()` all end a test so, and rack cannot tell which it was. A failed `expect("…")` prints its text
  exitCode: 3
  log: /home/you/.cache/rattlerack/projects/wire-3f9a1c0b7d2e4a58/reports/test.log
```

Outside an unconfined crate, Rattle's `assert!`, `assert_eq!` and `panic!` print neither a message nor their
line, and end the test as `abort()` does. So rack can name only the test, not which of its assertions failed. A test that
another fault ended has another reason, such as `ran out of room` for a stack that is full, or `timed out` after [60 seconds](../reference/cli.md#how-long-tests-may-take). To have a test say more:

- mark it `#[unconfined]` and print the values before the assertion, with `eprintln!`: rack shows what a failed
  test wrote;
- or, in such a test, fail with `std::panic!` and a message, which rack shows;
- in any test, give `expect` a message in place of an assertion that a value is there. It serves for a condition too, and
  tells several apart: `(got == 42).then_some(()).expect("got is not 42")`.

```rattle
#[test]
#[unconfined]
fn clamps_into_the_range() {
    let got = clamp(42, 10, 100);
    eprintln!("got {got}, want 42");
    assert!(got == 42);
}
```

While you edit, `rack check` finds the same errors in your code, contracts and proofs in seconds, and
`rack check NAME` shows only the goals of the functions whose names start with NAME. Only a build gives the
verdict.

## IO, LOCKED (exit 7)

A file could not be read or written (check permissions and free space), or another rack command
holds the project's or the toolchain store's lock. Wait for it to finish; locks are released when their
command ends, even if it was killed.

"PROJECT/.rack is of an earlier rack and cannot be removed" is a warning, and the build goes on: earlier racks kept their files in
that folder, and rack reads nothing there now. Where it "belongs to root", or to another user, `sudo rm -r .rack` in the project
removes it, and `sudo chown -R "$USER" .rack` gives it back to you: the next command then removes it.

"rack was cut off while it changed FILE, which was edited since" means that rack or the computer was stopped in the middle of a
command such as `rack lock`, and that you changed FILE before the next one. rack finishes such a change by itself, but never
writes over an edit. Compare FILE with the new one at the path that the error gives, put what you want into FILE, remove the folder
that it names, and run `rack lock`.

## POLICY (exit 8)

`rack can prepare` refused the library: the message names the rule. `name` means that the name is taken,
by Rattle, the toolchain, rack or another author, and the message says by which: give the library another.
`uncommitted` means that a file of the can is not what the git commit has, or that the repository has no
commit: commit the files it names, or restore them. See
[Publish a Rattle crate](publish-a-can.md).

## INTERNAL (exit 9)

A defect in rack. Report it with the command, its `--json` output and `rack --version`.

## UNFINISHED (exit 10)

The build, a proof, a test run or a check was ended before it had an answer. That decides nothing about your code or its proofs, so change
neither: do what the message says about the cause, and run the command again. rack keeps no result of a step that was ended.

### A step that a signal ended

```text
error: //:app (RattleTheorem) was ended by SIGTERM, so it did not finish, and that decides nothing about the code or its proofs
```

- **`SIGTERM`, `SIGKILL`, `SIGINT`**: rack did not send it. Look first for a guard against full memory on your computer, such as
  `earlyoom` or `systemd-oomd`, whose log names what it ended. Then give the build more memory, as below.
- **`SIGSEGV`, `SIGABRT`, `SIGILL`, `SIGTRAP`**: the compiler or the prover crashed. If it does so each time, report it with the log.

A command that you end yourself, with Ctrl-C, is `CANCELLED` (exit 130).

### A limit that stops a build

A build or check that passes 4 hours, or writes more output than it may, is stopped. Three other limits make a step of it
fail, or Bazel itself, and rack then names the limit and not the step:

```text
error: bazel build reached rack's limit of 1024 processes and threads, so it did not finish, and that decides nothing about the code or its proofs
error: bazel build ran out of memory, so it did not finish, and that decides nothing about the code or its proofs: ...
error: bazel build filled its scratch space of 16 GiB, so it did not finish, and that decides nothing about the code or its proofs. ...
```

- **Processes and threads**: 1024 at once. rack's own builds need about half of that at most, so look first for a test of yours
  that starts many.
- **Memory**: 32 GiB, or [on Linux what the computer or its cgroup can give](../reference/cli.md#confinement) if that is less: the error says which it was. Other programs
  may leave it less still, so close what else uses memory, another rack among them. In a container or a cgroup, raise its limit.
  On Linux, what a build writes is kept in memory until it ends, up to 16 GiB, and the error says how much that was. The rest is
  what the proofs took: the largest theorem of a large crate can take more than 5 GiB. rack checks fewer proofs at once where there is
  less memory, by what the computer has, or by the limit of the cgroup that rack runs in, such as a container's. It does not know what other programs take.
- **Scratch space**: 16 GiB, for all that one build writes: what it makes of every crate, and the files of its tests. A build of
  [`rack verify --proof-files`](../reference/cli.md#proof-files) that proves the toolchain's library has 22 GiB. It takes nothing of
  your disk on Linux, where it is memory: a computer with less than that has less of it, and closing other programs gives no more.
  [Prove less at once](#a-build-that-fills-its-scratch-space).

For the first two, fewer CPUs need less at once: `taskset -c 0-3 rack build` builds on four, and `taskset -c 0-1 rack build` on two. It takes longer, and gives the same result.
What it saves is mostly that fewer proofs run side by side. On one CPU each runs alone, and if that is still too much, only more memory helps.

If a crate of yours is so large that its proof has no room for another beside it, say so in its `rack.toml`, above `[dependencies]`. Then nobody
has to choose the CPUs for it. As a rough guide, think of it from about 12,000 lines of code and proofs:

```toml
large = true
```

Then run `rack lock`, which writes `large = True` into `BUILD.bazel`. No other theorem runs beside the crate's own, which is proved with 4 threads
in place of 12, since each takes some memory too. In a workspace the crate also has [a build of its own](../reference/cli.md#large-members).
It takes longer, and proves the same;
the first build after you set it, or take it out, proves that theorem again. Leave it out of a crate that builds without it:
it needs rack 0.337 or newer, and [an older rack refuses a published can that has it](../reference/registry.md#a-can-with-a-key-that-an-older-rack-does-not-know).

### A build that fills its scratch space

`scratchLeft` in the message is the fewest bytes that were free. On a Mac a full scratch space still shows some, about 32 MiB of the 16 GiB, which
nothing can use. The command may have failed for a reason of its own too, such as a proof that does not check: a run with room to spare shows it.

- **In a workspace**, look at the member that rack names, whose proofs take the most of it. Put `large = true` in its `rack.toml`, above
  `[dependencies]`, and run `rack lock`: rack then proves it in [a build of its own](../reference/cli.md#large-members).
- **When a member that is large already fills a build by itself**, the bound stays the same, so give the build less. If only `rack test` or
  `rack verify` fills it, move tests of what the crate makes public into a library of their own that uses it: they are then proved in another build.
  If `rack build` fills it too, split the crate into several.
- **Where rack names the toolchain's library or the cans**, no member is to blame. Give the build less of your own: put `large = true` in the members that
  prove the most, so that they are proved in others.
- **Where rack names nothing**, prove less at once: `rack build --member NAME`, those that others use first. The next build takes their
  proofs, which needs less room than proving them.
- **In `rack test`**, look for a test that writes large files, and have it write less.
