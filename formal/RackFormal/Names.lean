/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack lsp's decisions about rattle-names, the program of a toolchain that knows
the types in a file as it is being typed: when what it says of a place is shown,
beside what rack reads of the names by itself, and when it is asked, started
again or left alone. crates/lsp follows these definitions; a defect is fixed
here first.

The program is not proved, and the text that it reads may be a stranger's. What
it says is about one text and rests on the headers of one. Reading names,
finding an item's text and running the program are outside the model.
-/
namespace Rack.Names

/-- What rack's own reader of names says of a place. -/
inductive Names where
  /-- It settles which item the name there means. -/
  | settled
  | nothing
  deriving DecidableEq, Repr

/-- What the program answered about the place. -/
inductive Program where
  /-- It was not asked, has ended, or knows nothing of the place. -/
  | nothing
  /-- A type, and perhaps an item. -/
  | says
  deriving DecidableEq, Repr

structure Facts where
  names : Names
  program : Program
  /-- The program is of the toolchain that rack.lock names, and was given the
  interfaces that a check prepared for this very lock. -/
  fits : Bool
  /-- The text that it answered about is the one that the editor has, and no
  other file of the crate has changed since it was given. -/
  current : Bool
  /-- The headers that the answer rests on are those of the text. If not, they
  are from before an error. -/
  headersNow : Bool
  /-- It read an item that has changed since those headers. -/
  doubt : Bool
  /-- It names the item that rack's own reader settled on, or names none. -/
  agrees : Bool
  deriving DecidableEq, Repr

/-- Whose word it is that the name means the item shown. -/
inductive Item where
  | none
  | ofNames
  | ofProgram
  deriving DecidableEq, Repr

structure Shown where
  item : Item
  /-- The program's type is shown. -/
  type : Bool
  /-- It is said that this is from before the error. -/
  saysBefore : Bool
  /-- The log gets a line: the two name different items. -/
  logs : Bool
  deriving DecidableEq, Repr

/-- Whether the program's answer may be used at all. -/
def usable (f : Facts) : Bool :=
  f.program = .says && f.fits && f.current && (f.headersNow || !f.doubt)

/-- What hover and go to definition show of a place. What the names settle
stands, and the program only adds the type. If it means another item, its type
is that one's, and is left out too. -/
def shown (f : Facts) : Shown :=
  match f.names, usable f with
  | .settled, false => ⟨.ofNames, false, false, false⟩
  | .settled, true =>
    if f.agrees then ⟨.ofNames, true, !f.headersNow, false⟩
    else ⟨.ofNames, false, false, true⟩
  | .nothing, false => ⟨.none, false, false, false⟩
  | .nothing, true => ⟨.ofProgram, true, !f.headersNow, false⟩

/-- The program for one crate. -/
inductive Life where
  /-- It runs, or is started at the next question. -/
  | on
  /-- It ended too often, and is left alone until a file is saved. -/
  | off
  deriving DecidableEq, Repr

inductive Event where
  /-- It ended by itself, or was ended for its time or its memory. `lately`
  counts the ends of the last minute, this one among them. -/
  | ended (lately : Nat)
  | saved
  deriving DecidableEq, Repr

/-- How many ends in a minute are too many. -/
def tooMany : Nat := 3

structure Step where
  life : Life
  /-- The log says why hover shows less from now on. -/
  tells : Bool
  deriving DecidableEq, Repr

def step : Life → Event → Step
  | .on, .ended lately => if lately < tooMany then ⟨.on, false⟩ else ⟨.off, true⟩
  | .off, .ended _ => ⟨.off, false⟩
  | _, .saved => ⟨.on, false⟩

/-- Whether a question is put to the program. `endedOnThis` says that it once
ended at a question about this very text of the file. -/
def asks (l : Life) (fits endedOnThis : Bool) : Bool :=
  l = .on && fits && !endedOnThis

end Rack.Names
