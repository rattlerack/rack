/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The registry's catalog state (specification sections 7.3, 7.4, 8.5 and 9,
"Can state", F14 and F15): the ledger of SDK records, can releases and
owners that the maintainer's commands change, one event at a time, and from
which every catalog snapshot is generated. rack's crates/publish
follows these definitions; a defect is fixed here first.

The records are the catalog model's (`Rack.Catalog.SdkRec` and `CanRec`), so
that the laws can say, in the client's own terms, that no event breaks what a
client checks of a newer catalog. Whether a submission's bytes, licence, files,
proof report and uploaded assets pass review is decided before an event is
made, on the files themselves; the ledger decides what depends on its records:
duplicates, ownership, SDK and dependency status, and capacity.
-/
import RackFormal.Catalog

namespace Rack.Ledger

open Rack.Catalog

/-- The most can releases a catalog may list (section 7.4). -/
def maxReleases : Nat := 500

/-- The registry's records: SDKs, can releases, and each can's owner
as (can, GitHub login). `reviewOptional` is the registry's configuration: whether
it takes a release that nobody but its author and the maintainer reviewed. -/
structure Ledger where
  reviewOptional : Bool
  sdks : List SdkRec
  cans : List CanRec
  owners : List (String × String)
  deriving DecidableEq, Repr

/-- A change the maintainer makes. -/
inductive Event where
  /-- Add an SDK record, which must be active. -/
  | addSdk (sdk : SdkRec)
  /-- Yank, restore or revoke an SDK. -/
  | setSdk (id : String) (status : Status)
  /-- Catalogue a release checked against one SDK, with that SDK's proof
  report, submitted by `submitter`, whose release depends on `deps` as
  (can, minimum version); `reviewed` says whether a second person reviewed it. -/
  | publish (name version immutable : String) (reviewed : Bool) (sdk report submitter : String) (deps : List (String × String))
  /-- Add a checked SDK and its proof report to a release. -/
  | attest (name version immutable sdk report : String) (deps : List (String × String))
  /-- Yank, restore or revoke a release. -/
  | setRelease (name version : String) (state : Status)
  /-- Give a can another owner. -/
  | setOwner (name owner : String)
  deriving DecidableEq, Repr

/-- Why an event is refused. -/
inductive Refusal where
  | sdkExists
  | sdkNotActive
  | sdkUnknown
  | revokedIsFinal
  | unchanged
  | duplicateVersion
  | unauthorized
  | sdkUnusable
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

/-- The SDK record with an id. -/
def findSdk (l : Ledger) (id : String) : Option SdkRec :=
  l.sdks.find? (fun s => s.id == id)

/-- The release of a can at a version. -/
def findRelease (l : Ledger) (name version : String) : Option CanRec :=
  l.cans.find? (fun p => p.name == name && p.version == version)

/-- A can's owner. -/
def ownerOf (l : Ledger) (name : String) : Option String :=
  (l.owners.find? (fun o => o.1 == name)).map (·.2)

/-- Whether a status may change from `old` to `new`: never from revoked, and
never to the same status. -/
def transition (old new : Status) : Option Refusal :=
  if old = .revoked then some .revokedIsFinal
  else if old = new then some .unchanged
  else none

/-- Whether an SDK is listed and active. -/
def sdkUsable (l : Ledger) (id : String) : Bool :=
  match findSdk l id with
  | some s => s.status == .active
  | none => false

/-- Whether a dependency's minimum version is a listed, active release checked
against the SDK. -/
def depUsable (l : Ledger) (sdk : String) (d : String × String) : Bool :=
  match findRelease l d.1 d.2 with
  | some r => r.state == .active && r.supported.contains sdk
  | none => false

/-- Whether someone other than `submitter` owns the can. -/
def ownedByOther (l : Ledger) (name submitter : String) : Bool :=
  match ownerOf l name with
  | some o => o != submitter
  | none => false

/-- The new release a publication adds. -/
def newRelease (name version immutable : String) (reviewed : Bool) (sdk report : String) : CanRec :=
  ⟨name, version, immutable, reviewed, .active, [sdk], [(sdk, report)]⟩

/-- Whether a release is the one at `name` and `version`. -/
def isRelease (name version : String) (p : CanRec) : Bool :=
  p.name == name && p.version == version

/-- The ledger after an event, or why the event is refused. Checks run in this
order, and the first that fails is the reason. -/
def apply (l : Ledger) : Event → Outcome
  | .addSdk s =>
    if (findSdk l s.id).isSome then .refused .sdkExists
    else if s.status ≠ .active then .refused .sdkNotActive
    else .ok { l with sdks := l.sdks ++ [s] }
  | .setSdk id st =>
    match findSdk l id with
    | none => .refused .sdkUnknown
    | some s =>
      match transition s.status st with
      | some r => .refused r
      | none => .ok { l with sdks := l.sdks.map (fun x => if x.id == id then { x with status := st } else x) }
  | .publish name version immutable reviewed sdk report submitter deps =>
    if (findRelease l name version).isSome then .refused .duplicateVersion
    else if !(l.reviewOptional || reviewed) then .refused .unreviewed
    else if ownedByOther l name submitter then .refused .unauthorized
    else if !sdkUsable l sdk then .refused .sdkUnusable
    else if !deps.all (depUsable l sdk) then .refused .dependencyUnusable
    else if l.cans.length ≥ maxReleases then .refused .capacity
    else .ok {
      reviewOptional := l.reviewOptional,
      sdks := l.sdks,
      cans := l.cans ++ [newRelease name version immutable reviewed sdk report],
      owners := if (ownerOf l name).isSome then l.owners else l.owners ++ [(name, submitter)] }
  | .attest name version immutable sdk report deps =>
    match findRelease l name version with
    | none => .refused .releaseUnknown
    | some r =>
      if r.immutable ≠ immutable then .refused .recordMismatch
      else if r.state = .revoked then .refused .revokedIsFinal
      else if r.supported.contains sdk then .refused .alreadySupported
      else if !sdkUsable l sdk then .refused .sdkUnusable
      else if !deps.all (depUsable l sdk) then .refused .dependencyUnusable
      else .ok { l with cans := l.cans.map (fun x =>
        if isRelease name version x then
          { x with supported := x.supported ++ [sdk], reports := x.reports ++ [(sdk, report)] }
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
