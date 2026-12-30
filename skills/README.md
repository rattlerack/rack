# The skills that rack writes into a project

`rack skills` writes these files into a project for an AI agent, in the [Agent Skills](https://agentskills.io) format. The list of
them is `TEXTS` in `crates/project/src/skills.rs`. A text names the project's toolchain as `{{toolchain}}`, and the address of
the toolchain's sources as `{{source}}`. Where the toolchains differ in a passage, a placeholder stands for it, and each
toolchain's words are in its row of `TOOLCHAINS`.

- `rattle/` and `antt/` are adapted from Rattle's own skills, its guide and its reference. Each changed file says so and names its
  original. `LICENSE` and `NOTICE` are written beside each of the two.
- `rack/` is rack's own, about its commands.

An adapted text says nothing of building without rack. Where a passage of the original is left out for that, a line in italics
stands there. A path of Rattle's repository is one below `TOOLCHAIN/`, the folder that `rack path toolchain` prints, when the toolchain has it, and otherwise an address at
the commit that the toolchain was made from.

## A new toolchain

`TOOLCHAINS` in `crates/project/src/skills.rs` has each toolchain that the skills are written for. A test fails while the toolchain
that rack ships with is not among them. To add one:

1. Take the commit that it was made from, `sourceCommit` in its `toolchain.json`, and compare each original there with the one
   below: `git show COMMIT:PATH | sha256sum`.
2. Bring what differs into the text here. Where the toolchains that rack serves differ in it, each gets its own in its row.
3. Add its row to `TOOLCHAINS`, with the repository that it was made from, and the digests to the table.
4. Run the gate `what_the_skills_say_holds_on_the_toolchain` of `tests/e2e` with that toolchain.

## The originals

A digest that a later toolchain lacks is the same as for 0.3.58.

| Original | SHA-256 for 0.3.58, commit 3237c1496bb7566637d2bacf51c67d8c984d4e56 of anthropics/rattle |
|---|---|
| `skills/rattle/SKILL.md` | `fefc5a2eba82af943478d87fe37ad150f712209693ad46fdc0aff5a1f1d74332` |
| `skills/rattle/references/errors.md` | `b462ffd517693afb4ec3a819f95bb048961773bc5dbe5beca147cd88057a8a62` |
| `skills/rattle/references/large.md` | `601d3364261c6b4433c0880702a52632aeb485d5d03052c2782c48943948751d` |
| `skills/rattle/references/lemmas.md` | `5612c368022c039215e4acd06ec081b06b3497bf28533fb85f31e985884266cc` |
| `skills/antt/SKILL.md` | `3cad4a4e3028c15c968f03001f8e7f56872567e6e8745e8a8f4b1080ffe021ee` |
| `rattle/docs/GUIDE.md` | `65aba9960d27423a93f83d6cc9e3b211f6c6e9d5c50b6aff6aa08c4c3d519490` |
| `rattle/docs/REFERENCE.md` | `612e849fb5d5f546a192e9f1a13b76b964a4dc7116c4cd6373153925c4ae6b15` |
| `LICENSE` | `a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2` |

| Original | SHA-256 for 0.27.376, commit 20cce0d9f729082dbd15954f90fe0d75d563b800 of rattlerack/rattle |
|---|---|
| `rattle/docs/GUIDE.md` | `e231e6914382d234d82d2e249844c2df0d07b3e4f8a5e16aa196ba91f4d410a8` |
| `rattle/docs/REFERENCE.md` | `b7269ad56396fa50aef786ce51a3d93cbeed45fb32c81a792d80668a4452d08a` |

| Original | SHA-256 for 0.33.440, commit fe75f810cd328c9d0ce34ea1aae9a68f5b1003c7 of rattlerack/rattle |
|---|---|
| `rattle/docs/GUIDE.md` | `f7d20186d6f71f74eb06771eef75700d113b535c4256d8196c079fb222fd1d42` |
| `rattle/docs/REFERENCE.md` | `8af607844d3003f3f16814165363628a789d90cd20e6c4abab37edc395574a82` |
