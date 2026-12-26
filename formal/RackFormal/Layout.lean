/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack fmt's decisions (specification section 8.2): what becomes of a file once a
formatter is done with it, and whether the command passes. rack's
crates/project follows these definitions; a defect is fixed here first.

Reading and writing files, and running a formatter, are outside the model.
-/
namespace Rack.Layout

/-- What a formatter gave for a file. -/
inductive Given where
  /-- It cannot lay the file out, or the toolchain has no formatter for it. -/
  | nothing
  /-- The file as it is. -/
  | same
  /-- Another text. -/
  | other
  deriving DecidableEq, Repr

/-- What rack knows of a file once the formatter is done. -/
structure Facts where
  given : Given
  /-- Only whether the files are laid out is asked. -/
  check : Bool
  /-- The file still holds what the formatter was given. -/
  asRead : Bool
  deriving DecidableEq, Repr

/-- What becomes of a file. -/
inductive Action where
  /-- It is laid out already. -/
  | leave
  /-- Write the text that the formatter gave. -/
  | write
  /-- Name it as not laid out. -/
  | name
  /-- Name it as one that could not be laid out; it stays as it is. -/
  | refuse
  /-- Name it as one that changed meanwhile; it stays as it is. -/
  | moved
  deriving DecidableEq, Repr

/-- What becomes of a file. -/
def decide (f : Facts) : Action :=
  match f.given with
  | .nothing => .refuse
  | .same => .leave
  | .other => if f.check then .name else if f.asRead then .write else .moved

/-- Whether an action leaves its file laid out. -/
def settled : Action → Bool
  | .leave | .write => true
  | _ => false

/-- Whether the command passes: every file is laid out now. -/
def passes (actions : List Action) : Bool :=
  actions.all settled

end Rack.Layout
