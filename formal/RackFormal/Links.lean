/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Which crate brings which C library, and what a build script is told of those below
its crate (specification sections 7.1, 8.2 and 8.3). rack's crates/project follows
these definitions; a defect is fixed here first.

A crate with a build script may say in rack.toml, by `links`, which C library is its
own to bring. `clash` finds two crates that bring the same one: a program would have
only one of the two, and nothing would say which. rack asks it of the crates of a
locked graph by what they say, and of the crates of a program by the static libraries
that their scripts had linked. `told` gives a script the words that the scripts of the
crates that its own crate uses said by `cargo::metadata`, each under the library of
the crate that said it. How a name is spelled in a variable, and that two spellings
of one variable are one library, is outside the model: a library is its spelling
there.
-/
namespace Rack.Links

/-- A crate that brings a library. -/
structure Owner where
  crate : String
  library : String
  deriving DecidableEq, Repr

/-- The first two crates that bring the same library. -/
def clash : List Owner → Option (Owner × Owner)
  | [] => none
  | o :: os =>
    match os.find? (fun p => p.library = o.library && p.crate ≠ o.crate) with
    | some p => some (o, p)
    | none => clash os

/-- What a script said for the scripts above its crate. -/
structure Word where
  key : String
  value : String
  deriving DecidableEq, Repr

/-- A crate whose script ran. -/
structure Crate where
  name : String
  /-- The library that it says is its own. -/
  links : Option String
  words : List Word
  deriving DecidableEq, Repr

/-- A word as a script above finds it. -/
structure Told where
  library : String
  word : Word
  deriving DecidableEq, Repr

/-- What the script of a crate is told that itself uses the crates named `uses`. -/
def told (cs : List Crate) (uses : List String) : List Told :=
  cs.flatMap (fun c =>
    match c.links with
    | none => []
    | some library => if uses.contains c.name then c.words.map (fun w => { library := library, word := w }) else [])

end Rack.Links
