/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The catalog-acceptance decision of specification sections 7.4 and 12 (S03), and
the policy on yanked and revoked records (F15, S03). rack's
crates/trust follows these definitions; a defect is fixed here first.

The decision works on facts the client computes from a fetched envelope: whether
its key id is the embedded key's and its signature verifies, whether its payload
names the embedded registry, its times, and a digest of each record's immutable
fields. Parsing the bytes into these facts is outside the model.
-/
namespace Rack.Catalog

/-- A record's state in the catalog. -/
inductive Status where
  | active
  | yanked
  | revoked
  deriving DecidableEq, Repr

/-- An SDK record: its id, the digest of its immutable fields (all but its status
and notes), and its status. -/
structure SdkRec where
  id : String
  immutable : String
  status : Status
  deriving DecidableEq, Repr

/-- A package release: its identity, the digest of its immutable fields, its
state, the SDKs it supports, and its proof reports as (SDK, digest and URL). -/
structure PkgRec where
  name : String
  version : String
  immutable : String
  state : Status
  supported : List String
  reports : List (String × String)
  deriving DecidableEq, Repr

/-- The parts of a payload the decision reads. -/
structure Snapshot where
  sequence : Nat
  payloadHash : String
  previousHash : Option String
  sdks : List SdkRec
  packages : List PkgRec
  deriving DecidableEq, Repr

/-- A fetched catalog, as facts about its envelope and payload. Times are seconds. -/
structure Candidate where
  keyMatches : Bool
  signatureValid : Bool
  registryMatches : Bool
  issuedAt : Nat
  expiresAt : Nat
  snapshot : Snapshot
  deriving DecidableEq, Repr

/-- Why a candidate is refused. -/
inductive Reason where
  | wrongKey
  | badSignature
  | wrongRegistry
  | issuedInFuture
  | badLifetime
  | expired
  | rollback
  | equivocation
  | brokenChain
  | sdkRemoved
  | sdkMutated
  | sdkUnrevoked
  | packageRemoved
  | packageMutated
  | packageUnrevoked
  | supportWithdrawn
  deriving DecidableEq, Repr

/-- The decision on a candidate. -/
inductive Verdict where
  | accept
  | reject (reason : Reason)
  deriving DecidableEq, Repr

/-- How far in the future a catalog's issue time may be: five minutes. -/
def futureSkew : Nat := 300

/-- A catalog's lifetime: exactly fourteen days. -/
def lifetime : Nat := 14 * 24 * 60 * 60

/-- The first reason in a list, if any. -/
def firstReason : List (Option Reason) → Option Reason
  | [] => none
  | some r :: _ => some r
  | none :: rest => firstReason rest

/-- What, if anything, a newer snapshot breaks of an older SDK record. -/
def sdkBreak (old : SdkRec) (news : List SdkRec) : Option Reason :=
  match news.find? (fun n => n.id == old.id) with
  | none => some .sdkRemoved
  | some n =>
    if n.immutable ≠ old.immutable then some .sdkMutated
    else if old.status = .revoked ∧ n.status ≠ .revoked then some .sdkUnrevoked
    else none

/-- What, if anything, a newer snapshot breaks of an older package release. -/
def pkgBreak (old : PkgRec) (news : List PkgRec) : Option Reason :=
  match news.find? (fun n => n.name == old.name && n.version == old.version) with
  | none => some .packageRemoved
  | some n =>
    if n.immutable ≠ old.immutable then some .packageMutated
    else if old.state = .revoked ∧ n.state ≠ .revoked then some .packageUnrevoked
    else if ¬ (old.supported.all (fun s => n.supported.contains s)) then some .supportWithdrawn
    else if ¬ (old.reports.all (fun r => n.reports.contains r)) then some .supportWithdrawn
    else none

/-- The first record of `old` that `new` breaks. -/
def preservationBreak (old new : Snapshot) : Option Reason :=
  firstReason (old.sdks.map (fun o => sdkBreak o new.sdks) ++ old.packages.map (fun o => pkgBreak o new.packages))

/-- Acceptance against the highest trusted snapshot, if any (S03). Checks run in
this order, and the first that fails is the reason. -/
def decide (prior : Option Snapshot) (c : Candidate) (now : Nat) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !c.registryMatches then .reject .wrongRegistry
  else if c.issuedAt > now + futureSkew then .reject .issuedInFuture
  else if c.expiresAt ≠ c.issuedAt + lifetime then .reject .badLifetime
  else if now ≥ c.expiresAt then .reject .expired
  else match prior with
    | none => .accept
    | some t =>
      if c.snapshot.sequence < t.sequence then .reject .rollback
      else if c.snapshot.sequence = t.sequence then
        (if c.snapshot.payloadHash = t.payloadHash then .accept else .reject .equivocation)
      else if c.snapshot.sequence = t.sequence + 1 ∧ c.snapshot.previousHash ≠ some t.payloadHash then
        .reject .brokenChain
      else match preservationBreak t c.snapshot with
        | some r => .reject r
        | none => .accept

/-- The trusted snapshot after a decision: the candidate's if accepted, else the
same as before. -/
def step (prior : Option Snapshot) (c : Candidate) (now : Nat) : Option Snapshot :=
  match decide prior c now with
  | .accept => some c.snapshot
  | .reject _ => prior

/-- How a record is to be used: for a new lock or install, or from a lock made
when the record had the given state. -/
inductive Use where
  | fresh
  | locked (lockedState : Status)
  deriving DecidableEq, Repr

/-- Whether a record may be used, by its state in the latest catalog. -/
inductive UseVerdict where
  | allow
  | allowWithWarning
  | rejectYanked
  | rejectRevoked
  | rejectUnknown
  deriving DecidableEq, Repr

/-- The policy of F15 and S03: a revoked record is never used; a yanked one only
from a lock made while it was active, with a warning; an unknown one never. -/
def usable (current : Option Status) (use : Use) : UseVerdict :=
  match current with
  | none => .rejectUnknown
  | some .revoked => .rejectRevoked
  | some .active => .allow
  | some .yanked =>
    match use with
    | .locked .active => .allowWithWarning
    | _ => .rejectYanked

end Rack.Catalog
