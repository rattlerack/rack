---
title: Rattle, Verus and Lean
description: Three ways to prove that a program is right. What Rattle, Verus and Lean each are, what each proves and trusts, and which suits what you want to do.
order: 4
---

Rattle, Verus and Lean all let you prove things about programs, and they are three different kinds of tool. Rattle is a language of its own,
Verus checks Rust code, and Lean is a proof assistant that is also a functional language.

| | [Rattle](https://github.com/anthropics/rattle) | [Verus](https://github.com/verus-lang/verus) | [Lean](https://lean-lang.org) |
|---|---|---|---|
| What it is | A language like Rust, with its own compiler | A tool that verifies code written in Rust | A proof assistant and functional programming language |
| You write programs in | Rattle | A subset of Rust | Lean |
| You write specifications in | AnTT, a dependent type theory | Verus's own syntax, close to Rust's | Lean |
| Proofs are found by | Tactics such as `grind_qf`, and by hand in AnTT | An automatic solver, with hints from you | Tactics, and by hand |
| What a proof reaches | On Linux, the bytes of the executable, on a model of the processor | The Rust source; the Rust compiler is trusted | What you state in Lean; its compiler is trusted when a program runs |
| Its state | A research preview that is not maintained | Under active development | Maintained, with regular releases |

## Which suits what

- **You have Rust code, and want to verify parts of it.** Verus is made for that: the code stays Rust, and uses the Rust compiler. Rattle can read much
  ordinary Rust in [its Rust dialect](rattle-for-rust-programmers.md#begin-with-the-rust-you-have), but parts of Rust are missing.
- **You want to prove mathematics, or an algorithm apart from its implementation.** That is Lean's ground, with Mathlib, its large library.
- **You want a low-level program whose proof reaches the machine code.** That is what Rattle was made for. It is research: its authors say not to
  use it in production.
- **You want to learn how proofs of programs work.** All three have tutorials: [Rattle's](../tutorials/first-program.md) here,
  [Verus's](https://verus-lang.github.io/verus/guide/), and [Lean's](https://lean-lang.org/learn/).

They also meet. Rattle's repository has nearly all of Lean's Mathlib, translated into AnTT, and its model of the processor is in Lean as well as in AnTT.

## What each leaves you to trust

A proof is as good as the statement and the tool that checked it. In all three you have to read the specification yourself. Beyond
that you trust AnTT and Rattle's front end; Verus and its solver; or Lean's kernel.
[What a Rattle proof means](trust-and-proofs.md) goes through Rattle's part, and what rack adds to it.

## Next

- [What is Rattle?](what-is-rattle.md)
- [Install Rattle](../how-to/install-rack.md)
