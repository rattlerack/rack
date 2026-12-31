---
title: Install a program written in Rattle
description: Build a published Rattle program from its source with rack install, run it by its name, update it and remove it.
order: 2
---

This guide is for whoever wants to use a program that is published as a can. You need no project, only
[rack](install-rack.md), on [a host that has what a build needs](../reference/release.md#supported-platform).

`rack install` does what `cargo install` does. It fetches the program's source, checks it against the catalog, builds it on your computer
and puts its command on your `PATH`. The registry has no finished programs.

## Install it

```sh
rack install NAME
```

For a version of your choice, write `NAME@1.2.3`. Then run the program by its name:

```sh
NAME
```

If the shell does not find it, run `rack setup` and open a new shell.

- **How long it takes** depends on the program: from under a minute on Linux, and several minutes on a Mac, to hours, for a large one whose proofs are all checked here. rack takes the proof
  results that the registry publishes with the program and its cans, where they are of the very same source, and checks the rest.
  The first install also fetches the toolchain, if you lack the one that the program was checked with.
- **To check every proof yourself**, add `--verify`. rack then takes no result, not even one of your own earlier builds.
- **If rack warns that a can in it is not proved**, nobody has published its proofs for your platform. The program is installed all the same, but it is
  [not proved as a whole](../explanation/trust-and-proofs.md#a-can-without-published-proofs): `rack install --verify NAME` proves everything here,
  which can take hours, and installs it so.
- **If its author, or that of a can in it, names Linux alone**, it does not build on a Mac, and rack says so before it builds.
- **If it needs something that your computer lacks**, such as a compiler for its build script or a newer Linux, the script or the program itself says so.

The program is built in [rack's sandbox](../explanation/trust-and-proofs.md#why-builds-are-confined), but for a build script, its own or a can's: that runs with your rights while you install it. Once installed, it runs as any other
program of yours does, with your rights and outside the sandbox.

## See what is installed, and update it

```sh
rack install --list
```

This shows each program with its version, and says when a newer version is there or when something in it was withdrawn. It needs no network: it
goes by the catalog that rack fetched last.

To update a program, install it again:

```sh
rack install NAME
```

If the build fails, the version that you have stays.

## Install it for everybody on the computer

On Linux, with `sudo`:

```sh
sudo rack install --system NAME
```

You build the program, with your own rights, and root only puts it in place: in `/opt/rattlerack`, with its command in `/usr/local/bin`. root runs
nothing of it. `rack install --list` shows it to every user, and `sudo rack uninstall --system NAME` removes it.

If you installed the program for yourself before, with the same toolchain, root takes that build, and nothing is built again.

**If a program says that it may not make user namespaces**, by which a browser isolates its pages, install it so, and let it:

```sh
sudo rack install --system --allow-user-namespaces NAME
```

If you had installed it for yourself, then run `rack uninstall NAME`: your own copy comes first on `PATH`, and has no such leave. On a Linux that
keeps user namespaces from programs, rack says all this after an install, with the command.

Ubuntu lets a program make them only if a profile of AppArmor names it, and that is safe only where root alone can write. With the option, rack writes the
profile, and says where. Give the option again when you update the program: without it, rack takes the leave back, and says so.

root has to run a rack that nobody else can change. The one from apt is. If yours is in your home folder, rack says how to give root a copy.

## Install your own program

In a project's folder, or with the path of one:

```sh
rack install --path .
```

This builds the program from the project's `rack.lock`, and replaces the installed one whatever its version. `--system` goes with it too.

## Remove it

```sh
rack uninstall NAME
```

This removes the command and the program's files. What the program itself wrote elsewhere stays.

## If something is withdrawn

- **Yanked** versions have a fault that their author wants nobody new to get. rack installs an older version instead, or refuses the one
  you name. A program that is built from a yanked can is installed, with a warning.
- **Revoked** ones are harmful. rack refuses them, also as a can or the toolchain of another program. One that you installed before still
  starts. rack says after a command, at most once a day, what was revoked, why, and how to remove it, and so does `rack install --list`.
