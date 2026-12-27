---
title: Rattle examples, from hello world to a proof by hand
description: Small Rattle programs to copy and run. Hello world, a function with a contract, a loop with an invariant, and a lemma proved by induction.
order: 2
---

Small Rattle programs, each a step harder to prove than the one before. Copy one into a project, run it, and change it to see what the compiler says.
You need [Rattle and rack](../how-to/install-rack.md). If you have never made a project, begin with
[the tutorial](first-program.md).

## Hello, world

Make a program, and put this in `src/main.rt` in place of what is there:

```sh
rack init hello --kind bin
cd hello
```

```rattle
//! Prints a greeting.

#[unconfined]
fn main() {
    println!("Hello, world!");
}
```

```sh
rack lock
rack run
```

It prints `Hello, world!`. `#[unconfined]` lets a function print, read files and exit. Without it a function may do none of these, so
what a function's first lines say tells you what it can do.

## A function with a contract

The program that `rack init` writes has one: `clamp`, which keeps a number between two bounds. [What is Rattle?](../explanation/what-is-rattle.md#what-a-rattle-program-looks-like)
goes through it line by line. It needs no proof of yours: the default tactic, which `proofs/Lib.antt` names, finds it.

## A loop with an invariant

This library counts how often a byte occurs. Make it with `rack init tally --kind lib`, then fill three files.

`src/lib.rt` has the code and its contract:

```rattle
//! Counts bytes, with contracts that the build proves.

/// How many of `items` are `wanted`.
#[total]
pub fn count(items: &[u8], wanted: u8) -> usize
    ensures value { result ≡ specs.count wanted items.now }
    ensures bound { result ≤ length items.now }
{
    let mut found = 0;
    for &x in items {
        if x == wanted {
            found += 1;
        }
    }
    found
}

#[test]
fn counts_what_is_wanted() {
    assert!(count(&[1, 2, 1, 3], 1) == 2);
    assert!(count(&[], 1) == 0);
}
```

`specs/Lib.antt` says what counting means, by cases: of an empty list it is 0, and of a list that begins with `x` it is 1 or 0 for `x`, and the
count of the rest.

```antt
-- What the crate's contracts say, in AnTT.

from Prim.Native.Nat use ℕ, ◌+◌
from RattleGenerated.Prelude use List, [], ◌∷◌, cond, eqb

abbrev pub count : ℕ → List ℕ → ℕ
count _ [] = 0
count wanted (x ∷ rest) = cond (eqb x wanted) 1 0 + count wanted rest
```

`proofs/Invariants.antt` says what holds each time around the loop:

```antt
from RattleGenerated.Prelude use ThisTarget
mod invariants ⦃this_target : ThisTarget⦄ where

from Rattle.tally.crate.given use count-given
from Rattle.tally.specs use count as occurrences
from RattleGenerated.Prelude use length, ◌+◌, ◌≡◌, ◌≤◌

abbrev pub count {𝓁} : count-given {𝓁, _}
count = record {
  loop-x = λ now. (now.found + occurrences now.wanted now.x-iterator ≡ occurrences now.wanted now.items.now) × (now.found + length now.x-iterator ≤ length now.items.now);
}
```

The loop is called `loop-x`, after its variable, and `now.x-iterator` is what it has still to visit. The invariant has two halves, joined by `×`, which means "and":

- What is found so far and the count of the rest make the count of the whole. When nothing is left, that is the contract `value`.
- What is found so far and the length of the rest are at most the length of the whole. So `found += 1` cannot overflow, and the contract `bound` holds.

The tactic does the rest:

```sh
rack lock
rack check
```

It says that there are no open goals. Take the second half of the invariant away, and `rack check` names what is then open.

## A proof by hand

Now count in two lists at once. Add this function to `src/lib.rt`, between `count` and its test:

```rattle
/// How many of the bytes of `first` and `second` together are `wanted`.
#[total]
pub fn count_both(first: &[u8], second: &[u8], wanted: u8) -> usize
    ensures { result ≡ specs.count wanted (first.now ++ second.now) }
{
    count(first, wanted) + count(second, wanted)
}
```

It is right, and yet `rack check` refuses it:

```text
  error: `count_both` has goals that its tactic doesn't prove
    --> src/lib.rt:20:1
    not proved when `count_both` returns at line 23: result ≡ specs.count wanted (first.now ++ second.now)
```

The contract counts in the two lists joined (`++`), and the code adds two counts. That the two are equal has to be shown for lists of every length, by
induction, and no tactic does that by itself. So state it as a lemma and prove it. Put this in `proofs/Lib.antt` in place of what is there:

```antt
-- The tactic that proves the crate's contracts, with a lemma that it needs.

from Rattle.core.specs.Lemmas.Auto use auto
from Rattle.tally.specs use count
from RattleGenerated.Prelude use List, [], ◌∷◌, ◌++◌, ◌+◌, ◌≡◌, ℕ

-- The count over two lists joined is the sum of the counts.
pub count-append : (wanted : ℕ) (xs ys : List ℕ) → count wanted (xs ++ ys) ≡ count wanted xs + count wanted ys
count-append _ [] _ = grind_qf
count-append wanted (x ∷ xs) ys = grind_qf (count-append wanted xs ys)

pub ruleset default_tactic = (auto, count-append)
```

Read the lemma as a function. Its type says what it proves, for every `wanted`, `xs` and `ys`. It has one line for each form that the first list can have:

- **Empty**, `[]`: both sides are the count of `ys`. `grind_qf`, a tactic for equalities and arithmetic, sees that.
- **One element and a rest**, `x ∷ xs`: the lemma calls itself for the rest, and `grind_qf` adds the first element to what that gives. The list gets shorter with
  each call, so this ends.

The last line adds the lemma to what the default tactic knows, and it then proves `count_both` alone. That the sum does not overflow needs nothing from
you: `bound` says that a count is at most the length of its list.

```sh
rack test
```

This builds the library with every proof checked, and runs the tests.

## Next

- [Rattle error messages and open goals](../reference/rattle-errors.md): what to do about a goal that stays open
- [Check, test and release Rattle code](../how-to/everyday-work.md)
- [Rattle crates](https://rattlerack.com/cans): libraries whose source and proofs you can read
- [The guide to Rattle](https://github.com/anthropics/rattle/blob/main/rattle/docs/GUIDE.md), by its authors
