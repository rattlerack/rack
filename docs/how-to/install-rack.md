---
title: Install Rattle on Linux and macOS
description: Install the Rattle programming language on Ubuntu or Debian on x86-64, or on a Mac with Apple silicon. Two commands on a Mac, and no compiler to build from source.
order: 1
---

To install Rattle, install rack with apt or Homebrew and run `rack setup`: it brings the Rattle compiler, the AnTT proof checker and
the standard library, prebuilt. Nothing of it is compiled on your computer.

The build is RattleRack's own, from [its fork](https://github.com/rattlerack/rattle) of Anthropic's source, and not a release of Anthropic's. RattleRack is
independent and community-operated. New to the language? Read [what Rattle is](../explanation/what-is-rattle.md).

## Install on a Mac

On a Mac with Apple silicon and macOS 27 or later, install rack with [Homebrew](https://brew.sh):

```sh
brew install rattlerack/tap/rack
```

Homebrew may ask whether to trust and load `rattlerack/tap/rack`, since it is not one of Homebrew's own formulas: press `y` to go on.

Then have rack install the Rattle toolchain, and open a new shell:

```sh
rack setup
```

## Check that it works

```sh
rack doctor
```

It checks your computer, rack and the toolchain, one to a line. When all is well each line says `pass`, or `not-applicable`. Some of them, on Debian 13:

```text
os             pass        Debian 13
cpu            pass        x86-64 with AVX2
memory         pass        15.3 GiB
toolchain      pass        toolchain 0.27.376 verified; Bazel 9.3.1, the compiler and AnTT run
```

A line that says `fail` names what is missing, and [the list of errors](troubleshoot.md) says what to do. Now make [your first program](../tutorials/first-program.md).

## What a Mac needs

A Mac with Apple silicon, macOS 27 or later, 12 GiB of memory, 10 GiB of free disk, and Apple's Command Line Tools, which Homebrew installs too
(`xcode-select --install`). Nothing else has to be installed.

On a Mac, rack builds with a crate whose proofs are not published for a Mac, and
[warns you of it by name](everyday-work.md#when-rack-warns-that-a-can-is-not-proved). A crate whose author names Linux alone does not build on a Mac, and rack says
so before it builds.
The first build of a program takes five to eight minutes. [What differs from Linux](../reference/release.md#macos) has the rest.

rack is signed and not notarized by Apple. macOS runs what Homebrew or `curl` brings, and refuses a copy that a browser downloaded, until you allow it in
System Settings, under Privacy & Security.

## What Linux needs

- Linux on x86-64 with AVX2. rack is tested on Ubuntu 24.04, Debian 12 and Debian 13;
- 12 GiB of memory, and 10 GiB of free disk. What a build writes is kept in memory until it ends, up to 16 GiB, beside what its proofs take:
  [a large crate needs more](troubleshoot.md#a-limit-that-stops-a-build);
- a systemd user session: you have one when you log in on the console, over SSH or in a desktop session, as root too, but not through `su` or `sudo`;
- bubblewrap, GCC, the C library's headers and the systemd user session's bus. apt installs them with rack. For the download, install them yourself:

  ```sh
  sudo apt-get update && sudo apt-get install -y bubblewrap gcc libc6-dev dbus-user-session
  ```

  If you are root, leave `sudo` out: a Debian machine may not have it. Then start the bus in the session you are in, which may
  have begun before the bus was installed:

  ```sh
  systemctl --user start dbus.socket
  ```

  Where the bus runs already, this changes nothing. If apt installs rack, run it once after that too.

[Supported platforms](../reference/release.md#supported-platform) has the whole list. On another
distribution, install the same from its own packages: `rack doctor` names what is still missing, and warns that rack is not
tested there.

## What is installed

rack is one program. The Rattle toolchain is the Rattle compiler, the AnTT proof checker, the standard library with
its proof results, and Bazel with its rules and modules, with their licences and a proof report. It is
all prebuilt, so nothing is compiled on your computer. The toolchain is a download of about 0.9 GB and takes about
4.4 GiB of disk. rack checks everything it downloads before it uses it.

`rack setup` installs the toolchain. You need not run it for that: the first command that needs a toolchain you do not have
says so, installs it and goes on. So a project from another computer builds with one `rack build`.

Both go in your home folder, for you alone. [Files](../reference/cli.md#files) says where.

## Update and remove

rack looks for a newer release about once a day and tells you of it. It installs one only when you say so: with
`sudo apt update && sudo apt install --only-upgrade rack`, or, if you downloaded rack, `rack self update`. With Homebrew it is
`brew update && brew upgrade rack`. Your toolchains and projects stay as they are.

Update rack too when you take a newer toolchain. An older rack builds, tests and verifies with one, but may lack what is new in it: an editor can then
[show no types](use-an-editor.md#when-nothing-is-shown).

To remove rack, run `rack self uninstall`, which removes its toolchains, cache and settings from your home folder. If apt installed rack, run
`sudo apt remove rack` after it, or `sudo apt purge rack` to leave no entry of rack among apt's packages either. With Homebrew, run
`brew uninstall rack`. Your projects stay, and so do copies of files in them that you edited by hand and rack replaced: rack says where those
are.

apt keeps rack's repository and the packages that it installed for rack, such as GCC. To remove the repository, run
`sudo rm /etc/apt/sources.list.d/rattlerack.list /usr/share/keyrings/rattlerack.gpg`. `sudo apt autoremove` lists the packages that
nothing else needs, and asks before it removes them.

The [command reference](../reference/cli.md#commands) has the other commands, under `self`.

## Next

[The Rattle tutorial](../tutorials/first-program.md) shows how a project is made, proved, tested and run.
