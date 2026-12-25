/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The platform list of specification section 7.4: a second signed list beside the catalog, which
gives each toolchain's file for each platform, and the releases whose proofs passed on a platform.
`decide` is whether a client takes one with the catalog it has accepted, `fileUse` whether a
platform's file may be used, and `apply` the registry's step for each event that changes the
list. rack's crates/trust and crates/publish follow these definitions; a defect is fixed here first.

The catalog's own decision (`Rack.Catalog.decide`) comes first and is unchanged by this one: a
rack that knows no platform list takes the catalog alone. A platform is a name and nothing more
here, so one that a client does not know is kept and checked like any other.
-/
import RackFormal.Catalog
import RackFormal.Ledger

namespace Rack.Platforms

open Rack.Catalog (Status Snapshot Use UseVerdict usable)

/-- One toolchain's file for one platform: the digest of its immutable fields (all but its status
and notes), and its status. -/
structure File where
  toolchain : String
  platform : String
  immutable : String
  status : Status
  deriving DecidableEq, Repr

/-- That a release's proofs passed with a toolchain on a platform, with the report's digest and URL. -/
structure Proof where
  name : String
  version : String
  toolchain : String
  platform : String
  report : String
  deriving DecidableEq, Repr

/-- The parts of a platform list the decision reads. `catalogHash` is the digest of the payload of
the catalog it stands beside, whose sequence it has. -/
structure Listing where
  sequence : Nat
  payloadHash : String
  previousHash : Option String
  catalogHash : String
  files : List File
  proofs : List Proof
  deriving DecidableEq, Repr

/-- A fetched platform list, as facts about its envelope and payload. -/
structure Candidate where
  keyMatches : Bool
  signatureValid : Bool
  registryMatches : Bool
  listing : Listing
  deriving DecidableEq, Repr

/-- Why a platform list is refused. -/
inductive Reason where
  | wrongKey
  | badSignature
  | wrongRegistry
  | otherCatalog
  | unlistedToolchain
  | unlistedRelease
  | rollback
  | equivocation
  | brokenChain
  | fileRemoved
  | fileMutated
  | fileUnrevoked
  | proofWithdrawn
  deriving DecidableEq, Repr

/-- The decision on a platform list. -/
inductive Verdict where
  | accept
  | reject (reason : Reason)
  deriving DecidableEq, Repr

/-- Whether a file is the one of `toolchain` for `platform`. -/
def isFile (toolchain platform : String) (f : File) : Bool :=
  f.toolchain == toolchain && f.platform == platform

/-- Whether the catalog lists the toolchain of a file. -/
def fileListed (s : Snapshot) (f : File) : Bool :=
  s.toolchains.any (fun t => t.id == f.toolchain)

/-- Whether the catalog lists the release of a proof, and the list the file it was made with. -/
def proofListed (s : Snapshot) (files : List File) (p : Proof) : Bool :=
  s.cans.any (fun r => r.name == p.name && r.version == p.version) &&
  files.any (isFile p.toolchain p.platform)

/-- What, if anything, a newer list breaks of an older one's file. -/
def fileBreak (old : File) (news : List File) : Option Reason :=
  match news.find? (isFile old.toolchain old.platform) with
  | none => some .fileRemoved
  | some n =>
    if n.immutable ≠ old.immutable then some .fileMutated
    else if old.status = .revoked ∧ n.status ≠ .revoked then some .fileUnrevoked
    else none

/-- The first thing of `old` that `new` breaks: a file, or else a proof that is not in it. -/
def preservationBreak (old new : Listing) : Option Reason :=
  match old.files.findSome? (fun f => fileBreak f new.files) with
  | some r => some r
  | none => if old.proofs.all (fun p => new.proofs.contains p) then none else some .proofWithdrawn

