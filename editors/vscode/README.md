# Rattle Language Server by RattleRack

Each time you save a file of a [Rattle](https://github.com/rattlerack/rattle) project, see its errors and its unproved goals on their lines.
This extension is independent, community-operated tooling, not affiliated with or endorsed by Rattle's authors.

Rattle is an experimental research language in which a function carries a contract, and the build proves that its code meets it. A *goal* is
something that has to be proved. This extension shows which goals are still open, and why.

![VS Code with a function named above, whose code takes 1 too much. Beside the code the goals panel says that there is 1 open goal: that the result is value - low. Below it are why it is open, with values that break it, what is known there, folded, and a button that starts its proof.](https://raw.githubusercontent.com/rattlerack/rack/1b542eff894e4b9cce3101b192c834949df1af39/docs/how-to/goal-panel.png)

## What you need

The extension starts [rack](https://rattlerack.com), the package manager and build tool for Rattle, which checks your project. rack runs on
**Linux on x86-64**, and on a **Mac with Apple silicon** and macOS 27 or later. On either it needs 12 GiB of memory and 10 GiB of free disk.
Without rack, files have colors only, and the panel says so. Its button **Install rack** types the commands that install it into a terminal,
on a Mac with Homebrew and on Ubuntu 24.04, Debian 12 and Debian 13: read them, and press Enter to run them.

On a Mac, rack builds with a crate whose proofs are not published for a Mac, and
[warns you of it by name](https://rattlerack.com/docs/how-to/everyday-work#when-rack-warns-that-a-can-is-not-proved). A crate whose author names
Linux alone does not build on a Mac, and rack says so before it builds.

1. Install rack with that button, or as [the install page](https://rattlerack.com/install) says. Its last command, `rack setup`, downloads the
   Rattle toolchain, about 0.9 GB.
2. Open the folder of a project, one with a `rack.toml`, and trust it when VS Code asks: a check compiles the project. To make a new one,
   run `rack init demo --kind lib`, then `rack lock` in the folder `demo`.
3. Open a `.rt` file. On Linux the first check takes a minute or so, and later ones a few seconds. On a Mac the first one with a
   toolchain takes about eleven minutes, the first after a new `rack.lock` four to five, and later ones about one.

If the extension does not find your rack, give its path in the setting `rack.path`.

## What it does

- **Errors and goals**: what `rack check` finds is marked where it is. Point at an unproved goal to read it, with values that break it when
  it is false.
- **The goals at the cursor**: a panel beside the code shows the open goals of the function you are in, what is known there and the values
  that break them, and starts a proof that is missing in `proofs/`. If you do not see it, run
  **RattleRack: Focus on Goals View** from the Command Palette.
- **From a function to its proofs**: Go to Implementations; and Go to Declaration from a proof to its function.
- **What a name leads to**: point at a name in a `.rt` file to see its declaration with its contract, and its documentation; Go to
  Definition opens it, in the project, its libraries or Rattle's own.
- **Names as you type**: the functions, types, modules and macros that fit at the cursor, each with its signature.
- **Specs and proofs**: hover, Go to Definition and Format Document in `.antt` files, which hold the specifications and proofs.
- **Colors** for Rattle (`.rt`), AnTT (`.antt`) and `rack.toml`.
- **Not checked is not right**: when rack cannot check a project, for a stale `rack.lock` say, every open file says so, and what to do.

Types of expressions, and the fields and methods after a `.`, come from the project's toolchain: on Linux, from toolchain 0.27.376 on.

[The guide](https://rattlerack.com/docs/how-to/use-an-editor) says more, and how to set up Neovim and other editors.

## Before you rely on it

Rattle is experimental research software: a passing check is not a build's verdict, nor a guarantee for production.
