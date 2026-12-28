---
title: What is Rattle, the programming language?
description: Rattle is Anthropic's research programming language, like Rust, in which a build proves that functions do what their contracts say. What it is, with a program to try.
order: 1
---

Rattle is a research programming language from Anthropic. It looks like Rust, and a function can state what it needs and what
it guarantees; the build checks a proof of that for every input. If a proof is missing or wrong, there is no program.

Anthropic publishes its [source and documentation](https://github.com/anthropics/rattle). This site is RattleRack's, which is
independent of Anthropic and makes `rack`, with which the program below is built and proved.

## What a Rattle program looks like

This function raises a number to a lower bound, or lowers it to an upper one:

```rattle
/// `value`, raised to `low` or lowered to `high` if it lies outside them.
#[total]
fn clamp(value: u8, low: u8, high: u8) -> u8
    requires { low ≤ high }
    ensures { result ≡ specs.clamped value low high }
{
    if value < low {
        low
    } else if high < value {
        high
    } else {
        value
    }
}
```

The code between the braces reads like Rust. The three lines that Rust does not have are its contract:

- **`requires`** is what every caller has to prove before it calls: here, that the bounds are in order.
- **`ensures`** is what holds of the result when the function returns: here, that it equals `specs.clamped value low high`.
- **`#[total]`** says that the function always ends and never panics.

`specs.clamped` is the crate's own definition of the right answer, in the file `specs/Lib.antt`:

```antt
abbrev pub clamped : ℕ → ℕ → ℕ → ℕ
clamped value low high = cond (ltb value low) low (cond (ltb high value) high value)
```

It is written in AnTT, the proof assistant that comes with Rattle. Contracts and proofs are AnTT, and never run.

## Try it

[Install Rattle](../how-to/install-rack.md) with rack, then make a project. The function above is in it:

```sh
rack init demo --kind bin
cd demo
rack lock
rack test
```

`rack test` checks every proof, then runs the program's tests. Now change `high < value` to `value < high` in `src/main.rt`, and run
`rack check`. It names the goal that is not proved any more:

```text
error: a proof does not check
  error: `clamp` has goals that its tactic doesn't prove
    --> src/main.rt:6:1
    not proved when `clamp` returns at line 16: result ≡ specs.clamped value low high
```

The first check prepares the toolchain, which takes a minute or so on Linux and about eleven minutes on a Mac. Later ones take seconds, and
about a minute on a Mac. [The tutorial](../tutorials/first-program.md) goes through the project step by step.

## What is proved

By Rattle's README, the language "enables end-to-end verification of general-purpose programs, all the way down to their
executable's bytes running on the target processor". On a Mac, RattleRack's build of Rattle
[proves less](trust-and-proofs.md#on-a-mac): the code of each function, and not the executable as a whole. A verified program has no undefined behaviour, `unsafe` code included, and
meets the contracts that its functions state. A contract that says little proves little: the proof shows that the code meets it, and
not that it is what you meant.

You still trust some things, such as the proof checker, the compiler's front end, and the model of the processor. Rattle's
[threat model](https://github.com/anthropics/rattle/blob/main/rattle/docs/THREAT_MODEL.md) lists them, and the holes that are
known.
[What a Rattle proof means](trust-and-proofs.md#what-a-proof-means) says what rack adds to that.

## Its state

[Rattle's README](https://github.com/anthropics/rattle#readme) says it in these words:

> Research preview. Not maintained and not accepting contributions.

> Rattle is not security audited, so it should not be used for deployment or verification of untrusted or malicious code.

## Learn more

- [Rattle examples](../tutorials/examples.md), from hello world to a proof by hand
- [Rattle for Rust programmers](rattle-for-rust-programmers.md): what is the same, and what differs
- [Rattle, Verus and Lean](rattle-verus-lean.md): which of them suits what
- [A package manager for Rattle](package-manager.md): how a project uses other people's crates
- [The guide to Rattle](https://github.com/anthropics/rattle/blob/main/rattle/docs/GUIDE.md), by its authors
