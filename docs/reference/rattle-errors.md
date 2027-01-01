---
title: Rattle error messages and open goals
description: What the messages of the Rattle compiler and its proof checker mean, by their words, with the cause of each and what to write instead.
order: 4
---

What the Rattle compiler and AnTT, its proof checker, say when code or a proof is refused, by the words of the message. An **open goal** is a
fact that a contract or an operation needs, and that the default tactic did not prove.
The errors of rack itself, such as `STALE_LOCK`, are in [Fix Rattle build, proof and install errors](../how-to/troubleshoot.md).

`rack check` prints each message with its file and line, and each open goal with what is known there.
[Read a proof that fails](../how-to/read-a-failing-proof.md) says how to find what is missing.

## Before you write a proof

Ask first whether the goal is true. When it is false, rack often prints values that break it: mend the code or the contract. Impossible values
mean that a fact is missing, most often from a loop's invariant.

## Goals that stay open

| What is open | Why | What to do |
|---|---|---|
| `loop-…-preserved` and `returns`, in a function with a loop | A loop keeps only what its invariant says | Give the loop [an invariant](../tutorials/examples.md#a-loop-with-an-invariant) in `proofs/Invariants.antt` that leads to the `ensures` |
| `returns`, after two pushes to a `Vec` or a loop over `drop i xs` | The default tactic knows lengths and arithmetic, and not the laws of `++` and `drop` | Add the laws, imported by `from std.List use append-nil, append_assoc`: `pub ruleset default_tactic = (auto, append-nil, append_assoc)` |
| `result ≡ specs.f a`, which is plainly true | A `pub f` in `specs/` is closed to proofs outside its file | Write `abbrev pub f` |
| A goal about `get_or`, or about `==` on slices | The lemmas for these are in a larger set | `pub from Rattle.core.specs.Lemmas.Auto use with_elements as default_tactic` |
| `1 << k ≡ 2 ^ k` | The same | Use `with_powers` in place of `with_elements` |
| A goal in a caller, that rests on what another function did | A caller sees a function's contract and never its body | Say it in that function's `ensures` |
| `invariant_of-self`, after a loop that sets a field | The loop's invariant does not repeat the type's | Restate the type's invariant in the loop's |
| `assert_eq!abort-…-allowed`, in a test | Tests are proved too, and take the crate's `#![total]` | Mark the test `#[partial]` |

### An open goal with a constant that has no value

The goal rests on a constant such as `const FIXED: Option<u8> = Some(3 + 4);`, and what is known there has `FIXED : { result : …`, with its type's range and no value. Rattle works out
such a value, one that takes a computation and holds a tuple or another crate's type, only for a crate with `const-eval = true` in its `rack.toml`, and says nothing where it does not.
rack then names the constant in a hint. The setting has to be in the crate that declares the constant, and for a can only its author can add it.

## Messages of the compiler

### "nothing named … is in scope", "no macro named … is in scope"

The name is misspelled, or is that of a crate that this one is not given. For a crate of Rattle's library, such as `alloc`, rack says so above the message: run `rack lock`. For a can, add it:
`rack add NAME@VERSION`. A path such as `alloc::string` stops at `string`, since Rattle's `alloc` has less than Rust's: write `std::string`.

### "… could mean more than one thing"

Two things that are in scope have the name, such as a module of yours called `heap`, brought by `use super::*;`, and Rattle's library `heap`. Write `self::heap` or `crate::heap` for yours.

### "the build gives no variable of this name, as with --env"

`env!` names a variable that nothing sets. rack gives a crate those in [`[crate-env]`](cli.md#how-a-crate-is-compiled) of its `rack.toml`, and those that its [build script](cli.md#build-scripts) prints as `cargo::rustc-env=NAME=VALUE`. It gives none of Cargo's by itself.

### "a value that can't be dropped is lost here"

A value went out of scope and its type does not implement `Drop`. In Rattle that is an error, unlike in [Rust](../explanation/rattle-for-rust-programmers.md#other-differences).
Add `#[derive(Drop)]` to your type, or ask for it where the type is a parameter: `T: Drop`, `Box<dyn S + Drop>`, `impl Fn(u8) -> u8 + Drop`.

### "mark the function #[unconfined]"

`println!` and other output need `#[unconfined]` on the function. Such a `main` can have no `ensures` and cannot be `#[total]`, and the
compiler then says "an unconfined main may exit with any status, so it can't promise anything". Put the contract on a function that `main` calls.

### "an impl's method takes its ghost, requires and ensures clauses from its trait"

The contract of a trait's method is written in the trait, and an `impl` cannot add to it. Move the clause there.

### "this impl owes PartialEq's laws"

A `PartialEq` that you write by hand has to be proved lawful. Derive it where you can: `#[derive(PartialEq)]`.

### "no proof can be generated yet for a function whose proof exceeds antt's step or memory limit"

The function is too large, such as a `match` of some two hundred arms. Split it, or end each arm with `return`.

### "the codegen interfaces don't describe …"

A constant uses another crate's code, and rack says above the message what to do. Set `const-eval` in `rack.toml`:
[Use another crate in a constant](../how-to/everyday-work.md#use-another-crate-in-a-constant).

## Messages about contracts and specifications

### "a tuple is checked against ℕ", "expected an expression, found )"

A contract is AnTT and not Rust. Functions take their arguments without parentheses or commas: `max a b` in place of `max(a, b)`, and `length xs.now` in place of
`xs.len()`.

### "expected type ℕ, but this has type ℤ"

Signed and unsigned numbers are different types in a contract. For an `i32`, write `x <ℤ pos 100` and `x +ℤ pos 1`.

### "expected type Bool, but this has type Type 0", or the reverse

A `Bool` is a value and a contract states a fact. Write `result ≡ true`, or `result ≡ ltb a 3` for a function that returns whether `a < 3`.

### "computed as far as they go, the two types are List … and …RefValue…"

A parameter behind `&` was used without `.now`. Write `length xs.now`. For a `&mut`, `xs.old` is the value before the call and `xs.new` after it.

### "module Rattle.….specs has no … that can be named from here"

The name is not public where contracts look. Define it in `specs/Lib.antt` with `abbrev pub`, or bring it there: `pub from Sizes use *`.

### "module … not found: … is no child of the module that writes it"

The import starts with a name that the file cannot see. For `Rattle.arena`, `Rattle.bump` or `Rattle.process`, the crate is not given that library: run `rack lock`. For another library of AnTT, such as
`mathlib`, copy the files that you need into `proofs/`: rack gives none beside Rattle's.

## Messages about proofs

### "omega: the goal does not follow from what it read"

`omega` proves arithmetic from the facts it is given, and one is missing or the goal is false. Try `grind_qf`, which uses equalities too, or give `omega` the
fact as an argument.

### "grind found no proof"

`grind` does no induction. State the fact about your specification as a lemma, prove it by cases with a call of itself, and give it to the tactic:
[a proof by hand](../tutorials/examples.md#a-proof-by-hand) shows one. The message is the same when the code is wrong.

### "this rests on the axiom …"

A proof uses an axiom, such as the excluded middle, `Prim.Axiom.lem`, or declares one. The place is the start of the file and not the use. rack accepts no axiom: prove it without.

### "cannot be unfolded here: take it out of this unfolding"

The name came through another file. Import it from the file that defines it: `from Rattle.CRATE.specs.A use f`.

## No message, and a contract that says too little

A wrong function can pass if its contract is weak. Three ways it happens:

- **A name in a pattern binds.** `Some LIMIT ↦ ⊤` matches every `Some`. Write `result ≡ Some types.LIMIT`.
- **Subtraction stops at 0.** In a contract, `3 - 5` is 0, since the numbers are natural numbers.
- **A `requires` that nothing meets** proves anything.

Break the code on purpose, and see that `rack check` refuses it.

---

Adapted from the list of messages in [Rattle's repository](https://github.com/anthropics/rattle/tree/main/skills), copyright 2026 Anthropic PBC, under
the Apache License 2.0.
