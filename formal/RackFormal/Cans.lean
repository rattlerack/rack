/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The list of cans of specification section 7.4: a third signed list beside the catalog, of the releases
that a rack from before it could not take. `split` says which releases the catalog lists and which this
list does, `decide` whether a client takes one with the catalog and the platform list it has accepted, and
`whole` what a client then has. rack's crates/trust and crates/publish follow these definitions; a defect is
fixed here first.

A rack that knows no such list reads the catalog alone, so all that the catalog lists has to be of use to
it: a can under a licence that it knows, whose files it takes, and whose dependencies it finds.
-/
import RackFormal.Catalog
import RackFormal.Dependencies
import RackFormal.Licences
import RackFormal.Platforms

namespace Rack.Cans

open Rack.Catalog (Snapshot CanRec canBreak)
open Rack.Dependencies (Crate)
open Rack.Platforms (Proof isFile)

/-! ## The place of a release -/

/-- A release, by what decides its place: what it asks for, and its licence. Neither ever changes. -/
structure Release where
  crate : Crate
  licence : Licences.Expr
  deriving DecidableEq, Repr

/-- What the catalog and the list beside it have. -/
structure Places where
  catalog : List Release
  beside : List Release
  deriving DecidableEq, Repr

/-- Whether the catalog lists a release, after those already in it: its licence is one of the first by
itself, and the catalog has each release that it asks for where the registry gives it. What its tests alone
need is not asked for there. -/
def early (catalog : List Release) (r : Release) : Bool :=
  Licences.isFirst r.licence &&
  (Dependencies.asks .registry r.crate).all (fun d => (Dependencies.release (catalog.map (·.crate)) d).isSome)

/-- Puts one more release in its place. -/
def place (p : Places) (r : Release) : Places :=
  if early p.catalog r then { p with catalog := p.catalog ++ [r] } else { p with beside := p.beside ++ [r] }

/-- The place of every release, in the order in which they were published. -/
def split (rs : List Release) : Places := rs.foldl place ⟨[], []⟩

/-! ## Whether a client takes a list -/

/-- The parts of a list of cans that the decision reads. `catalogHash` is the digest of the payload of the
catalog it stands beside, whose sequence it has; `owners` are (can, GitHub login); `proofs` are those on the
platforms that the catalog does not speak of, which the platform list cannot name. -/
structure Listing where
  sequence : Nat
  payloadHash : String
  previousHash : Option String
  catalogHash : String
  cans : List CanRec
  owners : List (String × String)
  proofs : List Proof
  deriving DecidableEq, Repr

/-- A fetched list, as facts about its envelope and payload. `reviewOptional` is the trust root's word. -/
structure Candidate where
  keyMatches : Bool
  signatureValid : Bool
  registryMatches : Bool
  reviewOptional : Bool
  listing : Listing
  deriving DecidableEq, Repr

/-- Why a list is refused. -/
inductive Reason where
  | wrongKey
  | badSignature
  | wrongRegistry
  | otherCatalog
  | unreviewed
  | listedTwice
  | otherOwner
  | unlistedToolchain
  | unlistedRelease
  | rollback
  | equivocation
  | brokenChain
  | canBroken (why : Catalog.Reason)
  | proofWithdrawn
  deriving DecidableEq, Repr

/-- The decision on a list of cans. -/
inductive Verdict where
  | accept
  | reject (reason : Reason)
  deriving DecidableEq, Repr

/-- Whether two records are of one release. -/
def same (a b : CanRec) : Bool := a.name == b.name && a.version == b.version

/-- Whether the owners of two lists agree on every can that both have. -/
def agree (a b : List (String × String)) : Bool :=
  a.all (fun x => b.all (fun y => x.1 != y.1 || x.2 == y.2))

/-- Whether the list has the release of a proof, and the platform list the file it was made with. -/
def proofListed (cans : List CanRec) (files : List Platforms.File) (p : Proof) : Bool :=
  cans.any (fun r => r.name == p.name && r.version == p.version) && files.any (isFile p.toolchain p.platform)

/-- The first thing of `old` that `new` breaks: a release, or else a proof that is not in it. -/
def preservationBreak (old new : Listing) : Option Reason :=
  match old.cans.findSome? (fun r => canBreak r new.cans) with
  | some r => some (.canBroken r)
  | none => if old.proofs.all (fun p => new.proofs.contains p) then none else some .proofWithdrawn

/-- Whether a client takes a list of cans, beside the catalog, with its owners, and the platform list that it
has just accepted, and against the newest list it took before, if any. Checks run in this order, and the
first that fails is the reason. -/
def decide (prior : Option Listing) (catalog : Snapshot) (owners : List (String × String)) (files : List Platforms.File) (c : Candidate) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !c.registryMatches then .reject .wrongRegistry
  else if c.listing.sequence ≠ catalog.sequence ∨ c.listing.catalogHash ≠ catalog.payloadHash then .reject .otherCatalog
  else if !(c.reviewOptional || c.listing.cans.all (·.reviewed)) then .reject .unreviewed
  else if c.listing.cans.any (fun r => catalog.cans.any (same r)) then .reject .listedTwice
  else if !agree c.listing.owners owners then .reject .otherOwner
  else if !c.listing.cans.all (fun r => r.supported.all (fun id => catalog.toolchains.any (fun t => t.id == id))) then .reject .unlistedToolchain
  else if !c.listing.proofs.all (proofListed c.listing.cans files) then .reject .unlistedRelease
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

/-- The releases that a client has of a catalog and the list beside it, which it reads as one. -/
def whole (catalog : Snapshot) (l : Listing) : List CanRec := catalog.cans ++ l.cans

end Rack.Cans