/-- Whether a client takes a platform list, beside the catalog it has just accepted and against the
newest list it took before, if any. Checks run in this order, and the first that fails is
the reason. -/
def decide (prior : Option Listing) (catalog : Snapshot) (c : Candidate) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !c.registryMatches then .reject .wrongRegistry
  else if c.listing.sequence ≠ catalog.sequence ∨ c.listing.catalogHash ≠ catalog.payloadHash then .reject .otherCatalog
  else if !c.listing.files.all (fileListed catalog) then .reject .unlistedToolchain
  else if !c.listing.proofs.all (proofListed catalog c.listing.files) then .reject .unlistedRelease
  else match prior with
    | none => .accept
    | some t =>
      if c.listing.sequence < t.sequence then .reject .rollback
      else if c.listing.sequence = t.sequence then
        (if c.listing.payloadHash = t.payloadHash then .accept else .reject .equivocation)
      else if c.listing.sequence = t.sequence + 1 ∧ c.listing.previousHash ≠ some t.payloadHash then
        .reject .brokenChain
      else match preservationBreak t c.listing with
        | some r => .reject r
        | none => .accept

/-- The state of a toolchain's file: withdrawn as far as the toolchain is, or the file alone. -/
def worse : Status → Status → Status
  | .revoked, _ => .revoked
  | _, .revoked => .revoked
  | .yanked, _ => .yanked
  | _, .yanked => .yanked
  | .active, .active => .active

/-- Whether a platform's file of a toolchain may be used, by the catalog's state of the toolchain and
the list's of the file. A toolchain that has none for the platform is unknown there. -/
def fileUse (toolchain file : Option Status) (use : Use) : UseVerdict :=
  match toolchain, file with
  | some t, some f => usable (some (worse t f)) use
  | _, _ => .rejectUnknown

/-! ## The registry's step -/

/-- What the registry holds of platforms. -/
structure Records where
  files : List File
  proofs : List Proof
  deriving DecidableEq, Repr

/-- A change the maintainer makes. -/
inductive Event where
  /-- Add a toolchain's file for a platform, which must be active. -/
  | addFile (file : File)
  /-- Yank, restore or revoke one platform's file. -/
  | setFile (toolchain platform : String) (status : Status)
  /-- Say that a release's proofs passed on a platform. -/
  | prove (proof : Proof)
  deriving DecidableEq, Repr

/-- Why an event is refused. -/
inductive Refusal where
  | platformUnknown
  | toolchainUnknown
  | fileExists
  | fileNotActive
  | fileUnknown
  | revokedIsFinal
  | unchanged
  | releaseUnknown
  | releaseRevoked
  | fileUnusable
  | alreadyProved
  deriving DecidableEq, Repr

/-- What an event does: the records after it, or why it is refused. -/
inductive Outcome where
  | ok (records : Records)
  | refused (reason : Refusal)
  deriving DecidableEq, Repr

/-- A file with a new status, when it is the one of `toolchain` for `platform`. A revoked one stays as it is. -/
def setStatus (toolchain platform : String) (st : Status) (f : File) : File :=
  if isFile toolchain platform f && f.status != .revoked then { f with status := st } else f

/-- The records after an event, or why it is refused. `known` are the platforms that this registry
publishes for: a client takes any name, so a mistyped one is refused here or nowhere. -/
def apply (known : List String) (l : Ledger.Ledger) (r : Records) : Event → Outcome
  | .addFile f =>
    if !known.contains f.platform then .refused .platformUnknown
    else if (Ledger.findToolchain l f.toolchain).isNone then .refused .toolchainUnknown
    else if r.files.any (isFile f.toolchain f.platform) then .refused .fileExists
    else if f.status ≠ .active then .refused .fileNotActive
    else .ok { r with files := r.files ++ [f] }
  | .setFile toolchain platform st =>
    match r.files.find? (isFile toolchain platform) with
    | none => .refused .fileUnknown
    | some f =>
      if f.status = .revoked then .refused .revokedIsFinal
      else if f.status = st then .refused .unchanged
      else .ok { r with files := r.files.map (setStatus toolchain platform st) }
  | .prove p =>
    match Ledger.findRelease l p.name p.version with
    | none => .refused .releaseUnknown
    | some c =>
      if c.state = .revoked then .refused .releaseRevoked
      else match Ledger.findToolchain l p.toolchain, r.files.find? (isFile p.toolchain p.platform) with
        | some t, some f =>
          if worse t.status f.status ≠ .active then .refused .fileUnusable
          else if r.proofs.any (fun q => q.name == p.name && q.version == p.version && q.toolchain == p.toolchain && q.platform == p.platform) then
            .refused .alreadyProved
          else .ok { r with proofs := r.proofs ++ [p] }
        | _, _ => .refused .fileUnusable

end Rack.Platforms
