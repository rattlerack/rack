---
title: Read a Rattle proof that fails
description: What to do when Rattle says that a function has goals its tactic doesn't prove. Tell wrong code from a missing requires, invariant or lemma, and mend each.
order: 4
---

`rack check` refuses a function with "has goals that its tactic doesn't prove". This guide finds out which of four things is missing, and mends it. It assumes
[rack](install-rack.md) and a project that you are working on. [Check an edit](everyday-work.md#check-an-edit) says what each part of the message is.

## Ask first whether the goal is true

Look for numbers below the goal: when the prover can tell that it is false, rack gives values that break it.

- **The values can happen**: the code or the contract is wrong. Go to the first two cases.
- **The values cannot happen**, in a function with a loop: the loop's invariant does not say enough. Go to the third.
- **The goal is true for a reason that takes an argument**, such as one about lists of every length: it needs a lemma. Go to the fourth.
- **There are no values**: the goal may be true or false, since the prover does not decide every goal. Work a few inputs through the code by hand, the smallest and the
  largest among them. If one breaks the goal, go to the first two cases; if none does, to the third for a loop, and else to the fourth.

To see one function's goals alone, name it: `rack check step_up`.

## The code does not do what the contract says

```text
error: `above` has goals that its tactic doesn't prove
  --> src/lib.rt:5:1
  not proved when `above` returns at line 8: result ≡ value - low
    …
    -- … `known.args.value` = `1`, `known.args.low` = `0`, `known.if-value-low.value` = `0`, …
```

For `value` 1 and `low` 0 the function gives 0, and the contract asks for 1. Work the values through the code at that line, and mend whichever of the two is wrong.

## An operation needs something of its arguments

```rattle
/// The number that lies `step` above `low`.
#[total]
pub fn step_up(low: u8, step: u8) -> u8
    ensures { result ≡ low + step }
{
    low + step
}
```

```text
error: `step_up` has goals that its tactic doesn't prove
  --> src/lib.rt:5:1
  not proved at line 8: (args.low + args.step) < (2 ^ 8)
    goal overflow_add-result
    …
    -- … at `known.args.low` = `255`, `known.args.step` = `1`
```

The sum does not fit into a `u8` for 255 and 1. The same happens with an index that may be out of bounds, or a divisor that may be 0. Choose who takes care of it:

- **The caller**, by a `requires`. The goal is then proved here, and every caller has to prove the clause:

  ```rattle
      requires { low + step ≤ 255 }
      ensures { result ≡ low + step }
  ```

- **This function**, by an `if`, or by `checked_add`, which gives an `Option`. The contract then has to say what the result is in the other case.

A caller that does not prove the clause fails in its turn, and the goal has the name of the function that it calls:

```text
error: `next` has goals that its tactic doesn't prove
  --> src/lib.rt:14:1
  not proved at line 17: low + step ≤ 255
    goal step_up-requires, where low = args.low, step = 1
```

## A loop's invariant does not say enough

After a loop, only what its invariant says is known. This is `count`, of [the program that counts lines](read-files-and-arguments.md), with no invariant:

```text
error: `count` has goals that its tactic doesn't prove
  --> src/main.rt:5:1
  not proved at line 12: (loop-x.found + 1) < (address_space target)
    goal overflow_add-found
    …
  not proved when `count` returns at line 15: result ≡ specs.count wanted items.now
    goal returns, where items = args.items, wanted = args.wanted, result = loop-x.found
  not proved when `count` returns at line 15: result ≤ length items.now
    goal returns-clause-bound, where items = args.items, result = loop-x.found
```

All three speak of `loop-x.found`, the value of `found` in the loop called `loop-x`, of which nothing is known. In `proofs/Invariants.antt`, say what holds each time
around, one part for each goal:

1. For `returns`: what is found so far, and the count of what is left, make the count of the whole.

   ```antt
   loop-x = λ now. now.found + occurrences now.wanted now.x-iterator ≡ occurrences now.wanted now.items.now;
   ```

   `rack check` no longer names that goal, and still names the other two.
2. For the other two: what is found so far is at most what has been passed, so `found += 1` fits. Join it to the first with `×`:

   ```antt
   loop-x = λ now. (now.found + occurrences now.wanted now.x-iterator ≡ occurrences now.wanted now.items.now) × (now.found + length now.x-iterator ≤ length now.items.now);
   ```

Work the same way with a loop of yours: read which value of the loop each goal needs, and say of it what is true at the start, stays true each time around, and gives
the goal at the end. [The example with a loop](../tutorials/examples.md#a-loop-with-an-invariant) has the whole file, and
[Prove a loop](prove-a-loop.md) has the invariants of a search and of a loop that builds a list.

## The goal needs a lemma

The default tactic knows arithmetic, equalities and the library's lemmas. It does no induction, so a fact about lists of every length stays open though it is true:

```text
not proved when `count_both` returns at line 23: result ≡ specs.count wanted (first.now ++ second.now)
```

State the fact as a lemma in `proofs/Lib.antt`, prove it, and add it to the tactic. [A proof by hand](../tutorials/examples.md#a-proof-by-hand) does so for this goal.
Look first whether the library has it: [the table of goals that stay open](../reference/rattle-errors.md#goals-that-stay-open) names the usual ones.

## If you are still stuck

- The file that `log:` names has everything that is known at each goal, and the lines to start a proof from.
- In [your editor](use-an-editor.md#work-on-the-goals-of-a-function), a panel shows the open goals of the function you are in.
- Read the contract of each function that yours calls: a caller sees that contract, and never the body behind it.
- An [AI agent](work-with-an-ai-agent.md) with rack's skills can work through goals with you. It may change the contract to get there, so read the contract again afterwards.

## Next

- [Rattle error messages and open goals](../reference/rattle-errors.md), by the words of the message
- [What a Rattle proof means](../explanation/trust-and-proofs.md), and what it does not
