/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Which programs a package has (specification section 7.1): `src/main.rt`, by the
package's name, and each program of `src/bin`, by the name of its file or of its
folder. rack's crates/project follows these definitions; a defect is fixed here
first.

Each program is a crate of its own, with its own specifications and proofs: those
of `src/bin/NAME/` are the program's, and those at the package's top are
`src/main.rt`'s. So a package that has some at its top and no `src/main.rt` is
refused, since nothing would ever check them. What `src/bin` holds that is no
program is refused too, where Cargo passes over it: a program that nobody builds is
one that its author believes in. How a file is named in `src/bin`, and which names
a crate may have, is outside the model.
-/
namespace Rack.Bins

/-- What `src/bin` holds under one name. -/
structure Entry where
  /-- The name of its crate: two whose crates would have one name are one entry. -/
  name : String
  /-- How many files there are that would be its root: `NAME.rt`, `NAME/main.rt` and those of Rust's names. -/
  roots : Nat
  /-- Something of this name has no root in it: a folder, whose files, such as
  specifications beside `NAME.rt`, no program has, or a file of another kind. -/
  rootless : Bool
  deriving DecidableEq, Repr

structure Package where
  name : String
  /-- It has `src/main.rt`. -/
  main : Bool
  /-- It has `specs/`, `proofs/` or `lemmas/` at its top. -/
  proves : Bool
  /-- What `src/bin` holds, each name once. -/
  bins : List Entry
  deriving DecidableEq, Repr

inductive Refusal where
  /-- There is no program. -/
  | none
  /-- The specifications and proofs at the top are no program's. -/
  | nobodys
  /-- This is in `src/bin` and has no root, or has a folder without one. -/
  | noRoot (name : String)
  /-- This has more than one root. -/
  | twoRoots (name : String)
  /-- This has the name of the package, whose program is `src/main.rt`. -/
  | packages (name : String)
  /-- Another crate of the build has this name. -/
  | taken (name : String)
  deriving DecidableEq, Repr

/-- What is wrong with one entry, where `others` are the names of the other crates of the build. -/
def wrong (p : Package) (others : List String) (e : Entry) : Option Refusal :=
  if e.roots = 0 ∨ e.rootless = true then some (.noRoot e.name)
  else if e.roots ≠ 1 then some (.twoRoots e.name)
  else if e.name = p.name then some (.packages e.name)
  else if others.contains e.name then some (.taken e.name)
  else none

/-- The programs of a package, its own first. -/
def programs (p : Package) (others : List String) : Except Refusal (List String) :=
  match p.bins.findSome? (wrong p others) with
  | some r => .error r
  | none =>
    if p.main then .ok (p.name :: p.bins.map Entry.name)
    else if p.bins.isEmpty then .error .none
    else if p.proves then .error .nobodys
    else .ok (p.bins.map Entry.name)

/-- The programs that a command is for: the one that it names, or all. `none` where there is none of that name. -/
def chosen (programs : List String) : Option String → Option (List String)
  | none => some programs
  | some name => if programs.contains name then some [name] else none

/-- The program that is run: the one named, or the only one. -/
def started (programs : List String) (asked : Option String) : Option String :=
  match chosen programs asked with
  | some [name] => some name
  | _ => none

end Rack.Bins
