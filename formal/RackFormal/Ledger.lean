/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The registry's catalog state (specification sections 7.3, 7.4, 8.5 and 9,
"Can state", F14 and F15): the ledger of toolchain records, can releases and
owners that the maintainer's commands change, one event at a time, and from
which every catalog snapshot is generated. rack's crates/publish
follows these definitions; a defect is fixed here first.

The records are the catalog model's (`Rack.Catalog.ToolchainRec` and `CanRec`), so
that the laws can say, in the client's own terms, that no event breaks what a
client checks of a newer catalog. Whether a submission's bytes, licence, files,
proof report and uploaded assets pass review is decided before an event is
made, on the files themselves; the ledger decides what depends on its records:
duplicates, ownership, toolchain and dependency status, and capacity.
-/
import RackFormal.Catalog

namespace Rack.Ledger

open Rack.Catalog

/-- The most can releases a catalog may list (section 7.4). -/
def maxReleases : Nat := 500

/-- The registry's records: toolchains, can releases, and each can's owner
as (can, GitHub login). `reviewOptional` is the registry's configuration: whether
it takes a release that nobody but its author and the maintainer reviewed. -/
structure Ledger where
  reviewOptional : Bool
  toolchains : List ToolchainRec
  cans : List CanRec
  owners : List (String × String)
  deriving DecidableEq, Repr

/-- A change the maintainer makes. -/
inductive Event where
  /-- Add a toolchain record, which must be active. -/
  | addToolchain (toolchain : ToolchainRec)
  /-- Yank, restore or revoke a toolchain. -/
  | setToolchain (id : String) (status : Status)
  /-- Catalogue a release checked against one toolchain, with that toolchain's proof
  report, submitted by `submitter`, whose release depends on `deps` as
  (can, minimum version); `reviewed` says whether a second person reviewed it. -/
  | publish (name version immutable : String) (reviewed : Bool) (toolchain report submitter : String) (deps : List (String × String))
  /-- Add a checked toolchain and its proof report to a release. -/
  | attest (name version immutable toolchain report : String) (deps : List (String × String))
  /-- Yank, restore or revoke a release. -/
  | setRelease (name version : String) (state : Status)
  /-- Give a can another owner. -/
  | setOwner (name owner : String)
  deriving DecidableEq, Repr

/-- Why an event is refused. -/
inductive Refusal where
  | toolchainExists
  | toolchainNotActive
  | toolchainUnknown
  | revokedIsFinal
  | unchanged
  | duplicateVersion
  | unauthorized
  | toolchainUnusable
  | dependencyUnusable
  | capacity
  | releaseUnknown
  | recordMismatch
  | alreadySupported
  | ownerUnknown
  | unreviewed
  deriving DecidableEq, Repr

/-- What an event does: the ledger after it, or why it is refused. -/
inductive Outcome where
  | ok (ledger : Ledger)
  | refused (reason : Refusal)
  deriving DecidableEq, Repr

/-- The toolchain record with an id. -/
def findToolchain (l : Ledger) (id : String) : Option ToolchainRec :=
  l.toolchains.find? (fun s => s.id == id)

/-- The release of a can at a version. -/
def findRelease (l : Ledger) (name version : String) : Option CanRec :=
  l.cans.find? (fun p => p.name == name && p.version == version)

/-- Whether a can has a release in the place that a version takes. -/
def taken (l : Ledger) (name version : String) : Bool :=
  l.cans.any (fun p => p.name == name && slot p.version == slot version)

/-- The release that a request names: the one of its version, whatever the build
metadata of either. -/
def findAsked (l : Ledger) (name version : String) : Option CanRec :=
  l.cans.find? (fun p => p.name == name && bare p.version == bare version)

/-- A can's owner. -/
def ownerOf (l : Ledger) (name : String) : Option String :=
  (l.owners.find? (fun o => o.1 == name)).map (·.2)

/-- Whether a status may change from `old` to `new`: never from revoked, and
never to the same status. -/
def transition (old new : Status) : Option Refusal :=
  if old = .revoked then some .revokedIsFinal
  else if old = new then some .unchanged
  else none

