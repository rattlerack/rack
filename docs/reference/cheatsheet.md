---
title: Rattle cheatsheet
description: Rattle's contracts, clauses, symbols, invariants and proof files on one page, with what each is written like and what it means, and the rack commands to check them.
order: 5
---

The forms that come up most, for somebody who [has written a first program](../tutorials/first-program.md). The whole language is in [Rattle's reference](https://github.com/anthropics/rattle/blob/main/rattle/docs/REFERENCE.md).

## Commands

| To | Run |
|---|---|
| Make a program, or a library | `rack init NAME --kind bin`, `rack init NAME --kind lib` |
| Add a crate, and lock what is used | `rack add CAN@VERSION`, then `rack lock` |
| Check the proofs quickly, of all functions, or of those whose names start with NAME and what they use | `rack check`, `rack check NAME` |
| Check every proof and run the tests | `rack test` |
| Build, and run | `rack build`, `rack run` |

## Contracts

A contract stands between a function's signature and its body. What is in the braces is never run.

```rattle
/// Half of `n`, which has to be even.
#[total]
pub fn half(n: u32) -> u32
    requires { n % 2 ≡ 0 }
    ensures { result * 2 ≡ n }
{
    n / 2
}
```

| Written | Means |
|---|---|
| `requires { P }` | Whoever calls the function proves `P`. |
| `ensures { Q }` | `Q` holds when the function returns. `result` is what it returns. |
| `ensures name { Q }` | The same, with a name that its goal and its fact have. |
| `#[never_panics]` | It does not panic. |
| `#[total]` | It does not panic, and it ends. |
| `#[unconfined]` | It may do any input and output, such as `println!`. |
| None of these | It has no undefined behaviour and does no input or output of its own. It may panic, or never return. |

`#![total]` or `#![never_panics]` at the top of the crate sets the default, and `#[partial]` takes a function out of `#![total]`.

## Values in a clause

| In code | In a clause |
|---|---|
| `u8` to `u64`, `usize` | `ℕ`, a number of any size, where `-` stops at 0 |
| `i8` to `i64`, `isize` | `ℤ`, with symbols of its own: `x <ℤ pos 100`, `x +ℤ pos 1` |
| `bool` | `Bool`: write `result ≡ true` |
| `Vec<T>`, `[T; N]`, a slice | `List T`, with `length xs` |
| `&str`, `String` | The list of its bytes |
| `x: &T` | `x.now` |
| `x: &mut T` | `x.old` at the call, and `x.new` when the borrow ends |
| `f(a, b)` | `f a b` |

```rattle
/// Adds one to what `n` points to.
#[total]
pub fn bump(n: &mut u32)
    requires { n.old < 100 }
    ensures { n.new ≡ n.old + 1 }
{
    *n += 1;
}
```

## Symbols

| Symbol | Means |
|---|---|
| `≡`, `≢` | is equal to, is not |
| `≤`, `≥` | at most, at least |
| `×`, `⊎` | and, or |
| `→` | implies; with a name before it, as in `(i : ℕ) → …`, for every `i` |
| `¬`, `⊤`, `⊥` | not, always true, never true |
| `λ x. …` | the function that takes `x` |
| `[]`, `x ∷ rest`, `a ++ b` | the empty list, `x` before a list, two lists joined |

Put a space on each side of a symbol that stands between two values: `a + b`, not `a+b`.

## What arithmetic and indexing ask you to prove

None of these is checked while the program runs.

| You write | You prove | To have it decided at run time |
|---|---|---|
| `a + b`, `a - b`, `a * b` | It fits the type. | `a.checked_add(b)`, `a.wrapping_add(b)` and the like |
| `a / b`, `a % b` | `b` is not 0, and the quotient fits. | `a.checked_div(b)`, `a.checked_rem(b)` |
| `xs[i]` | `i` is in bounds. | `xs.get(i)` |
| `n as u8` | The number fits. | `u8::try_from(n)` |

```rattle
/// The mean of two numbers, with a sum that cannot overflow.
#[total]
pub fn mean(a: u32, b: u32) -> u32 {
    ((a as u64 + b as u64) / 2) as u32
}

/// The element at `i`, or 0 past the end.
#[total]
pub fn or_zero(xs: &[u32], i: usize) -> u32 {
    match xs.get(i) {
        Some(&x) => x,
        None => 0,
    }
}
```

## A fact along the way

`prove!` states a fact in a body. It is proved there, later goals can use it, and it never runs.

```rattle
/// The sum of the halves of two numbers.
#[total]
pub fn halves(a: u8, b: u8) -> u8 {
    let (left, right) = (a / 2, b / 2);
    prove! { left + right < 256 };
    left + right
}
```

## A type that keeps a promise

A `ghost` field states what is true of every value. Code that makes or changes one proves it, and code that has one may use it.

```rattle
/// A share in percent.
#[derive(Drop)]
pub struct Percent {
    value: u8,
    ghost fits: { value ≤ 100 },
}
```

## Loops

A loop's invariant is in `proofs/Invariants.antt`, under `loop-` and the loop's variable. For a function `small` in a crate `sift`:

```text
abbrev pub small {𝓁} : small-given {𝓁, _}
small = record {
  loop-x = λ now. …;
}
```

| Written | Means |
|---|---|
| `now.kept` | The variable `kept`, now |
| `now.items.now` | What the reference `items` points to; in a measure, `now.items` |
| `now.x-iterator` | What `for x in …` has still to visit |
| `loop-i-measure = λ now. …` | A number that gets smaller each time, which a `while` or a `loop` in total code needs |

[Prove a loop](../how-to/prove-a-loop.md) has the whole of it.

## Files of a crate

| File | Holds |
|---|---|
| `src/` | The code and its contracts |
| `specs/Lib.antt` | Definitions that contracts name, as `specs.NAME` |
| `proofs/Invariants.antt` | The loops' invariants and measures |
| `proofs/Lib.antt` | The default tactic, and answers to the goals that it leaves |

For a goal that stays open, see [Read a proof that fails](../how-to/read-a-failing-proof.md).
