/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack lsp's decisions about rattle-names, the program of a toolchain that knows
the types in a file as it is being typed: when what it says of a place is shown,
beside what rack reads of the names by itself; which names are offered where one
is being typed; what becomes of a question that nobody waits for any more; and
when the program is asked, started again or left alone. crates/lsp follows these definitions; a defect is fixed
here first.

The program is not proved, and the text that it reads may be a stranger's. What
it says is about one text and rests on the headers of one. Reading names,
finding an item's text and running the program are outside the model.
-/
namespace Rack.Types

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

/-- What is known of an answer of the program's. -/
structure Heard where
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
  deriving DecidableEq, Repr

structure Facts where
  names : Names
  heard : Heard
  /-- It names the item that rack's own reader settled on, or names none. -/
  agrees : Bool
  /-- The program was not asked yet: what holds the project now will end. -/
  coming : Bool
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
  /-- It is said that the type is on its way. -/
  saysComing : Bool
  deriving DecidableEq, Repr

/-- Whether the program's answer may be used at all. -/
def usable (h : Heard) : Bool :=
  h.program = .says && h.fits && h.current && (h.headersNow || !h.doubt)

/-- What hover and go to definition show of a place. What the names settle
stands, and the program only adds the type. If it means another item, its type
is that one's, and is left out too. Where the program was not asked yet, that is
said. -/
def shown (f : Facts) : Shown :=
  match f.names, usable f.heard with
  | .settled, false => ⟨.ofNames, false, false, false, f.coming⟩
  | .settled, true =>
    if f.agrees then ⟨.ofNames, true, !f.heard.headersNow, false, false⟩
    else ⟨.ofNames, false, false, true, false⟩
  | .nothing, false => ⟨.none, false, false, false, f.coming⟩
  | .nothing, true => ⟨.ofProgram, true, !f.heard.headersNow, false, false⟩

/-- What the program's list has of a name. -/
inductive Listed where
  | fits
  /-- It fits but for the `mut` that its variable lacks. -/
  | lacksMut
  | notListed
  deriving DecidableEq, Repr

/-- A name that may be offered where one is being typed. -/
structure Candidate where
  /-- It is a macro's, which the program never lists. -/
  isMacro : Bool
  /-- rack's own reader settles that the name is there, and can stand there. -/
  names : Names
  listed : Listed
  deriving DecidableEq, Repr

inductive Offer where
  | no
  | yes
  /-- With the words that it needs a `mut`. -/
  | needsMut
  deriving DecidableEq, Repr

structure Offered where
  offer : Offer
  /-- It is said that this is from before the error. -/
  saysBefore : Bool
  deriving DecidableEq, Repr

/-- Whether a name is offered. The program has tried each with the compiler's
checker, so where its list may be used, that decides of all but the macros. The
rest is offered by what the source settles. -/
def offered (h : Heard) (c : Candidate) : Offered :=
  let bySource := if c.names = .settled then ⟨.yes, false⟩ else ⟨.no, false⟩
  if usable h then
    match c.listed with
    | .fits => ⟨.yes, !h.headersNow⟩
    | .lacksMut => ⟨.needsMut, !h.headersNow⟩
    | .notListed => if c.isMacro then bySource else ⟨.no, false⟩
  else bySource

/-- Whether the editor is told that the list is whole, so that it need not ask
again as the name goes on. `programs` says that the program's own is, and `cut`
that rack left out what was too much. -/
def whole (h : Heard) (programs cut : Bool) : Bool :=
  usable h && programs && !cut

/-- What the editor asked for, that waits for the program. -/
inductive Asked where
  /-- What is at a place: a hover, or a go to definition. -/
  | place
  | list
  deriving DecidableEq, Repr

/-- Whether the editor has its answer. The program answers in order, so a
question that was let go keeps its place until its own answer comes. -/
inductive Wait where
  | waits
  | letGo
  | over
  deriving DecidableEq, Repr

inductive Comes where
  /-- The program's answer, or that there will be none. -/
  | answer
  /-- The editor asks for another list in the same document. -/
  | newerList
  | cancel
  deriving DecidableEq, Repr

/-- What the editor is told. -/
inductive Reply where
  | nothing
  /-- What there is to say, with the program's answer or without. -/
  | found
  /-- A list with nothing in it, that is not whole. -/
  | emptyList
  | cancelled
  deriving DecidableEq, Repr

structure Turn where
  wait : Wait
  reply : Reply
  deriving DecidableEq, Repr

def turn : Asked → Wait → Comes → Turn
  | _, .waits, .answer => ⟨.over, .found⟩
  | _, .letGo, .answer => ⟨.over, .nothing⟩
  | _, .waits, .cancel => ⟨.letGo, .cancelled⟩
  | .list, .waits, .newerList => ⟨.letGo, .emptyList⟩
  | _, w, _ => ⟨w, .nothing⟩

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

/-- What is known when a question comes. -/
structure Asking where
  /-- Nothing says that the lock's toolchain has no such program. -/
  has : Bool
  life : Life
  /-- It runs, with the interfaces that were prepared for this very lock. -/
  runs : Bool
  /-- A check of the project runs. It holds the project, which the program has to
  read before it can begin. -/
  checking : Bool
  /-- Nothing says that no check has prepared those interfaces. -/
  prepared : Bool
  /-- It once ended at a question about this very text of the file. -/
  endedOnThis : Bool
  deriving DecidableEq, Repr

/-- What becomes of a question that comes. -/
inductive Put where
  | asked
  /-- It is not asked now, and will be when it comes again after the check. -/
  | notYet
  | no
  deriving DecidableEq, Repr

/-- Whether a question is put to the program. Where the toolchain has none, no
check brings one, so nothing is held back for it. It is not started while a check
runs, for which it would wait: it would be late, and the text would be taken to be
at fault. -/
def put (a : Asking) : Put :=
  if !a.has || a.life = .off || a.endedOnThis then .no
  else if a.runs then .asked
  else if a.checking then .notYet
  else if a.prepared then .asked
  else .no

end Rack.Types
