---
title: See errors and unproved goals in your editor
description: Set up VS Code, Neovim or another editor to show what rack check finds on the line where it is.
order: 7
---

This guide sets up an editor so that each time you save a file of a Rattle project, every error and every unproved goal is
marked on its line. It assumes [rack and its toolchain](install-rack.md).

The editor starts `rack lsp`, a language server, which runs [`rack check`](everyday-work.md#check-an-edit) for you. So the
marks are what `rack check` prints, no more and no less, and they are the same in every editor.

## Visual Studio Code

The extension is one file, `rack.vsix`, which you make from rack's public source. That takes Git and
[Node.js](https://nodejs.org) 24.5 or later:

```sh
git clone https://github.com/rattlerack/rack
cd rack/editors/vscode
npm ci
npm run package
```

This writes `rack.vsix` in that folder. To install it, choose **Install from VSIX…** in the menu of the Extensions view, or run
`code --install-extension rack.vsix`.

Then open the project's folder, and trust it when VS Code asks: a check compiles the project, so a folder that you have not
trusted gets colors only.

The extension starts the `rack` on your `PATH`, or else the one that `rack setup` installed. To have it start another,
give its path in the setting `rack.path`.

## Neovim

With Neovim 0.11 or later, add this to `init.lua`:

```lua
vim.filetype.add({
  extension = { rt = 'rattle', antt = 'antt' },
  filename = { ['rack.toml'] = 'toml', ['rack-workspace.toml'] = 'toml' },
})
vim.lsp.config('rack', {
  cmd = { 'rack', 'lsp' },
  filetypes = { 'rattle', 'antt' },
  root_markers = { 'rack-workspace.toml', 'rack.toml' },
})
vim.lsp.enable('rack')
```

`:lua vim.diagnostic.open_float()` shows a mark's whole text.

## Another editor

Have it start `rack lsp`, with no arguments, for `.rt` and `.antt` files, and speak the
[Language Server Protocol](https://microsoft.github.io/language-server-protocol/) with it on stdin and stdout. One server
serves every project that the editor opens.

## Read the marks

- **An error** is at the word that the compiler names.
- **An unproved goal** is on the line of the code that has to meet it, and a second mark is on its function. Point at the
  goal to read it whole: when it is false, it gives values that break it.
  [Check an edit](everyday-work.md#check-an-edit) says how to read one.
- **What has no line**, such as a limit that stopped the check, is on the first line of `rack.toml`.
- **"not checked"**, on the first line of every open file, says that rack could not check the project, and what to do. It
  goes by itself once that is done, in a terminal too: after `rack lock`, say. In a [workspace](use-a-workspace.md) a
  check ends at the first member with errors, so the files of the members after it say so until those are mended.

A file is checked as it is on disk, so marks change when you save. While you edit, the marks of the last check stay. The
first check with a toolchain, or with a new `rack.lock`, takes a minute or so; the editor shows how far it is.

The server never uses the network. If the toolchain is not installed, it says so and downloads nothing: run
`rack fetch` in the project's folder.

## Specs and proofs

In `.antt` files, hover, go to definition and formatting come from the AnTT of the project's own toolchain, which rack
runs in its [sandbox](../reference/cli.md#confinement).

AnTT cannot read what the compiler writes, such as `Rattle.NAME.crate.given`, which most hand-written loop invariants
import. Such an import has a note on it. The names of the other imports have hover and definition, and the proof that rests
on that one has none. `rack check` reads it all: its errors and goals are complete.
