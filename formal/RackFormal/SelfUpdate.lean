/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

rack's decisions about its own releases (specification sections 8.7 and 9,
F20): when a command starts a background check for a newer release, when one
tells the release a check found, and whether an update replaces the rack that
runs. rack's crates/release follows these definitions; a defect is fixed here
first.

Reading the signed manifest, verifying it and replacing the executable are
outside the model. Times are seconds.
-/
import RackFormal.Project

namespace Rack.SelfUpdate

open Rack.Project (Version)

/-- The least time between two checks, and between two notes: a day. -/
def interval : Nat := 86400

/-- What decides whether a command looks for a newer release at all. -/
structure Setting where
  /-- This rack was released: it has a release line. A build from source has
  none. -/
  released : Bool
  /-- The command runs in CI. -/
  ci : Bool
  /-- The user turned the check off. -/
  off : Bool
  /-- The command is one that may look: online, and neither the program's own
  run nor a command about rack itself. -/
  looks : Bool
  deriving DecidableEq, Repr

/-- What rack remembers of its checks. -/
structure State where
  /-- When the last check started; 0 before the first. -/
  checkedAt : Nat
  /-- When a newer release was last told; 0 before the first note. -/
  notifiedAt : Nat
  /-- The newest release the last finished check found on this rack's release
  line. -/
  latest : Option Version
  deriving DecidableEq, Repr

/-- A command with this setting may start a check and tell a note. -/
def allowed (s : Setting) : Bool := s.released && !s.ci && !s.off && s.looks

/-- A day passed since `since`, or the clock was set back before it. -/
def elapsed (since now : Nat) : Bool := decide (since + interval ≤ now) || decide (now < since)

/-- A command at `now`: whether it starts a check, and the state it leaves.
The check is marked started before it starts. -/
def start (s : Setting) (st : State) (now : Nat) : Bool × State :=
  if allowed s && elapsed st.checkedAt now then (true, { st with checkedAt := now })
  else (false, st)

/-- A version is newer than another. -/
def newer (a b : Version) : Bool := !a.le b

/-- What an update to the newest published release does. -/
inductive UpdateVerdict where
  /-- Install it in place of the rack that runs. -/
  | install
  /-- The rack that runs is as new, or newer: change nothing. -/
  | keep
  deriving DecidableEq, Repr

def decideUpdate (current published : Version) : UpdateVerdict :=
  if newer published current then .install else .keep

/-- A command of rack `current` at `now`: the release it tells, if it tells
one, and the state it leaves. -/
def tell (s : Setting) (st : State) (current : Version) (now : Nat) : Option Version × State :=
  match st.latest with
  | none => (none, st)
  | some v =>
    if allowed s && newer v current && elapsed st.notifiedAt now then (some v, { st with notifiedAt := now })
    else (none, st)

end Rack.SelfUpdate
