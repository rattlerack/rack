/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What it means for a release that the registry checked it with other toolchains than the one that runs
(specification sections 7.4, 8.2 and 8.3): `fit`, with which one it was checked; `taken`, whether it is used;
and `proposed` and `update`, which version is offered where none is named. rack's crates/registry follows these
definitions; a defect is fixed here first.

No answer here says that a release is proved with the toolchain that runs. `Rack.Proofs.library` decides what
a build proves and what it leaves out.
-/
import RackFormal.Catalog
import RackFormal.Project

namespace Rack.Fits

open Rack.Catalog (Status)
open Rack.Project (Version largest)

/-- That the registry checked a release with a toolchain, and the state of that toolchain now. -/
structure Check where
  toolchain : Version
  state : Status
  deriving DecidableEq, Repr

/-- The toolchains whose check counts: a revoked one may have let through what it should not have. -/
def counted : List Check → List Version
  | [] => []
  | c :: rest => if c.state = .revoked then counted rest else c.toolchain :: counted rest

/-- The smallest of some versions. -/
def smallest : List Version → Option Version
  | [] => none
  | v :: rest =>
    match smallest rest with
    | none => some v
    | some w => some (if v.le w then v else w)

/-- With which toolchain a release was checked, seen from the one that runs. -/
inductive Fit where
  /-- With this very one. -/
  | same
  /-- Not with this one, and this is the newest of the older ones. -/
  | older (toolchain : Version)
  /-- With newer ones alone, of which this is the oldest. -/
  | newer (toolchain : Version)
  /-- With none whose check counts. -/
  | unchecked
  deriving DecidableEq, Repr

def fit (running : Version) (checks : List Check) : Fit :=
  if (counted checks).contains running then .same
  else match largest ((counted checks).filter (·.le running)) with
    | some v => .older v
    | none =>
      match smallest (counted checks) with
      | some v => .newer v
      | none => .unchecked

/-- Who asks for a release. -/
inductive Asker where
  /-- A project of a user's, or a program that one installs. -/
  | user
  /-- The registry, for a can that it is to publish. -/
  | registry
  deriving DecidableEq, Repr

/-- Whether a release is used. -/
def taken : Asker → Fit → Bool
  | _, .same => true
  | _, .unchecked => false
  | .user, _ => true
  | .registry, _ => false

/-- A release, as far as choosing one goes. -/
structure Release where
  version : Version
  checks : List Check
  deriving DecidableEq, Repr

/-- Whether a release was checked with the toolchain that runs, or with an older one. -/
def likely (running : Version) (r : Release) : Bool :=
  match fit running r.checks with
  | .same | .older _ => true
  | .newer _ | .unchecked => false

/-- Those that one may be proposed of: that a user may take, and no pre-release while there is a release. -/
def eligible (running : Version) (rs : List Release) : List Release :=
  let may := rs.filter (fun r => taken .user (fit running r.checks))
  if may.any (·.version.isRelease) then may.filter (·.version.isRelease) else may

/-- The version to propose: the newest that was checked with the toolchain that runs or an older one, and only where there is none, the
newest of the others. -/
def proposed (running : Version) (rs : List Release) : Option Version :=
  match largest (((eligible running rs).filter (likely running)).map (·.version)) with
  | some v => some v
  | none => largest ((eligible running rs).map (·.version))

/-- What an update proposes for a dependency that is at `current`: one that gives it, `current` itself among them. -/
def update (current running : Version) (rs : List Release) : Option Version :=
  proposed running (rs.filter (·.version.gives current))

end Rack.Fits
