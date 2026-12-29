/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

When rack runs a crate's build script again, and what lies in its OUT_DIR as it
starts (specification sections 8.2 and 8.3). rack's crates/project follows these
definitions; a defect is fixed here first.

A script that ran leaves a record of what it was run with, of the files and
variables that it named by `cargo::rerun-if-changed` and
`cargo::rerun-if-env-changed`, and of what it wrote and said. `decide` compares
that with what is there now. Contents are compared and never dates. How a record
is read and how the two are compared is outside the model; what cannot be
compared counts as not the same.
-/
namespace Rack.Scripts

/-- What rack finds of a script's last run. -/
structure Facts where
  /-- There is a record of it that this rack can read. A run that failed or was
  ended leaves none. -/
  recorded : Bool
  /-- This version of rack made it. -/
  rack : Bool
  /-- The script is made from what it was made from then: its source, the cans
  that it uses, and the toolchain. -/
  program : Bool
  /-- rack would set for it the variables that it set then. How many jobs it may
  run is none of them. -/
  environment : Bool
  /-- It named a file or a variable. -/
  named : Bool
  /-- Each file and folder that it named is there and holds what it held. -/
  files : Bool
  /-- Each variable that it named has the value that it had, or none as then. -/
  variables : Bool
  /-- The crate's files are those that there were, each the same, with none more
  and none less. -/
  crate : Bool
  /-- What it wrote and said is on the disk as it left it. -/
  intact : Bool
  deriving DecidableEq, Repr

/-- Why a script runs. -/
inductive Why where
  /-- The command always runs it: rack verify, rack can prepare and rack registry
  build. -/
  | asked
  | noRecord
  | otherRack
  /-- What it wrote or said is missing or changed. -/
  | changed
  | otherProgram
  | otherEnvironment
  | otherFiles
  | otherVariables
  /-- It named nothing, and a file of the crate is another. -/
  | otherCrate
  deriving DecidableEq, Repr

inductive Action where
  /-- Take what it wrote and said the last time. -/
  | take
  | run (why : Why)
  deriving DecidableEq, Repr

/-- Whether a script runs. `anew` says that the command runs it whatever is on
record. -/
def decide (anew : Bool) (f : Facts) : Action :=
  if anew then .run .asked
  else if !f.recorded then .run .noRecord
  else if !f.rack then .run .otherRack
  else if !f.intact then .run .changed
  else if !f.program then .run .otherProgram
  else if !f.environment then .run .otherEnvironment
  else if !f.files then .run .otherFiles
  else if !f.variables then .run .otherVariables
  else if !f.named && !f.crate then .run .otherCrate
  else .take

/-- Whether OUT_DIR is emptied before the script runs. What a run left that is on
record and unharmed stays there for the next, as Cargo has it. -/
def empties : Why → Bool
  | .asked | .noRecord | .otherRack | .changed => true
  | .otherProgram | .otherEnvironment | .otherFiles | .otherVariables | .otherCrate => false

end Rack.Scripts
