/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is said to be proved of a can: `total`, whether a function's marks have it
proved to end and never to panic; `neverPanics`, whether they have it proved never
to panic, also where it may not end; and `decide`, whether what a person wrote of
a release may be shown. rack's crates/source follows the first two and
crates/publish the third; a defect is fixed here first.

A person writes in words what the contracts of a release's public functions
mean, and names the functions that each sentence is about. Reading the source,
and whether the words are right, are outside the model.
-/
namespace Rack.Proved

/-- Whether a function is proved to end and never to panic, by its marks:
`#[partial]`, `#[total]`, the crate's `#![total]`, and a clause of its own that
takes the place of the crate's mark, such as `total_if`. -/
def total (isPartial own crate replaced : Bool) : Bool :=
  !isPartial && (own || (crate && !replaced))

/-- Whether a function is proved never to panic, by its marks: `#[partial]`,
`#[total]`, `#[never_panics]`, the crate's `#![total]` and `#![never_panics]`, and
a clause of its own that takes the place of what the crate's marks say of panics,
such as `panics_only_if`. A clause that speaks of ending alone does not, and
`#[partial]` cancels only what `#![total]` says. -/
def neverPanics (isPartial own ownNever crate crateNever replaced : Bool) : Bool :=
  ownNever || (!isPartial && own) || (!replaced && (crateNever || (!isPartial && crate)))

/-- A public function: the name that users have for it, and whether it has a
contract on its result. -/
structure Function where
  name : String
  hasContract : Bool
  deriving DecidableEq, Repr

/-- What the source of a release says. -/
structure Facts where
  /-- The digest of the release's archive. -/
  archive : String
  functions : List Function
  /-- What the source alone does not settle, such as a macro that may write
  functions, each with its place. -/
  unsettled : List String
  deriving DecidableEq, Repr

/-- What a person wrote of a release. -/
structure Statement where
  /-- The digest of the archive that was read for it. -/
  archive : String
  /-- The functions that its sentences name. -/
  named : List String
  deriving DecidableEq, Repr

/-- Why a statement may not be shown. -/
inductive Refusal where
  /-- It was written of another archive. -/
  | otherArchive
  /-- The source has what cannot be settled. -/
  | unsettled (what : List String)
  /-- It names what is no public function of the release. -/
  | unknown (name : String)
  /-- It names a function that has no contract on its result. -/
  | noContract (name : String)
  /-- These functions have a contract on their result, and it names none of them. -/
  | unnamed (names : List String)
  deriving DecidableEq, Repr

/-- The functions with a contract on their result. -/
def contracted (f : Facts) : List String :=
  (f.functions.filter (·.hasContract)).map (·.name)

/-- Why the statement may not be shown, or none when it may. -/
def decide (f : Facts) (s : Statement) : Option Refusal :=
  if f.archive ≠ s.archive then some .otherArchive
  else if f.unsettled ≠ [] then some (.unsettled f.unsettled)
  else match s.named.filter (fun n => !(contracted f).contains n) with
    | n :: _ => if (f.functions.map (·.name)).contains n then some (.noContract n) else some (.unknown n)
    | [] => match (contracted f).filter (fun n => !s.named.contains n) with
      | [] => none
      | missing => some (.unnamed missing)

end Rack.Proved
