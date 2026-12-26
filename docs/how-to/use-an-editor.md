---
title: See errors and unproved goals in your editor
description: Set up VS Code, Neovim or another editor to show what rack check finds, and to work on the goals of a function beside its code.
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

A panel beside the code shows [the goals of the function at the cursor](#work-on-the-goals-of-a-function). If it is closed, run
**Goals: Focus on Goals View** from the Command Palette.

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

For [the goals of the function at the cursor](#work-on-the-goals-of-a-function) in a split, add this below it, and run `:RackGoals`:

```lua
local goals = vim.api.nvim_create_buf(false, true)
local function show()
  local client = vim.lsp.get_clients({ bufnr = 0, name = 'rack' })[1]
  if not client or vim.fn.bufwinid(goals) == -1 then return end
  client:request('rack/goals', vim.lsp.util.make_position_params(0, client.offset_encoding), function(_, answer)
    if answer then vim.api.nvim_buf_set_lines(goals, 0, -1, false, vim.split(answer.rendered, '\n')) end
  end)
end
vim.lsp.config('rack', {
  capabilities = { experimental = { rackGoals = true } },
  handlers = { ['rack/goalsChanged'] = function() show() end },
})
vim.api.nvim_create_autocmd('CursorHold', { callback = show })
vim.api.nvim_create_user_command('RackGoals', function()
  vim.api.nvim_open_win(goals, false, { split = 'right' })
  show()
end, {})
```

## Another editor

Have it start `rack lsp`, with no arguments, for `.rt` and `.antt` files, and speak the
[Language Server Protocol](https://microsoft.github.io/language-server-protocol/) with it on stdin and stdout. One server
serves every project that the editor opens. For a panel of goals, [the reference](../reference/cli.md#the-goals-at-a-place) has the request to send.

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

## Work on the goals of a function

Put the cursor in a function. The panel shows its open goals, and follows the cursor and each check:

![VS Code with a function named above, whose code takes 1 too much. Beside the code the goals panel says that there is 1 open goal: that the result is value - low. Below it are why it is open, with values that break it, what is known there, folded, and a button that starts its proof.](goal-panel.png)

- **The goal** comes first, then why it is open. When it is false, that gives values that break it: mend the code or the contract.
- **What is known** there is folded below it: all the facts that a proof may use, by the names that it uses them by.
- **No open goal** is said only when the last check passed and nothing was edited since. When a check fails elsewhere, the panel says that no goal is
  *listed* here, since an error can hide goals.
- **After an edit** the goals stay, and say that they are from before it. Save to check again.

If a goal is true and its tactic cannot prove it, start its proof:

1. Choose **Start the proof** in the panel, or the code action (the light bulb) in the function. The compiler's own start of the proof goes into
   `proofs/Lib.antt`, and the cursor goes there. The file is not saved yet, and undo takes the text back.
2. Write the proof in place of `grind_qf`, and save. While it does not check, the panel shows the error and the goal as it was last open.

The compiler gives a start for one goal of a function at a time; the next goal's comes with the next check. A proof that is there is never changed: the
action goes to it instead. Where the start cannot be placed safely, the panel says why, and **Copy its start** lets you place it yourself. What the
compiler says of an invariant that is missing is there to copy too.

To go from a function to its proofs in `proofs/`, use **Go to Implementations**, and from a proof to its function **Go to Declaration**. The panel has links
to both. In Neovim, `:lua vim.lsp.buf.implementation()` and `:lua vim.lsp.buf.declaration()` do it, and `:lua vim.lsp.buf.code_action()` starts a proof.

## See what a name leads to

In a `.rt` file, point at the name of a function, a type or another item, where it is declared or where it is used. The editor shows:

1. its declaration, with `requires` and `ensures` word for word as the source has them
2. the conditions that it is under, and whether it is total
3. its documentation
4. its path, the crate and version it is from, and its file and line

**Go to Definition** opens it there. In Neovim, `K` and `:lua vim.lsp.buf.definition()` do the two.

This works for the items of your project, of the cans in `rack.lock`, and of Rattle's own library. It needs no check and reads the text as
you type it, so also a file that is not saved or whose code is not complete.

It reads only the source, and shows nothing where that does not settle which item is meant:

- **A method or a field** after a `.`: that depends on the type of what is before it. `Type::name` is shown.
- **A local, a parameter or a generic parameter**, and a function whose name one of them may have.
- **Two items of one name**, such as two under different `#[cfg(…)]`, or `assert!`, of which the library has two.
- **What a macro may write**, and names inside a macro's call, except in the library's own such as `format!`.
- **Names inside `requires` and `ensures`.**

If the names of a can show nothing, run `rack fetch` in the project's folder: the server downloads nothing. A can's file opens read-only.

## Specs and proofs

In `.antt` files, hover, go to definition and formatting come from the AnTT of the project's own toolchain, which rack
runs in its [sandbox](../reference/cli.md#confinement).

AnTT cannot read what the compiler writes, such as `Rattle.NAME.crate.given`, which most hand-written loop invariants
import. Such an import has a note on it. The names of the other imports have hover and definition, and the proof that rests
on that one has none. `rack check` reads it all: its errors and goals are complete.
