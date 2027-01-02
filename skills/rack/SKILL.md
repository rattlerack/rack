---
name: rack
description: Check, build, test and run a Rattle project with rack, read a failed proof as data, and change its dependencies. Use in a folder with a rack.toml or rack-workspace.toml, and for rack's errors.
license: Apache-2.0 (LICENSE and NOTICE, beside this file)
metadata:
  toolchain: "{{toolchain}}"
---

# Working in a project of rack

rack is the package manager and build tool of this project, which uses Rattle toolchain {{toolchain}}. This page has its commands. For Rattle code, contracts and proofs, use the `rattle` skill, and for AnTT's syntax and tactics the `antt` skill.

## The files

| Path | What it holds |
|---|---|
| `rack.toml` | The project's name, kind (`bin` or `lib`), version, toolchain and dependencies |
| `src/`, `specs/`, `proofs/`, `lemmas/` | The code with its contracts, what the contracts say, their proofs, and lemmas for other crates |
| `build.rt` | A build script, if the project has one. rack compiles it and runs it before the crate, outside the sandbox, with the person's rights and the network. Only some toolchains can run one: `rack lock` says so. |
| `rack.lock`, `MODULE.bazel`, `BUILD.bazel` | Written by `rack lock`. Never edit them. Commit them with `rack.toml`. |
| `rack-workspace.toml` | In a folder above, if several projects share one lock. `rack.lock` is then beside it. |

All of these are committed. What rack makes, such as programs and logs, is in its cache and never in the project: `rack path` prints where.

rack is the only way to build here. It runs the compiler and the proof checker in a sandbox of its own, so don't call them yourself. No proof covers what a build script does, nor the C that a program calls: a contract on an `extern` function is taken on trust, so say so when a proof rests on one. `rack verify` lists them.

## The loop

Run every command in the project's folder.

1. A project with no `rack.lock` needs `rack lock` first.
2. After each edit: `rack --json --progress none check`, or `rack --json --progress none check PREFIX` for the functions whose names start with PREFIX, and what they use. It checks types, contracts and proofs, the tests' too.
3. When nothing is open: `rack test`, or `rack test NAME` for the tests whose names contain NAME. It proves the project, then runs the tests. If nothing has changed since they passed, it says when that was and runs nothing: `--again` runs them, for one that fails now and then.
4. Before you say that something is proved: `rack build` and `rack test`, with no NAME. A pass of `rack check` is no proof of the project, and its answer says so: `"proofsChecked":false`. When `rack build` says that too, its `notProved` names the cans whose proofs were no part of it, since nobody has published them for this platform or toolchain (`checkedWith` says which other toolchain a can was checked with, which is no fault): the project's own code is proved, and the program as a whole is not (`"verdict":false`). Say so, with their names. `rack verify` proves them here, and the next `rack build` then proves the whole; it can take hours, so ask before you start it. In a workspace, a command for one member proves and runs no test of the members below it, which `testsNotProved` names: `rack test --all` has them all.

`rack verify` proves everything again from scratch, taking no result that was kept, and keeps what it proved for later builds. It is for a release, or for cans without published proofs, not for each edit.

## Read a failure

With `--json`, the last line of stdout is the answer: `{"type":"result","ok":true,"result":{..}}` or `{"type":"result","ok":false,"error":{"code":..,"message":..,"details":{..}}}`. For a proof that fails, `error.details.failures` has an entry for each function, with `file`, `line`, `message` and its `goals`:

| Field of a goal | What it says |
|---|---|
| `name` | Which goal it is, such as `returns`. An answer to it in `proofs/` is named after the function and the goal, as `clamp-returns`. |
| `line` | The line of the code that has to meet it |
| `statement`, `names` | What has to hold, and what its names stand for |
| `why` | Why it is open, with values that break it when the prover can tell that it is false. Left out when the prover says nothing. |
| `known` | The facts there that the goals before it did not have. With theirs, it is all that is known. |
| `start` | Text to start its proof from, for `proofs/Lib.antt` |
| `text` | The same for a person, cut at 20 lines |

If an entry has a `note`, do what that says first: rack knows the cause, and it is what the crate is given and not its code, such as a library of the toolchain or a line of `rack.toml`.

Read `why` first. Values that can happen mean that the code or the contract is wrong, so mend that. Values that can't happen mean that a fact is missing: an invariant, a callee's `ensures` or a lemma. If it shows no values, the goal may still be false; if it is true, the tactic may only need a lemma.

An answer that cites goals needs these two lines on top of `proofs/Lib.antt`, above the imports. A new project's file lacks them.

```antt
from RattleGenerated.Prelude use ThisTarget
mod proofs ⦃this_target : ThisTarget⦄ where
```

`error.details.log` names the file with all that the compiler wrote.

## Other commands

| To | Run |
|---|---|
| Run the program, which is not confined | `rack run -- ARGUMENTS` |
| Find what makes the program slow, on Linux | `rack trace -- ARGUMENTS`: read `The longest chain` and `Zones` in its report |
| Get the program's file | `rack build` prints its path, and `rack path` prints it again |
| Find the last failure's log | `rack path log` |
| Read the library's sources, with their contracts | search below `TOOLCHAIN/rattle/library/`, where `rack path toolchain` prints `TOOLCHAIN` |
| Find a verified library, a can | `rack search WORDS`, `rack info NAME` |
| Use one | `rack add NAME@VERSION`, then `rack lock` |
| Use one in the tests alone | `rack add --test NAME@VERSION`, then `rack lock`; the crate itself cannot name it |
| See what the cans of the project offer | `rack doc`, which prints the path of the first page |
| Compute a constant with another crate's code | `const-eval = true` in `rack.toml`, above `[dependencies]`, then `rack lock` |
| Prove a large crate that runs out of memory | `large = true` in `rack.toml`, above `[dependencies]`, then `rack lock` |
| Bring a C library that other crates may use | `links = "z"` in `rack.toml`, above `[dependencies]`, with a `build.rt`: no two crates of a graph may bring the same one |
| Install a program that is published as a can | `rack install NAME`; `rack install --list` shows those there are |
| Make a project | `rack init NAME --kind bin` or `--kind lib` |
| Learn a command's arguments, flags and result | `rack --json COMMAND --help` |

## When a command is refused

| Code | Do |
|---|---|
| `STALE_LOCK` | Run `rack lock`. It is needed after a change of `rack.toml`, and after the first test is written or the last one removed. |
| `STALE_LOCK`, and a generated file was edited by hand | Put what you wanted into `rack.toml`, then run `rack lock --regenerate`, which keeps a copy of the edit |
| `PROOF_FAILED`, `BUILD_FAILED`, `TEST_FAILED` | Read `error.details.failures` |
| `UNFINISHED` | Something ended it before it had an answer, which says nothing of the code or its proofs: change neither. The message names what. Free memory, or room on the disk where it says that this is full, and run it again. |
| `INVALID_MANIFEST`, `INVALID_ARGUMENT` | The message names the field or the flag |
| `UNSUPPORTED_HOST` | rack can't make its sandbox. If your tool runs commands in a sandbox too, ask the person to let `rack` run outside it. |
| `NETWORK` | `rack lock`, `rack add` and a first `rack fetch` need the network. After that, `rack --offline check` and `rack --offline build` need none. |
| `LOCKED` | Another rack works in the project, perhaps an editor's. Wait, and run it again. |

If a claim can't be proved, say which goal is open and why. Don't weaken a contract, or take a claim or a test away, to get a pass.
