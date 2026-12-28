---
title: Prove a loop in Rattle
description: Find the invariant of a loop in Rattle, for a search, a loop that builds a list and one that adds up, with the measure that a while loop needs.
order: 5
---

This guide proves loops of the three kinds that come up most. It assumes [rack](install-rack.md) and that you have seen
[a first loop with an invariant](../tutorials/examples.md#a-loop-with-an-invariant).

After a loop the prover knows what its invariant says, and nothing else. So the question for each loop is: what is true at the start, stays true each time around, and
gives the contract at the end?

## First ask whether you need one

A loop in a function that promises nothing needs no invariant, if each step is safe by itself. This one adds up, and `checked_add` leaves nothing to prove:

```text
let mut total: u64 = 0;
for &x in items {
    total = total.checked_add(x)?;
}
```

With a plain `total + x` you would have to prove that the sum fits. Choose the checked call where that is not worth a proof.

## The program

Make a project with `rack init loops --kind bin`, and put this in `src/main.rt`:

```rattle
//! A search, a loop that builds a list, and one that adds up.

ghost { from native.List use get_elem? as item_at };

/// Where `wanted` first stands in `items`, if it does.
#[total]
fn position(items: &[u32], wanted: u32) -> Option<usize>
    ensures hit { (i : ℕ) → result ≡ Some i → item_at items.now i ≡ Some wanted }
    ensures miss { result ≡ None → (i : ℕ) → item_at items.now i ≢ Some wanted }
{
    let mut i = 0;
    while i < items.len() {
        if items[i] == wanted {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The `items` that are below `limit`, in their order.
#[total]
fn small(items: &[u32], limit: u32) -> Vec<u32>
    ensures { result ≡ specs.below limit items.now }
{
    let mut kept = Vec::new();
    for &x in items {
        if x < limit {
            kept.push(x);
        }
    }
    kept
}

/// The sum of `items`, or None where it does not fit.
#[total]
fn sum(items: &[u64]) -> Option<u64> {
    let mut total: u64 = 0;
    for &x in items {
        total = total.checked_add(x)?;
    }
    Some(total)
}

#[unconfined]
fn main() {
    println!("{:?}", position(&[7, 4, 9], 9));
    println!("{:?}", small(&[7, 4, 9], 8));
    println!("{:?}", sum(&[7, 4, 9]));
}

#[test]
fn finds_keeps_and_adds() {
    assert!(position(&[7, 4, 9], 5) == None);
    assert!(small(&[], 8).is_empty());
    assert!(sum(&[u64::MAX, 1]) == None);
}
```

The `ghost` line brings in a name for the contracts alone: `item_at xs i` is `Some` of the element at `i`, or `None` past the end.

`specs/Lib.antt` says what `small` keeps:

```antt
-- What the program's contracts say, in AnTT.

from RattleGenerated.Prelude use ℕ, List, [], ◌∷◌, ◌++◌, cond, ltb

abbrev pub below : ℕ → List ℕ → List ℕ
below _ [] = []
below limit (x ∷ rest) = cond (ltb x limit) [ x ] [] ++ below limit rest
```

`proofs/Invariants.antt` has the invariants, which the next two sections explain:

```antt
from RattleGenerated.Prelude use ThisTarget

mod invariants ⦃this_target : ThisTarget⦄ where

from Rattle.loops.crate.given use position-given, small-given
from Rattle.loops.specs use below
from RattleGenerated.Prelude use ℕ, Some, length, ◌++◌, ◌-◌, ◌<◌, ◌≡◌, ◌≢◌
from native.List use get_elem?

abbrev pub position {𝓁} : position-given {𝓁, _}
position = record {
  loop-i = λ now. (j : ℕ) → j < now.i → get_elem? now.items.now j ≢ Some now.wanted;
  loop-i-measure = λ now. length now.items - now.i;
}

abbrev pub small {𝓁} : small-given {𝓁, _}
small = record {
  loop-x = λ now. now.kept ++ below now.limit now.x-iterator ≡ below now.limit now.items.now;
}
```

And `proofs/Lib.antt` tells the tactic two facts about lists, and answers the one goal that is left:

```antt
from RattleGenerated.Prelude use ThisTarget

mod proofs ⦃this_target : ThisTarget⦄ where

from Rattle.core.specs.Lemmas.Auto use auto
from Rattle.loops.crate.needs use position-returns-clause-miss-goal
from native.List use elements
from std.List use append-nil, append_assoc

pub ruleset default_tactic = (auto, append-nil, append_assoc)

pub position-returns-clause-miss {𝓁} : position-returns-clause-miss-goal {𝓁}
position-returns-clause-miss known _ i found = grind (elements, known.loop-i.invariant i)
```

```sh
rack lock
rack test
rack run
```

```text
Some(2)
[7, 4]
Some(20)
```

## A search: what has been ruled out

`position` goes on as long as it has found nothing. So what is true each time around is that nothing before `i` is the wanted number. When the loop ends, `i` is the length,
and nothing anywhere is.

The loop is called `loop-i`, after the first variable in its condition. As a `while`, it also has to be shown to end, by a **measure**: a number that gets smaller each time.
Here that is how much is left, `length now.items - now.i`. A `for` over a slice ends by itself and needs none.

In an invariant, a slice is `now.items.now`; in a measure, `now.items`.

## A loop that builds a list: done, and still to do

`small` has kept what is small in the part it has passed. `now.x-iterator` is the part that is left. What is kept, joined with what the rest will give, is the answer for the
whole:

```text
now.kept ++ below now.limit now.x-iterator ≡ below now.limit now.items.now
```

At the start nothing is kept and everything is left; at the end nothing is left, and `kept` is the answer. This form, **what is done and what the rest gives make the whole**,
fits each loop whose specification goes through a list from its front. The steps move brackets and drop an empty list at the end, which the default tactic does not do by itself:
that is what `append_assoc` and `append-nil` are for.

## When a goal is still open

[Read a proof that fails](read-a-failing-proof.md#a-loops-invariant-does-not-say-enough) shows how to see from the goals what an invariant lacks. The usual gaps:

- A bound, such as `now.i ≤ length now.items.now`, that a later step needs.
- A length that stays the same while the loop writes into a list.
- What was true before the loop and still is: it is forgotten unless the invariant says it.
