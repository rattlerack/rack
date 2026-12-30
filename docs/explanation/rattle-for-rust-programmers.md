---
title: Rattle for Rust programmers
description: What a Rust programmer has to know to read and write Rattle. Contracts, arithmetic without overflow checks, linear types, unsafe code, panics, and rack beside Cargo.
order: 2
---

If you know Rust, you can read most Rattle. The difference is that Rattle has you prove what Rust checks at run time or
leaves to you. [Rattle](what-is-rattle.md) is Anthropic's research language, and takes its syntax, types and standard library from Rust's.

## What is the same

Each value has one owner, who lends it to many readers with `&` or to one writer with `&mut`. There are structs, enums, pattern
matching, generics, traits, closures and `async`. Source files end in `.rt`.

## Arithmetic and indexing are proved

In Rust, `value - low` panics or wraps when it goes below 0. In Rattle it is an error to write it where that could happen:

```rattle
/// How far `value` is above `low`, or 0 below it.
#[total]
pub fn above(value: u8, low: u8) -> u8
    ensures { result ≡ value - low }
{
    if value <= low { 0 } else { value - low }
}
```

The `if` is what makes the subtraction safe, and the build proves that it does. Nothing is checked at run time. In the contract,
the numbers are natural numbers, where subtraction stops at 0.

| You write | You prove |
|---|---|
| `a + b`, `a - b`, `a * b` | That it does not overflow |
| `a / b`, `a % b` | That `b` is not 0 |
| `a[i]` | That `i` is in bounds |
| `n as u8` | That the number fits |

The compiler makes these goals and proves many of them by itself. For numbers that are meant to wrap there is `wrapping_add` and its like.

## Other differences

| | Rust | Rattle |
|---|---|---|
| A value that goes out of scope | is dropped | is an error, unless its type implements `Drop`; `#[derive(Drop)]` gives you Rust's way |
| `unsafe` | You answer for it | It is proved, like all other code |
| A panic | Unwinds, or aborts | Always aborts, and runs no destructors. `#[never_panics]` proves that there is none |
| Printing | From anywhere | Only from a function marked `#[unconfined]`, such as a `main` that calls `println!` |
| Generic code | Compiled for each type | Verified once for all types, and may be compiled once |
| Runs on | Many platforms | x86-64 Linux; with RattleRack's build, [Macs with Apple silicon](../reference/release.md#supported-platform) too |

Rattle has no procedural macros, `static mut` or `union`. [A build script](../how-to/write-a-build-script.md) is `build.rt`, and works as `build.rs` does. Its guide lists
[what is missing](https://github.com/anthropics/rattle/blob/main/rattle/docs/GUIDE.md#what-is-missing).

## Begin with the Rust you have

A module that starts with `#![dialect(Rust)]`, or a file whose name ends in `.rs`, is in Rattle's Rust dialect. There an overflow
or a bad index panics as in Rust, and you need no contracts. What is proved is that the code has no undefined behaviour: it may still panic, or give a
wrong answer. Many crates from crates.io do not build as they are, since they use parts of Rust that Rattle lacks.
[Move a Rust crate to Rattle](../how-to/move-a-rust-crate.md) takes one that does, and then proves its core.

## Cargo, and rack

Rattle comes with Bazel rules and no Cargo. [rack](package-manager.md) is a community-made package manager whose commands
will look familiar: `rack init`, `rack add`, `rack check`, `rack build`, `rack test`, `rack doc`.
[The page on it](package-manager.md#cargo-and-rack) has the two side by side.

## Next

- [Install Rattle](../how-to/install-rack.md)
- [A Rattle tutorial for your first program](../tutorials/first-program.md)
- [Check, test and release Rattle code](../how-to/everyday-work.md): with how to read a proof that fails
