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

/-- A toolchain record: its id, the digest of its immutable fields (all but its status
and notes), and its status. -/
structure ToolchainRec where
  id : String
  immutable : String
  status : Status
  deriving DecidableEq, Repr

/-- A can release: its identity, the digest of its immutable fields, whether
someone other than its author and the maintainer reviewed it, its state, the
toolchains it supports, and its proof reports as (toolchain, digest and URL). -/
structure CanRec where
  name : String
  version : String
  immutable : String
  reviewed : Bool
  state : Status
  supported : List String
  reports : List (String × String)
  deriving DecidableEq, Repr

/-- A version without its build metadata, which begins at the first plus sign and
has no part in what a request takes. -/
def bare (version : String) : String := String.ofList (version.toList.takeWhile (· != '+'))

/-- The place that a version takes among a can's: no two may differ in build
metadata alone, which nobody could ask for apart, nor in the case of letters alone,
which name one folder on some computers. -/
def slot (version : String) : String := (bare version).toLower

/-- The parts of a payload the decision reads. -/
structure Snapshot where
  sequence : Nat
  payloadHash : String
  previousHash : Option String
  toolchains : List ToolchainRec
  cans : List CanRec
  deriving DecidableEq, Repr

/-- A fetched catalog, as facts about its envelope and payload. Times are seconds.
`reviewOptional` is the trust root's word, not the catalog's: whether the registry
may list a release that nobody but its author and the maintainer reviewed. -/
structure Candidate where
  keyMatches : Bool
  signatureValid : Bool
  registryMatches : Bool
  reviewOptional : Bool
  issuedAt : Nat
  snapshot : Snapshot
  deriving DecidableEq, Repr

/-- Why a candidate is refused. -/
inductive Reason where
  | wrongKey
  | badSignature
  | wrongRegistry
  | issuedInFuture
  | unreviewed
  | rollback
  | equivocation
  | brokenChain
  | toolchainRemoved
  | toolchainMutated
  | toolchainUnrevoked
  | canRemoved
  | canMutated
  | canUnrevoked
  | supportWithdrawn
  deriving DecidableEq, Repr

/-- The decision on a candidate. -/
inductive Verdict where
  | accept
  | reject (reason : Reason)
  deriving DecidableEq, Repr

/-- How far in the future a catalog's issue time may be: five minutes. -/
def futureSkew : Nat := 300

/-- How long after its issue a catalog is old: ninety days. -/
def oldAfter : Nat := 90 * 24 * 60 * 60

/-- Whether a catalog issued at `issuedAt` is old at `now`, which its user is told. It decides
nothing: `decide` and `usable` do not read it. -/
def old (issuedAt now : Nat) : Bool := now > issuedAt + oldAfter

/-- The first reason in a list, if any. -/
def firstReason : List (Option Reason) → Option Reason
  | [] => none
  | some r :: _ => some r
  | none :: rest => firstReason rest

/-- What, if anything, a newer snapshot breaks of an older toolchain record. -/
def toolchainBreak (old : ToolchainRec) (news : List ToolchainRec) : Option Reason :=
  match news.find? (fun n => n.id == old.id) with
  | none => some .toolchainRemoved
  | some n =>
    if n.immutable ≠ old.immutable then some .toolchainMutated
    else if old.status = .revoked ∧ n.status ≠ .revoked then some .toolchainUnrevoked
    else none

/-- What, if anything, a newer snapshot breaks of an older can release. -/
def canBreak (old : CanRec) (news : List CanRec) : Option Reason :=
  match news.find? (fun n => n.name == old.name && n.version == old.version) with
  | none => some .canRemoved
  | some n =>
    if n.immutable ≠ old.immutable then some .canMutated
    else if old.state = .revoked ∧ n.state ≠ .revoked then some .canUnrevoked
    else if ¬ (old.supported.all (fun s => n.supported.contains s)) then some .supportWithdrawn
    else if ¬ (old.reports.all (fun r => n.reports.contains r)) then some .supportWithdrawn
    else none

/-- The first record of `old` that `new` breaks. -/
def preservationBreak (old new : Snapshot) : Option Reason :=
  firstReason (old.toolchains.map (fun o => toolchainBreak o new.toolchains) ++ old.cans.map (fun o => canBreak o new.cans))

/-- Whether every release a candidate lists has the review its registry asks for. -/
def reviewHolds (c : Candidate) : Bool :=
  c.reviewOptional || c.snapshot.cans.all (·.reviewed)

/-- Acceptance against the highest trusted snapshot, if any (S03). Checks run in
this order, and the first that fails is the reason. -/
def decide (prior : Option Snapshot) (c : Candidate) (now : Nat) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !c.registryMatches then .reject .wrongRegistry
  else if c.issuedAt > now + futureSkew then .reject .issuedInFuture
  else if !reviewHolds c then .reject .unreviewed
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
