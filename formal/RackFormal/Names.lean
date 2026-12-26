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

/-- The same of what is under a condition. -/
def ifThere (f : Finds) : Finds :=
  match f with
  | .sure a => .maybe a
  | f => f

/-- What an import brings for its name, whose path leads to `f` among the names
of one kind: types, values or macros. `elsewhere` says that it leads to an item
of another kind, and `waits` that the path was not followed to its end, since
that came back to a question which is still open. An import brings something, so
one that leads nowhere, as into a crate whose source is not there, may bring
any item. -/
def imported (f : Finds) (elsewhere waits : Bool) : Finds :=
  match f with
  | .nothing => if elsewhere || waits then .nothing else .unclear
  | f => f

/-- What a `use …::*` brings for a name. `source` is where its path leads, and
`inside` what that place has for the name. One whose path leads nowhere may
bring any item, unless that `waits`. -/
def brought (source : Finds) (waits : Bool) (inside : Finds) : Finds :=
  match source with
  | .nothing => if waits then .nothing else .unclear
  | .unclear => .unclear
  | .sure _ => inside
  | .maybe _ => ifThere inside

/-- The item that is shown. -/
def told (f : Finds) : Option Nat :=
  match f with
  | .sure a => some a
  | .maybe a => some a
  | .nothing => none
  | .unclear => none

/-- Whether a place has something for a name, whichever item that is: enough to
offer the name. The library has two macros of some names, and which one a crate
sees does not change that it sees one. -/
inductive There where
  | no
  | perhaps
  | surely
  deriving DecidableEq, Repr

/-- What is known of that by what is known of the item. -/
def there (f : Finds) : There :=
  match f with
  | .nothing => .no
  | .sure _ => .surely
  | .maybe _ => .perhaps
  | .unclear => .perhaps

/-- The same of two places together, where the name of one hides the other's. -/
def eitherThere (near far : There) : There :=
  match near, far with
  | .surely, _ => .surely
  | _, .surely => .surely
  | .no, .no => .no
  | _, _ => .perhaps

end Rack.Names
