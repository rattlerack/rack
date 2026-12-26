# RattleRack for Visual Studio Code

Errors and unproved goals of [Rattle](https://github.com/rattlerack/rattle) projects on their lines, each time you save a
file, and colors for Rattle (`.rt`), AnTT (`.antt`) and `rack.toml`.

- **Errors and goals**: what [`rack check`](https://rattlerack.com) finds is marked where it is. Point at an unproved goal
  to read it, with values that break it when it is false.
- **Specs and proofs**: hover and Go to Definition in `.antt` files, by the AnTT of the project's own toolchain.
- **Format Document**: `.antt` files, and `.rt` files where the project's toolchain has a formatter for them, laid out as
  `rack fmt` does.
- **Not checked is not right**: when rack cannot check a project, for a stale `rack.lock` say, every open file says so,
  and what to do.

It needs [rack](https://rattlerack.com), which it finds on `PATH` or where `rack setup` puts it; the setting `rack.path`
names another. A folder that you have not trusted gets colors only, because a check compiles the project.

> RattleRack is independent tooling, not affiliated with or endorsed by Rattle's authors. Rattle is experimental research
> software: a passing check is not a build's verdict, nor a guarantee for production.