/-- Whether a toolchain is listed and active. -/
def toolchainUsable (l : Ledger) (id : String) : Bool :=
  match findToolchain l id with
  | some s => s.status == .active
  | none => false

/-- Whether a dependency's minimum version is a listed, active release checked
against the toolchain. -/
def depUsable (l : Ledger) (toolchain : String) (d : String × String) : Bool :=
  match findAsked l d.1 d.2 with
  | some r => r.state == .active && r.supported.contains toolchain
  | none => false

/-- Whether someone other than `submitter` owns the can. -/
def ownedByOther (l : Ledger) (name submitter : String) : Bool :=
  match ownerOf l name with
  | some o => o != submitter
  | none => false

/-- The new release a publication adds. -/
def newRelease (name version immutable : String) (reviewed : Bool) (toolchain report : String) : CanRec :=
  ⟨name, version, immutable, reviewed, .active, [toolchain], [(toolchain, report)]⟩

/-- Whether a release is the one at `name` and `version`. -/
def isRelease (name version : String) (p : CanRec) : Bool :=
  p.name == name && p.version == version

/-- The ledger after an event, or why the event is refused. Checks run in this
order, and the first that fails is the reason. -/
def apply (l : Ledger) : Event → Outcome
  | .addToolchain s =>
    if (findToolchain l s.id).isSome then .refused .toolchainExists
    else if s.status ≠ .active then .refused .toolchainNotActive
    else .ok { l with toolchains := l.toolchains ++ [s] }
  | .setToolchain id st =>
    match findToolchain l id with
    | none => .refused .toolchainUnknown
    | some s =>
      match transition s.status st with
      | some r => .refused r
      | none => .ok { l with toolchains := l.toolchains.map (fun x => if x.id == id then { x with status := st } else x) }
  | .publish name version immutable reviewed toolchain report submitter deps =>
    if taken l name version then .refused .duplicateVersion
    else if !(l.reviewOptional || reviewed) then .refused .unreviewed
    else if ownedByOther l name submitter then .refused .unauthorized
    else if !toolchainUsable l toolchain then .refused .toolchainUnusable
    else if !deps.all (depUsable l toolchain) then .refused .dependencyUnusable
    else if l.cans.length ≥ maxReleases then .refused .capacity
    else .ok {
      reviewOptional := l.reviewOptional,
      toolchains := l.toolchains,
      cans := l.cans ++ [newRelease name version immutable reviewed toolchain report],
      owners := if (ownerOf l name).isSome then l.owners else l.owners ++ [(name, submitter)] }
  | .attest name version immutable toolchain report deps =>
    match findRelease l name version with
    | none => .refused .releaseUnknown
    | some r =>
      if r.immutable ≠ immutable then .refused .recordMismatch
      else if r.state = .revoked then .refused .revokedIsFinal
      else if r.supported.contains toolchain then .refused .alreadySupported
      else if !toolchainUsable l toolchain then .refused .toolchainUnusable
      else if !deps.all (depUsable l toolchain) then .refused .dependencyUnusable
      else .ok { l with cans := l.cans.map (fun x =>
        if isRelease name version x then
          { x with supported := x.supported ++ [toolchain], reports := x.reports ++ [(toolchain, report)] }
        else x) }
  | .setRelease name version st =>
    match findRelease l name version with
    | none => .refused .releaseUnknown
    | some r =>
      match transition r.state st with
      | some e => .refused e
      | none => .ok { l with cans := l.cans.map (fun x =>
        if isRelease name version x then { x with state := st } else x) }
  | .setOwner name owner =>
    match ownerOf l name with
    | none => .refused .ownerUnknown
    | some o =>
      if o = owner then .refused .unchanged
      else .ok { l with owners := l.owners.map (fun x => if x.1 == name then (name, owner) else x) }

/-- The ledger after each event in turn, or the first refusal. -/
def applyAll (l : Ledger) : List Event → Outcome
  | [] => .ok l
  | e :: rest =>
    match apply l e with
    | .ok l' => applyAll l' rest
    | .refused r => .refused r

end Rack.Ledger
