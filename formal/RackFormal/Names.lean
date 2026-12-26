/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a name in a Rattle source leads to, when only the source is read: whether
rack lsp may say which item is meant. rack's crates/source follows these
definitions; a defect is fixed here first.

The compiler looks for a name from the nearest place out: the blocks around it,
its module's own items and imports, its module's `use …::*`, the other crates,
the library's prelude. rack does not expand macros, decide conditions or read
what does not parse, so of each place it knows only a part. Finding what a place
declares, and whose name it is, are outside the model.
-/
namespace Rack.Names

/-- What is known of the item that a place has for a name. Items are numbered. -/
inductive Finds where
  /-- It has none. -/
  | nothing
  /-- It has this one. -/
  | sure (item : Nat)
  /-- It has this one or none: the item is under a condition. -/
  | maybe (item : Nat)
  /-- It may have any: a macro, a local or a part that does not read may
  declare the name, or several items do. -/
  | unclear
  deriving DecidableEq, Repr

/-- Two finds of one item, or of two. -/
def either (certain : Bool) (a b : Nat) : Finds :=
  if a == b then (if certain then .sure a else .maybe a) else .unclear

/-- What a place and all the places beyond it have together: the compiler takes
the nearest. -/
def nearer (near far : Finds) : Finds :=
  match near, far with
  | .nothing, f => f
  | .sure a, _ => .sure a
  | .maybe a, .nothing => .maybe a
  | .maybe a, .sure b => either true a b
  | .maybe a, .maybe b => either false a b
  | .maybe _, .unclear => .unclear
  | .unclear, _ => .unclear

/-- What two places have together of which neither comes before the other, such as
two `use …::*` of one module: the compiler refuses a name that has two items. -/
def beside (one other : Finds) : Finds :=
  match one, other with
  | .nothing, f => f
  | f, .nothing => f
  | .sure a, .sure b => either true a b
  | .sure a, .maybe b => either true a b
  | .maybe a, .sure b => either true a b
  | .maybe a, .maybe b => either false a b
  | .unclear, _ => .unclear
  | _, .unclear => .unclear

/-- The item that is shown. -/
def told (f : Finds) : Option Nat :=
  match f with
  | .sure a => some a
  | .maybe a => some a
  | .nothing => none
  | .unclear => none

end Rack.Names
