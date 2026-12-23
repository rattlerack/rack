/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack check's decision about the state it keeps between runs (specification
sections 7.6 and 8.2, F21): which of its three parts a check uses as they
are, and which it makes first. rack's crates/project follows these
definitions; a defect is fixed here first.

The parts are the standard library's, one for each SDK, which every project
shares; the project's own; and the cache of the project's last trial. Reading
the facts, making a part and running the trial are outside the model.
-/
namespace Rack.Check

/-- What rack finds of a part. -/
structure PartFacts where
  /-- Something is at the part's place. -/
  present : Bool
  /-- It has the record that is written last, once all else is there. -/
  sealed : Bool
  /-- The record names what this check needs: the SDK, and for the project's
  parts the lock, the generated files and the names of the proof files. -/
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

/-- What a check finds of its three parts. -/
structure Facts where
  shared : PartFacts
  project : PartFacts
  cache : PartFacts
  deriving DecidableEq, Repr

/-- What a check does before its trial. To make the cache is to start the
trial with none. -/
structure Plan where
  shared : PartAction
  project : PartAction
  cache : PartAction
  deriving DecidableEq, Repr

/-- Each part is decided by itself: one that cannot be used costs no other. -/
def decide (f : Facts) : Plan :=
  { shared := decidePart f.shared, project := decidePart f.project, cache := decidePart f.cache }

end Rack.Check
