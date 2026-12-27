/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack's decisions about reusing proof results (specification sections 7.6, 8.2
and 12, S05, F24): which runs may take results and which may add to them, what
becomes of a result that the user's store holds, whether an import is taken,
and how much the store may hold. rack's crates/project follows these
definitions; a defect is fixed here first.

A result is what one proof step gave, in a record named by its key, the digest
of all that the step read. Computing keys, reading records and running steps are
outside the model.
-/
namespace Rack.Proofs

/-- What a sandboxed run is for. -/
inductive Purpose where
  /-- rack build, and the build that rack run does first where it needs one. -/
  | build
  /-- Making what rack check reads. -/
  | check
  /-- rack test. -/
  | test
  /-- rack verify. -/
  | verify
  /-- rack can prepare and rack registry build. -/
  | release
  deriving DecidableEq, Repr

/-- The project's own compiled code runs in the sandbox. -/
def Purpose.runsProject : Purpose → Bool
  | .test => true
  | _ => false

/-- The run's answer is that rack proved everything itself. -/
def Purpose.provesAll : Purpose → Bool
  | .verify | .release => true
  | _ => false

/-- What a run does with the user's results. -/
structure Reuse where
  /-- It is given them to take. -/
  takes : Bool
  /-- What it proves is added to them. -/
  adds : Bool
  deriving DecidableEq, Repr

/-- `able` says that the toolchain's rules can take results. What a release's
check proves goes to the registry, and not to the store. -/
def reuse (able : Bool) (p : Purpose) : Reuse :=
  { takes := able && !p.provesAll
    adds := able && !p.runsProject && p != .release }

/-- What a run does about the proofs of a library that a project uses. -/
inductive Library where
  /-- They are part of the run: each is checked, or its result taken. -/
  | proved
  /-- They are left out, and the user is told. The project's own code is proved
  against what the library promises, and nobody here has checked that it keeps
  that. -/
  | without
  deriving DecidableEq, Repr

/-- `published` says that the registry has the library's proofs for this
platform and toolchain, and `kept` that this computer proved it before and has
the results still. A toolchain that can take no result would never have a
library's proofs, so with it they are all checked. -/
def library (able : Bool) (p : Purpose) (published kept : Bool) : Library :=
  if !able || p.provesAll || published || kept then .proved else .without

/-- What rack finds of a record in the user's store. -/
structure RecordFacts where
  /-- What was written last, once all else was there, is there. -/
  sealed : Bool
  /-- Its bytes are those that were put there. -/
  intact : Bool
  /-- The key that it holds is its name. -/
  named : Bool
  /-- It holds only files and folders, at paths that stay below their folder. -/
  plain : Bool
  deriving DecidableEq, Repr

/-- What can happen to a record by accident. -/
inductive Harm where
  | unfinished
  | damaged
  deriving DecidableEq, Repr

/-- What no accident does to a record. -/
inductive Fault where
  | changed
  | misnamed
  | notPlain
  deriving DecidableEq, Repr

/-- What rack does about a record in the store before a run. -/
inductive RecordAction where
  /-- Give it to the run. -/
  | offer
  /-- Remove it and say so: its step is proved again. -/
  | drop (why : Harm)
  /-- Run nothing: an error that names it. -/
  | refuse (why : Fault)
  deriving DecidableEq, Repr

def decideRecord (f : RecordFacts) : RecordAction :=
  if !f.sealed then .drop .unfinished
  else if !f.intact then .drop .damaged
  else if !f.named then .refuse .misnamed
  else if !f.plain then .refuse .notPlain
  else .offer

/-- What rack finds of a file to import. A record's `sealed` says that the file
has it, `intact` that its bytes are those the file's index lists. -/
structure ImportFacts where
  /-- The file has the digest that the user gave, or the user gave none. -/
  asked : Bool
  /-- It has an index, and exactly the records that this lists. -/
  whole : Bool
  /-- An installed toolchain came from the archive that the index names. -/
  installed : Bool
  records : List RecordFacts
  deriving DecidableEq, Repr

/-- Whether an import is taken. -/
inductive ImportVerdict where
  /-- Every record is added. -/
  | accept
  /-- Nothing is. -/
  | otherFile
  | malformed
  | otherToolchain
  | badRecord (index : Nat) (why : Fault)
  deriving DecidableEq, Repr

/-- What is wrong with a record of an import. -/
def faultOf (f : RecordFacts) : Option Fault :=
  if !(f.sealed && f.intact) then some .changed
  else if !f.named then some .misnamed
  else if !f.plain then some .notPlain
  else none

/-- The first record with a fault, counted from `at`. -/
def firstFault (at_ : Nat) : List RecordFacts → Option (Nat × Fault)
  | [] => none
  | f :: rest =>
    match faultOf f with
    | some why => some (at_, why)
    | none => firstFault (at_ + 1) rest

def decideImport (f : ImportFacts) : ImportVerdict :=
  if !f.asked then .otherFile
  else if !f.whole then .malformed
  else if !f.installed then .otherToolchain
  else match firstFault 0 f.records with
    | some (index, why) => .badRecord index why
    | none => .accept

/-- How many bytes the store may hold: no more than its cap, and no more than
leaves free, with what else rack holds, the room that rack asks of a host. All
are bytes: `free` on the disk, `used` by the store, `held` by all else of rack's,
and `need`, what rack asks for. -/
def budget (cap need free used held : Nat) : Nat :=
  min cap (free + used + held - need)

/-- How many records stay, given their sizes, the last used first. -/
def kept (budget : Nat) : List Nat → Nat
  | [] => 0
  | size :: rest => if size ≤ budget then kept (budget - size) rest + 1 else 0

end Rack.Proofs
