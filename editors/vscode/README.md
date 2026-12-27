# RattleRack for Visual Studio Code

Errors and unproved goals of [Rattle](https://github.com/rattlerack/rattle) projects on their lines, each time you save a
file, and colors for Rattle (`.rt`), AnTT (`.antt`) and `rack.toml`.

- **Errors and goals**: what [`rack check`](https://rattlerack.com) finds is marked where it is. Point at an unproved goal
  to read it, with values that break it when it is false.
- **The goals at the cursor**: a panel beside the code shows the open goals of the function you are in, what is known there and the values
  that break them, and starts a proof that is missing in `proofs/`.
- **From a function to its proofs**: Go to Implementations; and Go to Declaration from a proof to its function.
- **What a name leads to**: point at a name in a `.rt` file to see its declaration with its contract, and its documentation; Go to Definition
  opens it, in the project, its cans or Rattle's library. With a toolchain that has `bin/rattle-names`, methods, fields, locals and other
  expressions show their types too.
- **Names as you type**: the fields, methods, functions, types and macros that fit at the cursor, each with its signature.
- **Specs and proofs**: hover, Go to Definition and Format Document in `.antt` files, by the AnTT of the project's own
  toolchain.
- **Not checked is not right**: when rack cannot check a project, for a stale `rack.lock` say, every open file says so,
  and what to do.

It needs [rack](https://rattlerack.com), which it finds on `PATH` or where `rack setup` puts it; the setting `rack.path`
names another. A folder that you have not trusted gets colors only, because a check compiles the project.

> RattleRack is independent, community-operated tooling, not affiliated with or endorsed by Rattle's authors. Rattle is
> experimental research software: a passing check is not a build's verdict, nor a guarantee for production.
