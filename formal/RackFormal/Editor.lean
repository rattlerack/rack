/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack lsp's decisions about the checks of one project or workspace: when one
starts, what each file shows once it ends, what the goal panel says of a
function, and whether the start of a proof is written into proofs/. rack's
crates/lsp follows these definitions; a defect is fixed here first.

A check reads the files on disk, and takes seconds. Meanwhile files are saved,
which asks for another, and edited, which makes its answer about them out of
date. Running a check, reading its answer, finding the function at the cursor
and what proofs/ declares, and the protocol are outside the model.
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

/-- What is known of a function when the panel shows it. The check is the last
one whose answer the function's file took. -/
structure PanelFacts where
  /-- A check of its project has ended. -/
  checked : Bool
  answer : Answer
  /-- The check got to the function's project, as in `FileFacts`. -/
  reached : Bool
  /-- The code compiled, so that its proofs were looked at. -/
  compiled : Bool
  /-- The answer lists an open goal of the function. -/
  listed : Bool
  /-- The answer names a fault in a proof of the function's. -/
  proofFaulty : Bool
  /-- No text of the project was edited since the check read it. -/
  current : Bool
  deriving DecidableEq, Repr

/-- What the panel says of a function. -/
inductive Says where
  | notCheckedYet
  /-- rack could not check the project, and why. -/
  | notChecked
  /-- The check ended at the errors of another member of the workspace. -/
  | notReached
  | openGoals
  /-- A proof that it has does not check. -/
  | proofFails
  | doesNotCompile
  /-- The check failed elsewhere and listed no goal here, which does not say
  that there is none: an error can hide goals. -/
  | noneListed
  /-- No goal was open before an edit. -/
  | noneBeforeEdit
  | noOpenGoal
  deriving DecidableEq, Repr

def panel (f : PanelFacts) : Says :=
  if !f.checked then .notCheckedYet
  else match f.answer with
  | .notChecked => .notChecked
  | .passed => if f.current then .noOpenGoal else .noneBeforeEdit
  | .failed =>
    if !f.reached then .notReached
    else if f.listed then .openGoals
    else if f.proofFaulty then .proofFails
    else if !f.compiled then .doesNotCompile
    else .noneListed

/-- What is in proofs/Lib.antt. -/
inductive ProofsFile where
  | absent
  /-- It takes the target, as whatever cites a goal has to. -/
  | takesTarget
  /-- It does not, and holds nothing but imports. -/
  | onlyImports
  /-- It does not, and holds more, which would come to take a target too. -/
  | declares
  deriving DecidableEq, Repr

/-- What is known when a person asks for the start of a goal's proof. -/
structure StartFacts where
  /-- proofs/ declares an answer to the goal, as the editor and the disk have
  it now. -/
  answered : Bool
  /-- The compiler's text for it has the one form that rack knows. -/
  known : Bool
  /-- The function is as the check read it. -/
  asRead : Bool
  file : ProofsFile
  deriving DecidableEq, Repr

inductive Start where
  /-- Nothing is written: the answer that is there is shown. -/
  | showAnswer
  | refuseUnknown
  | refuseEdited
  | refuseDeclares
  | writeNewFile
  | writeBelowHeader
  /-- The header that takes the target is written above the imports too. -/
  | writeWithHeader
  deriving DecidableEq, Repr

def start (f : StartFacts) : Start :=
  if f.answered then .showAnswer
  else if !f.known then .refuseUnknown
  else if !f.asRead then .refuseEdited
  else match f.file with
  | .absent => .writeNewFile
  | .takesTarget => .writeBelowHeader
  | .onlyImports => .writeWithHeader
  | .declares => .refuseDeclares

end Rack.Editor
