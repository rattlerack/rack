/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Whether rack run starts the program that a build left, or builds first
(specification sections 7.6 and 8.3). rack's crates/project follows these
definitions; a defect is fixed here first.

A build that passes leaves a record of all that it was made from and of what it
made, in the user's own store and never in the project: a project can come from
somebody else, with a program and a record that fit each other. `decide`
compares the record with what a build now would be made from. How the two are
read and compared is outside the model; what cannot be compared counts as not
the same.
-/
namespace Rack.Run

/-- What rack finds of the last build of a program. -/
structure Facts where
  /-- There is a record of it that this rack can read. -/
  recorded : Bool
  /-- This version of rack made it. -/
  rack : Bool
  /-- It was made with the toolchain that a build now would use. -/
  toolchain : Bool
  /-- It was given the options that a build now would be: the target, and the
  jobs, memory and limits. These come from the machine and the processors that
  rack may run on, never from what is free at the moment. -/
  options : Bool
  /-- rack.lock is the one that it read. -/
  lock : Bool
  /-- The project's files are those that it read, each the same, with none more
  and none less: manifests, generated files, sources, specifications and proofs. -/
  files : Bool
  /-- Each proof result that it took and the user had imported is kept still: to
  remove those takes back what rests on them. -/
  imported : Bool
  /-- What it made is on the disk as it was made. -/
  intact : Bool
  deriving DecidableEq, Repr

/-- Why rack builds first. -/
inductive Why where
  | noBuild
  | otherRack
  | otherToolchain
  | otherOptions
  | otherLock
  | otherFiles
  | importedGone
  /-- What was built is missing or changed. -/
  | changed
  deriving DecidableEq, Repr

inductive Action where
  /-- Start the program that is there. -/
  | start
  /-- Build, and start what that makes. -/
  | build (why : Why)
  deriving DecidableEq, Repr

def decide (f : Facts) : Action :=
  if !f.recorded then .build .noBuild
  else if !f.rack then .build .otherRack
  else if !f.toolchain then .build .otherToolchain
  else if !f.options then .build .otherOptions
  else if !f.lock then .build .otherLock
  else if !f.files then .build .otherFiles
  else if !f.imported then .build .importedGone
  else if !f.intact then .build .changed
  else .start

end Rack.Run
