---
title: Move a Rust crate to Rattle
description: Take a small crate from crates.io into a Rattle project as it is, with its tests, and then replace its core by code whose contract is proved.
order: 10
---

This guide moves [fnv](https://crates.io/crates/fnv), a small hash function, from crates.io to Rattle: first its file as it is, then its core with a contract. It assumes
[rack](install-rack.md).

## See whether the crate can move

Rattle reads Rust in [its Rust dialect](../explanation/rattle-for-rust-programmers.md#begin-with-the-rust-you-have). A crate moves most easily if it

- has no dependencies, or only such as you can replace by [cans](https://rattlerack.com/cans) or by the standard library,
- has no procedural macro, and no build script that you cannot write anew as [`build.rt`](write-a-build-script.md),
- uses no `asm!`, `core::arch`, `static mut` or `union`,
- starts no processes, or can take `Command` from [the crate `process`](../reference/cli.md#foreign-code) in the place of `std::process`.

`use alloc::vec::Vec;` and `extern crate alloc;` work as they are: `rack lock` [gives the crate the library](../reference/cli.md#rattles-libraries). In a `.rt` file, take `String`, `format!` and `Arc` from `std`, since
Rattle's `alloc` does not have them.

[What is missing](https://github.com/anthropics/rattle/blob/main/rattle/docs/GUIDE.md#what-is-missing) in Rattle has the whole list.

## Take the file as it is

```sh
rack init fnv --kind lib
cd fnv
curl -L https://static.crates.io/crates/fnv/fnv-1.0.7.crate | tar xz
rm src/lib.rt
mv fnv-1.0.7/lib.rs src/lib.rs
mv fnv-1.0.7/LICENSE-APACHE LICENSE
rm -r fnv-1.0.7
```

A file whose name ends in `.rs` is in the Rust dialect. Of a crate with several files, put each below `src/`, as Cargo has them. Keep the crate's licence, and its
authors' names where it has them.

`rack init` lets a library's functions do nothing beside giving their results. The crate's tests build lists and print, so give the module `test` leave to, in
`specs/Allows.antt`:

```text
allowances = [
  ("", no_more),
  ("test", unrestricted),
]
```

```sh
rack lock
rack test
```

rack sets none of Cargo's features, so what stands under `#[cfg(feature = "std")]` is left out: here the aliases `FnvHashMap` and `FnvHashSet`. `rack lock` warns of the first such place in a crate. To keep such an
item, take the condition off it, and off the `use` line that it needs.

The crate now has its proof: it has no undefined behaviour, and its functions do no input or output. Its tests ran as well. Nothing says yet that what it computes is right.

## Prove its core

The whole of the hash is one loop. Give it a module of its own, `src/fnv1a.rt`. As a `.rt` file it is plain Rattle, and can have a contract:

```rattle
//! The loop of the FNV-1a hash.

/// Goes on from `start` with `bytes`.
#[total]
pub fn hash_from(start: u64, bytes: &[u8]) -> u64
    ensures { result ≡ specs.fnv1a start bytes.now }
{
    let mut hash = start;
    for &x in bytes {
        hash = (hash ^ x as u64).wrapping_mul(0x100000001b3);
    }
    hash
}
```

`specs/Lib.antt` says what the hash is, one byte at a time:

```antt
-- What the crate's contracts say, in AnTT.

pub mod Allows
from RattleGenerated.Prelude use ℕ, List, [], ◌∷◌, ◌*◌, ◌%◌, ◌^◌, bit_xor

-- For each byte: mix it in, then multiply, in 64 bits.
abbrev pub fnv1a : ℕ → List ℕ → ℕ
fnv1a hash [] = hash
fnv1a hash (x ∷ rest) = fnv1a (bit_xor hash x * 1099511628211 % 2 ^ 64) rest
```

`proofs/Invariants.antt` says of the loop that what is hashed so far, continued with what is left, gives the whole:

```antt
from RattleGenerated.Prelude use ThisTarget

mod invariants ⦃this_target : ThisTarget⦄ where

from Rattle.fnv.crate.given use fnv1a-hash_from-given
from Rattle.fnv.specs use fnv1a
from RattleGenerated.Prelude use ◌≡◌

abbrev pub fnv1a-hash_from {𝓁} : fnv1a-hash_from-given {𝓁, _}
fnv1a-hash_from = record {
  loop-x = λ now. fnv1a now.hash now.x-iterator ≡ fnv1a now.start now.bytes.now;
}
```

In `src/lib.rs`, name the module below the `use` lines, and call it where the loop was:

```text
mod fnv1a;
```

```text
    fn write(&mut self, bytes: &[u8]) {
        self.0 = fnv1a::hash_from(self.0, bytes);
    }
```

```sh
rack test
```

The loop now provably computes what `specs/Lib.antt` says, for every input, and the crate's own tests still pass. [Prove a loop](prove-a-loop.md) has more on invariants.

## Go on the same way

Move one function at a time: into a `.rt` module, with a contract, while the rest stays as it was and its tests keep running. In plain Rattle an overflow or a bad index is
[something to prove](../reference/cheatsheet.md#what-arithmetic-and-indexing-ask-you-to-prove), where the dialect would panic.

To let others use the result, [publish it](publish-a-can.md).
