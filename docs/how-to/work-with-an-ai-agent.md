---
title: Write Rattle with Claude Code, Codex or Cursor
description: Give Claude Code, Codex, Cursor or another agent the skills it needs to write and prove Rattle in your project with rack.
order: 16
---

This guide gives an AI agent what it needs to write and prove Rattle in your project: the language, its proofs and rack's commands.
It assumes [rack and its toolchain](install-rack.md).

## Write the skills

In the project's folder:

```sh
rack skills
```

For a new project, do both at once:

```sh
rack init ranges --kind lib --skills
```

This writes three skills in the [Agent Skills](https://agentskills.io) format, for the toolchain that the project uses:

| Skill | What it tells an agent |
|---|---|
| `rattle` | How to write Rattle code, contracts and proofs, with the language's guide and reference, its messages and its lemmas |
| `antt` | The syntax and tactics of AnTT, the language of specs and proofs |
| `rack` | How to check, build, test and change the project, and to read a failed proof |

rack prints the path of each file that it wrote. Commit them all, so that everyone who works on the project has them.

In a [workspace](use-a-workspace.md) the skills go to its top, once for all members.

## Start your agent

Start the agent in the project's folder, and ask for what you want. It takes up a skill by itself when the work needs it.

| Agent | Where it finds the skills |
|---|---|
| Codex, Cursor, GitHub Copilot, Gemini CLI, OpenCode | `.agents/skills/` |
| Claude Code | `.claude/skills/`, which has links to them |

An agent of another kind finds them if it reads Agent Skills in one of these folders. If yours does not, tell it to read
`.agents/skills/rack/SKILL.md` first.

If your agent runs commands in a sandbox, let it run `rack` outside that. rack makes a sandbox of its own for all that it builds, and
cannot make one inside another. A [build script](write-a-build-script.md) is the exception: rack runs a project's `build.rt`, and those of its cans, with your rights and the network. So read a
`build.rt` that an agent wrote, and what is new in `[dependencies]` and `[build-dependencies]`, before `rack` runs outside your agent's sandbox.

A proof that an agent wrote is checked like any other. Read the contracts, for they are what was proved: `rack build` says that the
code meets them, not that they say what you meant.

## Bring them up to date

Run `rack skills` again after `rack toolchain use`, and after an update of rack. It replaces what it wrote before, and leaves alone
what is right already.

The skills `rattle` and `antt` come with the project's toolchain, and `rack` with rack. An agent always reads those of the version that checks your proofs.

## Keep a change of your own

rack never writes over a file that somebody changed. When one of them is not as rack wrote it, `rack skills` changes nothing and names
the file:

- **To keep your text**, move it into a skill of another name, such as `.agents/skills/our-style/SKILL.md`. rack leaves the skills
  that are not its own as they are.
- **To have rack's**, delete the file.

Then run `rack skills` again.

What you want to tell an agent about your project goes in a skill of your own, or in the file that your agent reads for that, such as
`AGENTS.md` or `CLAUDE.md`. rack writes neither.

## Give the text on

The skills `rattle` and `antt` are adapted from those of the Rattle language, and are licensed under the Apache License 2.0. Each folder
has the licence and the notice: leave them there when you publish your project. Your own code keeps your own licence, and a can
holds none of these files.

[rack commands](../reference/cli.md#an-agents-skills) has every file and the command's result.
