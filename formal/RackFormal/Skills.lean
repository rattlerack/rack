/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack skills does with the files of an agent's skills in a project
(specification section 8.2). rack's crates/project follows these definitions;
a defect is fixed here first.

A project keeps a record of the files that rack wrote there, each with its
digest, so that one that somebody changed is told from rack's own. `file` is
the decision about one path, and `plan` that about all of them: where one
cannot be written, nothing is. What is on disk and in the record is read
outside the model.
-/
namespace Rack.Skills

/-- What is at a path where rack has, or had, a file of a skill. -/
inductive Found where
  /-- Nothing. -/
  | missing
  /-- What this rack writes there. -/
  | wanted
  /-- What the record says that rack wrote there, and this rack would not. -/
  | recorded
  /-- Anything else: a file that somebody changed or made. -/
  | other
  deriving DecidableEq, Repr

/-- What is done at one path. -/
inductive Action where
  /-- Nothing: it is as it should be. -/
  | leave
  /-- Write rack's file there. -/
  | write
  /-- Remove the file that an earlier rack wrote. -/
  | remove
  /-- It is somebody's: it stays. -/
  | refuse
  deriving DecidableEq, Repr

/-- `has` says whether this rack writes a file at the path. One where it writes
none is there because the record has it. -/
def file (has : Bool) (found : Found) : Action :=
  match has, found with
  | true, .missing => .write
  | true, .wanted => .leave
  | true, .recorded => .write
  | false, .missing => .leave
  | false, .wanted => .remove
  | false, .recorded => .remove
  | _, .other => .refuse

/-- A path, whether this rack writes a file there, and what is there. -/
structure At where
  path : String
  has : Bool
  found : Found
  deriving DecidableEq, Repr

/-- What is done in the project. -/
inductive Plan where
  /-- Each path with what is done there. -/
  | go (steps : List (String × Action))
  /-- Nothing is done, for these files are somebody's. -/
  | held (paths : List String)
  deriving DecidableEq, Repr

def At.isHeld (a : At) : Bool := file a.has a.found = .refuse

def plan (all : List At) : Plan :=
  match all.filter (·.isHeld) with
  | [] => .go (all.map fun a => (a.path, file a.has a.found))
  | held => .held (held.map (·.path))

end Rack.Skills
