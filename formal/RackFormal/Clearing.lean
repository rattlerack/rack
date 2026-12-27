/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack clears of what it keeps for each project (specification sections 7.6
and 8.2): `decide`, whether a project's folder in the cache goes, and what of
it stays; and `checksKept`, whose quick checks' state stays when all of it
together is too much. rack's crates/project follows these definitions; a defect
is fixed here first.

Copies of files that somebody edited by hand are not in the cache, so nothing
here can name them. Reading the facts, finishing a change and removing files are
outside the model. rack holds a folder's lock from before it reads the facts
until it is done, or knows that another holds it.
-/
import RackFormal.Proofs

namespace Rack.Clearing

/-- Who clears. -/
inductive Asker where
  /-- rack, at the end of a command. -/
  | tidy
  /-- rack cache prune. -/
  | prune
  /-- rack cache prune --here, --project or --all, for each project it names, and
  rack self uninstall. -/
  | named
  deriving DecidableEq, Repr

/-- A change of a project's files that was cut short: its files wait in the
project's folder in the cache. -/
inductive Change where
  | none
  /-- Each of the project's files is as it was before the change, or as it is to
  be after it. -/
  | canFinish
  /-- One is neither, or cannot be written. -/
  | cannotFinish
  deriving DecidableEq, Repr

/-- What rack finds of a project's folder in the cache. Times are seconds. -/
structure Folder where
  /-- Its record can be read, and names the project that the folder is for. -/
  known : Bool
  /-- That project is where the record says, with a rack.toml or a
  rack-workspace.toml. Where rack cannot tell, it counts as there. -/
  there : Bool
  /-- When a command last used it. -/
  used : Nat
  /-- A command is using it. -/
  held : Bool
  change : Change
  /-- An editor has the files open that rack lsp wrote for it. -/
  editor : Bool
  /-- Something is in it beside such a change, such files and its record. -/
  more : Bool
  deriving DecidableEq, Repr

/-- Why a folder stays as it is. -/
inductive Why where
  /-- Whose it is cannot be read. -/
  | unknown
  /-- Its project is there. -/
  | there
  /-- Its project is gone, but not for long: its disk may be back. -/
  | recent
  | inUse
  /-- Only what has to stay is left in it. -/
  | nothingMore
  deriving DecidableEq, Repr

/-- How a folder is cleared. All goes but what this says stays, and with that
the folder's record. -/
structure Clear where
  /-- First the change is finished, in the project. -/
  finish : Bool
  /-- The change's files stay, and are named. -/
  leaveChange : Bool
  /-- The editor's files stay. -/
  leaveEditor : Bool
  deriving DecidableEq, Repr

inductive Action where
  | leave (why : Why)
  | clear (how : Clear)
  deriving DecidableEq, Repr

/-- How long the folder of a project that is gone stays by itself: 7 days. -/
def grace : Nat := 604800

/-- A change is finished only in a project that is there and is the folder's. -/
def Folder.finishes (f : Folder) : Bool :=
  f.known && f.there && f.change == .canFinish

/-- The change stays. -/
def Folder.leaves (f : Folder) : Bool :=
  f.change != .none && !f.finishes

def decide (asker : Asker) (now : Nat) (f : Folder) : Action :=
  if asker != .named && !f.known then .leave .unknown
  else if asker != .named && f.there then .leave .there
  else if asker == .tidy && Nat.blt now (f.used + grace) then .leave .recent
  else if f.held then .leave .inUse
  else if (f.leaves || f.editor) && !f.more && !f.finishes then .leave .nothingMore
  else .clear { finish := f.finishes, leaveChange := f.leaves, leaveEditor := f.editor }

/-- What quick checks keep for one project or member. -/
structure Checks where
  size : Nat
  /-- A command is using it, such as the one that clears. -/
  held : Bool
  deriving DecidableEq, Repr

/-- How much of it is in use, and stays whatever its size. -/
def inUse : List Checks → Nat
  | [] => 0
  | c :: rest => if c.held then c.size + inUse rest else inUse rest

/-- The sizes of the rest, in the same order. -/
def idle : List Checks → List Nat
  | [] => []
  | c :: rest => if c.held then idle rest else c.size :: idle rest

/-- How many of those that are not in use stay, the last used first. The budget
is `Rack.Proofs.budget`'s, and what is in use counts towards it. -/
def checksKept (budget : Nat) (all : List Checks) : Nat :=
  Proofs.kept (budget - inUse all) (idle all)

end Rack.Clearing
