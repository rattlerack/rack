---
title: Set up VS Code or Neovim for Rattle
description: Rattle in VS Code, with an extension from the Marketplace, and in Neovim and other editors. Errors and unproved goals on their lines, completion and types.
order: 15
---

rack has a Rattle language server, and a VS Code extension that is on the Marketplace: each time you save a file, every error and
unproved goal is marked on its line. This guide assumes [rack and its toolchain](install-rack.md).

The editor starts `rack lsp`, the language server, which runs [`rack check`](everyday-work.md#check-an-edit) for you. So the
marks are what `rack check` prints, no more and no less, and they are the same in every editor.

## Visual Studio Code

Install [Rattle Language Server by RattleRack](https://marketplace.visualstudio.com/items?itemName=BahramJoharshamshiri.rattlerack)
from the Marketplace. It is independent, and not affiliated with Rattle's authors. Search for it by that name in the Extensions view, or run

```sh
code --install-extension BahramJoharshamshiri.rattlerack
```

An editor without that Marketplace, such as VSCodium, takes the extension as [a file that you make](#make-the-extension-from-source).

Then open the project's folder, and trust it when VS Code asks: a check compiles the project, so a folder that you have not
trusted gets colors only, and [its build script](write-a-build-script.md) does not run.

A panel beside the code shows [the goals of the function at the cursor](#work-on-the-goals-of-a-function). If you do not see it, run
**RattleRack: Focus on Goals View** from the Command Palette.

Where rack is missing, the panel says so. On a Mac with Homebrew, and on Ubuntu 24.04, Debian 12 and Debian 13, its button **Install rack** opens a
terminal with [the commands that install it](install-rack.md) typed in, `rack setup` among them. Nothing runs until you press Enter there, and `sudo` may ask for
your password. The extension starts rack once the commands have ended, without a restart. On another system the panel leads to the install page.

The extension starts the `rack` on your `PATH`, or else the one that `rack setup` installed, or else Homebrew's in `/opt/homebrew/bin`. To have it
start another, give its path in the setting `rack.path`.

### Make the extension from source

The extension is one file, `rack.vsix`, which you can make from rack's public source. That takes Git and
[Node.js](https://nodejs.org) 24.5 or later:

```sh
git clone https://github.com/rattlerack/rack
cd rack/editors/vscode
npm ci
npm run package
```

This writes `rack.vsix` in that folder. To install it, choose **Install from VSIX…** in the menu of the Extensions view, or run
`code --install-extension rack.vsix`.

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
  goal to read it whole: when the prover can tell that it is false, it gives values that break it.
  [Check an edit](everyday-work.md#check-an-edit) says how to read one.
- **What has no line**, such as a limit that stopped the check, is on the first line of `rack.toml`.
- **"not checked"**, on the first line of every open file, says that rack could not check the project, and what to do. It
  goes by itself once that is done, in a terminal too: after `rack lock`, say. In a [workspace](use-a-workspace.md) a
  check ends at the first member with errors, so the files of the members after it say so until those are mended.

A file is checked as it is on disk, so marks change when you save. While you edit, the marks of the last check stay. The
first check with a toolchain, or with a new `rack.lock`, takes a minute or so on Linux. On a Mac the first with a toolchain takes about eleven minutes, and the
first with a new `rack.lock` four to five. The editor shows how far it is.

The server never uses the network. If the toolchain is not installed, it says so and downloads nothing: run
`rack fetch` in the project's folder.

## Work on the goals of a function

Put the cursor in a function. The panel shows its open goals, and follows the cursor and each check:

![VS Code with a function named above, whose code takes 1 too much. Beside the code the goals panel says that there is 1 open goal: that the result is value - low. Below it are why it is open, with values that break it, what is known there, folded, and a button that starts its proof.](goal-panel.png)

- **The goal** comes first, then why it is open. When the prover can tell that it is false, that gives values that break it: mend the code or the contract.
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

A type is shown wherever it is written: in a parameter, a result, a field or a `let`, also behind `&` and `&mut` and inside another, as in `Option<Tooth>`.
A type that Rattle itself has, such as `u8`, has no declaration to show.

This works for the items of your project, of the cans in `rack.lock`, and of Rattle's own library. It needs no check and reads the text as
you type it, so also a file that is not saved or whose code is not complete.

The source alone does not settle which item each of these means. [The types](#see-the-type-of-what-is-at-the-cursor) tell the first two:

- **A method or a field** after a `.`: that depends on the type of what is before it. `Type::name` is shown.
- **A local, a parameter or a generic parameter**, and a function whose name one of them may have.
- **Two items of one name**, such as two under different `#[cfg(…)]`, or `assert!`, of which the library has two.
- **What a macro may write**, and names inside a macro's call, except in the library's own such as `format!`.
- **Names inside `requires` and `ensures`.**

### See the type of what is at the cursor

Point at a method, a field, a local, a `let` without a type or any other expression in the body of a function. The editor shows its type, and
of a method its declaration too. **Go to Definition** opens the method, the field, or the place where the local is declared. This works on the
text as you type it, with an error elsewhere in the file too.

It needs two things:

- **A toolchain with `bin/rattle-names`.** Toolchain 0.3.58 and those before it have none, and neither has a Mac's: there the source alone answers, and the log of the language
  server says so once.
- **A check of the project**, since you last changed `rack.lock` or the toolchain. The editor starts one when you open a file; the types come once
  it has ended. Until then the editor says of a name that they are on their way: point at it again after the check.

An error in a declaration, such as a missing brace, can keep the declarations of the crate from being read. What is shown then rests on
those from before it, and says so: *From before the error in …*. What the types cannot tell is not shown:

- the type of a function that returns `impl Trait`, or one with a length that is computed
- anything in a crate where a macro writes a `mod name;`
- anything in a `build.rt`, which is a crate of its own; what it writes for your crate is known once a check has run it
- anything in a crate that includes a file of more than 4 MiB
- where a method or a function is declared that a macro writes, such as those of the numbers

The program that finds the types is not proved, and neither a check nor a build reads what it says.

### When nothing is shown

If types or [names to choose from](#choose-a-name-as-you-type) are missing, look in the log of the editor's language server: it says why, once. After the program has ended too often on a text, it is left alone until you save a
file.

If the log says that *this toolchain's quick check is not one rack knows: nothing was prepared at …*, rack is older than the project's toolchain: checks go on,
and only types and the names after a dot are missing. [Update rack](install-rack.md#update-and-remove), and start the editor again.

If the names of a can show nothing, run `rack fetch` in the project's folder: the server downloads nothing. A can's file opens read-only.

## Choose a name as you type

In a `.rt` or `.rs` file the editor offers the names that fit where you are typing, each with its signature:

- **after `x.`** the fields and methods that the value has, also those that come through a trait or a `Deref`
- **after `path::`** what is in the module, or what the type has
- **where a name begins** the locals, functions, types, modules and macros that can stand there

The best come first. VS Code shows the list as you type, and Ctrl+Space asks for it; in Neovim, Ctrl-X Ctrl-O does. Look at one entry to read its contract
and its documentation. Choosing one writes the name and nothing else: a `use` line that it needs is yours to write.

It works on the text as you type it, not saved and with errors elsewhere in the file too. In a crate of 750 lines, 95 of 100 lists are there within 100 ms;
a crate of many thousand lines takes longer.
At most 200 names are offered: type another letter for those that are not among them. The letters need not be next to each other: `gfm` finds
`get_first_mut`.

Some entries say more:

- **`needs mut`**: the method changes the value, and its variable is declared without `mut`. Declare it with `let mut`. These come last.
- **`from before the error in …`**: a declaration in the crate cannot be read, so what is offered rests on the declarations from before it.

In the body of a function this needs what [the types](#see-the-type-of-what-is-at-the-cursor) need: a toolchain with `bin/rattle-names`, and a check of the project.
Without them, and everywhere outside a body, the editor offers what the source alone settles. That is less: nothing after a `.`, no locals, and no name
that is under a `#[cfg(…)]` or that a macro may write.

These are not offered:

- a trait's method, where the trait is not imported
- keywords, and names inside `requires`, `ensures`, attributes and AnTT
- the names that a macro writes, and anything in a body where a macro may write an item
- a macro that is declared inside a function, and one that a module brings by `#[macro_use]`
- the length of an array, and a constant in a pattern
- what fits a value of which nothing is known yet, as after `let x = Default::default();`
- sometimes, what fits in a line that breaks off in the middle of a pattern or of a macro's arguments

One thing is offered although the compiler refuses it: a variable whose value was moved away before.

## Specs and proofs

In `.antt` files, hover, go to definition and formatting come from the AnTT of the project's own toolchain, which rack
runs in its [sandbox](../reference/cli.md#confinement).

AnTT cannot read what the compiler writes, such as `Rattle.NAME.crate.given`, which most hand-written loop invariants
import. Such an import has a note on it. The names of the other imports have hover and definition, and the proof that rests
on that one has none. `rack check` reads it all: its errors and goals are complete.
