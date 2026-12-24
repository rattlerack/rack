/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack check's decisions (specification sections 7.6 and 8.2, F21): which of
the four parts that it keeps between runs a check uses as they are, and which
it makes first; and what it says after its trials. rack's crates/project
follows these definitions; a defect is fixed here first.

The parts are the standard library's, one for each toolchain, which every project
shares; the project's own; and the caches of the project's last two trials. Reading the
facts, making a part, running a trial and reading its answer are outside the
model.

A check has two trials: one of the crate with its tests, and one of the crate
as it ships. The first proves nothing at all of a crate that has no tests, and
the second nothing of the tests, so neither speaks for the other.
-/
namespace Rack.Check

/-- What rack finds of a part. -/
structure PartFacts where
  /-- Something is at the part's place. -/
  present : Bool
  /-- It has the record that is written last, once all else is there. -/
  sealed : Bool
  /-- The record names what this check needs: the toolchain, and for the project's
  parts the lock and the generated files too. -/
  fits : Bool
  /-- Every file is as the record says. -/
  intact : Bool
  deriving DecidableEq, Repr

/-- Why what is there cannot be used. -/
inductive Reason where
  | unfinished
  | outdated
  | damaged
  deriving DecidableEq, Repr

/-- What a check does about a part. -/
inductive PartAction where
  /-- Use it as it is. -/
  | use
  /-- Make it: there is none. -/
  | make
  /-- Put a new one in its place, and say so and why. -/
  | remake (why : Reason)
  deriving DecidableEq, Repr

def decidePart (f : PartFacts) : PartAction :=
  if !f.present then .make
  else if !f.sealed then .remake .unfinished
  else if !f.fits then .remake .outdated
  else if !f.intact then .remake .damaged
  else .use

/-- What a check finds of its four parts: `tests` and `shipped` are the caches
of its trials with the crate's tests and of the crate as it ships. -/
structure Facts where
  shared : PartFacts
  project : PartFacts
  tests : PartFacts
  shipped : PartFacts
  deriving DecidableEq, Repr

/-- What a check does before its trials. To make a cache is to start its trial
with none. -/
structure Plan where
  shared : PartAction
  project : PartAction
  tests : PartAction
  shipped : PartAction
  deriving DecidableEq, Repr

/-- Each part is decided by itself: one that cannot be used costs no other. -/
def decide (f : Facts) : Plan :=
  { shared := decidePart f.shared, project := decidePart f.project,
    tests := decidePart f.tests, shipped := decidePart f.shipped }

/-- What a trial answered. -/
inductive Answer where
  /-- It checked every function asked for, and no goal is open. -/
  | passed
  /-- The crate has no tests, so the trial with them checked nothing. -/
  | noTests
  /-- No function has the name asked for. -/
  | noName
  | doesNotCompile
  | doesNotProve
  /-- It ended well, and said nothing that rack knows. -/
  | unclear
  /-- It did not run. -/
  | notRun
  deriving DecidableEq, Repr

/-- The two trials, and so whose report a refusal gives. -/
inductive Of where
  | withTests
  | shipped
  deriving DecidableEq, Repr

/-- What a check says. -/
inductive Said where
  | noOpenGoals
  | noSuchName
  | doesNotCompile (of : Of)
  | doesNotProve (of : Of)
  /-- rack cannot tell that every function asked for was checked. -/
  | cannotTell
  deriving DecidableEq, Repr

/-- Whether the crate as it ships is tried after the trial with its tests. A
failed trial with the tests has the report to give, so nothing follows it. -/
def goesOn : Answer → Bool
  | .passed | .noTests | .noName => true
  | _ => false

/-- What a check says of the answers of its trials, `tests` with the crate's
tests and `shipped` of the crate as it ships. -/
def say (tests shipped : Answer) : Said :=
  match tests, shipped with
  | .doesNotCompile, _ => .doesNotCompile .withTests
  | .doesNotProve, _ => .doesNotProve .withTests
  | .unclear, _ | .notRun, _ => .cannotTell
  | _, .doesNotCompile => .doesNotCompile .shipped
  | _, .doesNotProve => .doesNotProve .shipped
  | _, .passed => .noOpenGoals
  -- A name that only the tests have.
  | .passed, .noName => .noOpenGoals
  | _, .noName => .noSuchName
  | _, _ => .cannotTell

end Rack.Check
