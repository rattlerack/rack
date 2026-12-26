/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack lsp's decisions about the checks of one project or workspace: when one
starts, and what each file shows once it ends. rack's crates/lsp follows these
definitions; a defect is fixed here first.

A check reads the files on disk, and takes seconds. Meanwhile files are saved,
which asks for another, and edited, which makes its answer about them out of
date. Running a check, reading its answer and the protocol are outside the
model.
-/
namespace Rack.Editor

/-- The checks of one project or workspace. -/
inductive Checks where
  | idle
  | running
  /-- One runs, and one more follows it. -/
  | runningThenAgain
  deriving DecidableEq, Repr

inductive Event where
  /-- Something that a check reads may differ from what the last one read: a
  file was saved, or a project's first file was opened. -/
  | asked
  /-- The check that ran has ended, however it did. -/
  | ended
  deriving DecidableEq, Repr

structure Step where
  checks : Checks
  /-- Whether a check starts now. -/
  starts : Bool
  deriving DecidableEq, Repr

/-- No check is cancelled for a later one, so that a long first check ends
however often files are saved; and any number of requests meanwhile are met by
the one check that follows. -/
def step : Checks → Event → Step
  | .idle, .asked => ⟨.running, true⟩
  | .running, .asked => ⟨.runningThenAgain, false⟩
  | .runningThenAgain, .asked => ⟨.runningThenAgain, false⟩
  | .runningThenAgain, .ended => ⟨.running, true⟩
  | .running, .ended => ⟨.idle, false⟩
  | .idle, .ended => ⟨.idle, false⟩

/-- What a check came to. -/
inductive Answer where
  /-- No goal is open. -/
  | passed
  /-- The code is at fault. -/
  | failed
  /-- rack could not check it: the lock is stale, the toolchain is missing, or
  anything else that is no fault of the code. -/
  | notChecked
  deriving DecidableEq, Repr

/-- What is known of a file when a check ends. -/
structure FileFacts where
  /-- The editor's text is what the check read: the file had no unsaved edit
  when the check began, and was not edited since. -/
  asRead : Bool
  /-- The answer names a fault in the file. -/
  faulty : Bool
  /-- The check got to the file's project: in a workspace, it ends at the first
  member that is at fault, and says nothing of those after it. -/
  reached : Bool
  deriving DecidableEq, Repr

/-- What is done with the faults that a file shows. -/
inductive Faults where
  | clear
  /-- Put the answer's in their place. -/
  | replace
  /-- Leave those of the last check: the answer's lines are not the text's. -/
  | leave
  deriving DecidableEq, Repr

structure Shown where
  /-- The file says that it is not checked, and why. -/
  notice : Bool
  faults : Faults
  deriving DecidableEq, Repr

/-- What a file shows after a check. One that it did not get to keeps the faults
it had, since nothing says that they are mended, beside the notice. A notice is about no line, so an edit
does not keep it from coming or going. -/
def shown (a : Answer) (f : FileFacts) : Shown :=
  match a with
  | .notChecked => ⟨true, .clear⟩
  | .passed => ⟨false, if f.asRead then .clear else .leave⟩
  | .failed =>
    if !f.reached then ⟨true, .leave⟩
    else ⟨false, if !f.asRead then .leave else if f.faulty then .replace else .clear⟩

end Rack.Editor
