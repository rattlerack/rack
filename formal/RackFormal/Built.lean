/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Whether a command uses what the last build made, or the last pass of the
tests, or does the work itself (specification sections 7.6, 8.2 and 8.3); and
what becomes of the records when it has. rack's crates/project follows these
definitions; a defect is fixed here first.

A build that passes leaves a record of all that it was made from and of what it
made, and tests that pass leave one of all that they were made from and of
which they were. Each project or member has its own of either, in the user's
own cache and never in the project: a project can come from somebody else, with
a program and a record that fit each other. `decide` compares a record with
what would be used now. How the two are read and compared is outside the model;
what cannot be compared counts as not the same.
-/
namespace Rack.Built

/-- Which of a project's tests. -/
inductive Tests where
  | all
  /-- Those that `rack test NAME` runs. The same name picks the same tests of the
  same files. -/
  | named (name : String)
  deriving DecidableEq, Repr

/-- What a command needs. -/
inductive Need where
  /-- What a build makes: rack build and rack run. -/
  | artifact
  /-- That these tests pass: rack test. -/
  | tests (which : Tests)
  /-- That they pass when they are run now: rack test --again. -/
  | testsAgain (which : Tests)
  /-- That rack checks everything itself: rack verify, rack can prepare and rack
  registry build. -/
  | fromScratch
  deriving DecidableEq, Repr

/-- What a record is of. -/
inductive Kind where
  | build
  | passed (which : Tests)
  deriving DecidableEq, Repr

/-- Tests that passed speak for these: all of them for any, and those of a name
for the same name alone. -/
def Tests.speakFor (ran asked : Tests) : Bool :=
  match ran with
  | .all => true
  | .named _ => ran == asked

/-- A record of this kind can meet the need. What rack test built is never
taken for a build: the project's own code ran beside it. -/
def Kind.meets : Kind → Need → Bool
  | .build, .artifact => true
  | .passed ran, .tests asked => ran.speakFor asked
  | _, _ => false

/-- What rack finds of the last build, or of the last pass of the tests. -/
structure Facts where
  /-- There is a record of it that this rack can read. -/
  recorded : Bool
  /-- This version of rack made it. -/
  rack : Bool
  /-- It was made with the toolchain that would be used now. -/
  toolchain : Bool
  /-- It was given the options that would be given now: the target, and the
  jobs and limits. These come from the machine and the processors that rack may
  run on, never from what is free at the moment. The memory is none of them,
  neither what Bazel plans for nor the bounds of a build's memory and of what it
  writes: these order the steps or stop a build, and change nothing that is made. -/
  options : Bool
  /-- rack.lock is the one that it read. -/
  lock : Bool
  /-- The project's files are those that it read, each the same, with none more
  and none less: manifests, generated files, sources, specifications, proofs and,
  for tests, theirs. -/
  files : Bool
  /-- Each can whose proofs it left out would be left out now too (`Rack.Proofs.library`).
  Where one of them has its proofs by now, the work gives more than there is; what was
  proved stays so when the results that it took are gone. -/
  proofs : Bool
  /-- Each proof result that it took and the user had imported is kept still: to
  remove those takes back what rests on them. -/
  imported : Bool
  /-- What it is of. -/
  kind : Kind
  /-- All that it says was made is on the disk as it was made. Tests that passed
  leave nothing to look for. -/
  intact : Bool
  deriving DecidableEq, Repr

/-- Why rack does the work. -/
inductive Why where
  /-- The command always does. -/
  | asked
  | noRecord
  | otherRack
  | otherToolchain
  | otherOptions
  | otherLock
  | otherFiles
  /-- Proofs that it left out are there by now. -/
  | moreProofs
  | importedGone
  /-- The record is of something else, such as of other tests. -/
  | otherKind
  /-- What was built is missing or changed. -/
  | changed
  deriving DecidableEq, Repr

inductive Action where
  /-- Use what is there, and say since when nothing has changed. -/
  | use
  /-- Build, or run the tests. -/
  | work (why : Why)
  deriving DecidableEq, Repr

/-- The command does the work whatever is on record. -/
def Need.always : Need → Bool
  | .testsAgain _ | .fromScratch => true
  | _ => false

def decide (need : Need) (f : Facts) : Action :=
  if need.always then .work .asked
  else if !f.recorded then .work .noRecord
  else if !f.rack then .work .otherRack
  else if !f.toolchain then .work .otherToolchain
  else if !f.options then .work .otherOptions
  else if !f.lock then .work .otherLock
  else if !f.files then .work .otherFiles
  else if !f.proofs then .work .moreProofs
  else if !f.imported then .work .importedGone
  else if !f.kind.meets need then .work .otherKind
  else if !f.intact then .work .changed
  else .use

/-- What rack did. -/
inductive Work where
  | build
  | tests (which : Tests)
  /-- rack verify, rack can prepare and rack registry build. -/
  | fromScratch
  deriving DecidableEq, Repr

/-- How it ended. -/
inductive Outcome where
  | passed
  /-- The project does not build, or a proof of it fails. -/
  | failed
  /-- The project may be good, but not its tests: they do not build, or a proof
  of theirs or a test fails. rack knows it by what failed; where that may be the
  project itself, it is `failed`. -/
  | testsFailed
  /-- It says nothing of the project: it was cancelled, or could not be run. -/
  | unfinished
  deriving DecidableEq, Repr

/-- A record that the project has or may have. -/
inductive Place where
  /-- That of its last build. -/
  | build
  /-- That of the last pass of its tests, and which passed, if there is one. -/
  | tests (was : Option Tests)
  deriving DecidableEq, Repr

/-- What becomes of a record. -/
inductive Step where
  /-- Leave it, or leave that there is none. -/
  | keep
  /-- Put that of the work in its place. -/
  | write
  | forget
  deriving DecidableEq, Repr

/-- Where only the tests fail, on what a record was made from, the record is in
doubt too, but for a build's when rack test ran them: it is made without them. A
check from scratch speaks for all or for nothing. -/
def Work.doubts : Work → Place → Bool
  | .tests _, .build => false
  | _, _ => true

/-- What the work does to a record. `same` says that the record was made from all
that the work was. -/
def after (place : Place) (same : Bool) (work : Work) : Outcome → Step
  | .unfinished => .keep
  | .failed => if same then .forget else .keep
  | .testsFailed => if same && work.doubts place then .forget else .keep
  | .passed =>
    match place, work with
    | .build, .build => .write
    | .tests was, .tests ran => if same && ran != .all && was == some .all then .keep else .write
    | _, _ => .keep

end Rack.Built
