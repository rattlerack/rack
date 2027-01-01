/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The list of cans of specification section 7.4: a third signed list beside the catalog, of the releases
that a rack from before it could not take. `split` says which releases the catalog lists and which this
list does, with the oldest rack that can use each of these; `read` what a rack reads of such a list, `decide` whether a client takes one with the catalog and the platform list it has accepted, and
`whole` what a client then has. rack's crates/trust and crates/publish follow these definitions; a defect is
fixed here first.

A rack that knows no such list reads the catalog alone, so all that the catalog lists has to be of use to
it: a can whose versions it reads, under a licence that it knows, whose files it takes, and whose dependencies it finds.
-/
import RackFormal.Catalog
import RackFormal.Dependencies
import RackFormal.Licences
import RackFormal.Platforms

namespace Rack.Cans

open Rack.Catalog (Snapshot CanRec canBreak)
open Rack.Dependencies (Crate)
open Rack.Project (Request Version)
open Rack.Platforms (Proof isFile)

/-! ## The place of a release -/

/-- A file of terms in a can, such as a licence or a notice, by the racks that take a can with it. One in a can with a build
script is taken by every rack that knows such cans. -/
inductive TermsFile where
  /-- LICENSE or NOTICE: every rack takes it. -/
  | always
  /-- Another licence file, such as LICENSE-MIT or COPYING: a rack that knows the list takes it. -/
  | withTheList
  /-- One by another name, such as THIRD_PARTY.md, or in a folder of them: only a rack that takes all such files does. -/
  | later
  deriving DecidableEq, Repr

/-- Whether the record of a release names the kind `terms`, which says that a can has files of terms that a rack from before that
kind may not take. Without it, a can under one of the first licences by itself may be for a rack from before the list. -/
def namesTerms (licence : Licences.Expr) (files : List TermsFile) : Bool :=
  files.any (fun f => match f with
    | .always => false
    | .withTheList => Licences.isFirst licence
    | .later => true)

/-- A release, by what decides its place: what it asks for, its licence, its files of terms, and whether a rack from before the list
reads every version in its record, its own and those that it asks for. Such a rack takes three numbers of nine
digits at the most, and refuses a whole catalog in which one is a pre-release, has build metadata or is longer.
Nor does it read a record that names another kind of can that came later, such as one of several programs.
`needs` is the oldest rack that can use what the release itself has. None of these ever changes. -/
structure Release where
  crate : Crate
  licence : Licences.Expr
  terms : List TermsFile
  readable : Bool
  needs : Version
  deriving DecidableEq, Repr

/-- What the catalog and the list beside it have, there each with the oldest rack that can use it. -/
structure Places where
  catalog : List Release
  beside : List (Release × Version)
  deriving DecidableEq, Repr

/-- Whether the catalog lists a release, after those already in it: its licence is one of the first by
itself, such a rack takes its files of terms and reads its versions, and the catalog has each release that it asks for where the registry gives it. What its tests alone
need is not asked for there. -/
def early (catalog : List Release) (r : Release) : Bool :=
  Licences.isFirst r.licence && !namesTerms r.licence r.terms && r.readable &&
  (Dependencies.asks .registry r.crate).all (fun d => (Dependencies.release (catalog.map (·.crate)) d).isSome)

/-- The release of the list that a request names, with the rack that it needs. -/
def besideOf (beside : List (Release × Version)) (d : Request) : Option (Release × Version) :=
  beside.find? (fun x => x.1.crate.name = d.name && x.1.crate.version = d.version)

/-- The oldest rack that can use what each of these requests names, and `v`. -/
def needsOf (beside : List (Release × Version)) (v : Version) : List Request → Version
  | [] => v
  | d :: rest =>
    match besideOf beside d with
    | none => needsOf beside v rest
    | some x => x.2.max (needsOf beside v rest)

/-- Puts one more release in its place. One in the list needs the newest of the racks that it and the releases
that it asks for need. -/
def place (p : Places) (r : Release) : Places :=
  if early p.catalog r then { p with catalog := p.catalog ++ [r] }
  else { p with beside := p.beside ++ [(r, needsOf p.beside r.needs (Dependencies.asks .registry r.crate))] }

/-- The place of every release, in the order in which they were published. -/
def split (rs : List Release) : Places := rs.foldl place ⟨[], []⟩

/-! ## What a rack reads of a list -/

/-- What every record of the list says before all else, to every rack: which release it is, and the oldest rack
that can use it. -/
structure Need where
  name : String
  version : String
  rack : Version
  deriving DecidableEq, Repr

/-- A record of a list as a rack finds it: what it says first, and the record, or none where it is not of a form
that this rack knows. -/
structure Entry where
  need : Need
  can : Option CanRec
  deriving DecidableEq, Repr

/-- Whether a rack is older than the oldest that can use a release. -/
def Need.later (own : Version) (n : Need) : Bool := !n.rack.le own

/-- What the rack `own` reads of a list: the records of the releases that it can use, or nothing where one of them
is not of its form. Of a release that needs a later rack it looks at no more than that. -/
def read (own : Version) : List Entry → Option (List CanRec)
  | [] => some []
  | e :: rest =>
    if e.need.later own then read own rest
    else
      match e.can, read own rest with
      | some c, some cs => some (c :: cs)
      | _, _ => none

/-! ## Whether a client takes a list -/

/-- The parts of a list of cans that the decision reads. `catalogHash` is the digest of the payload of the
catalog it stands beside, whose sequence it has; `owners` are (can, GitHub login); `proofs` are those on the
platforms that the catalog does not speak of, which the platform list cannot name. `needs` are what all of its
records say first, and `cans` those that this rack reads. -/
structure Listing where
  sequence : Nat
  payloadHash : String
  previousHash : Option String
  catalogHash : String
  cans : List CanRec
  needs : List Need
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
  | needChanged
  | proofWithdrawn
  deriving DecidableEq, Repr

/-- The decision on a list of cans. -/
inductive Verdict where
  | accept
  | reject (reason : Reason)
  deriving DecidableEq, Repr

/-- Whether a release of the list takes the place of one of the catalog's. -/
def Need.takes (n : Need) (c : CanRec) : Bool := n.name == c.name && Catalog.slot n.version == Catalog.slot c.version

/-- Whether the owners of two lists agree on every can that both have. -/
def agree (a b : List (String × String)) : Bool :=
  a.all (fun x => b.all (fun y => x.1 != y.1 || x.2 == y.2))

/-- Whether the list has the release of a proof, and the platform list the file it was made with. -/
def proofListed (cans : List CanRec) (files : List Platforms.File) (p : Proof) : Bool :=
  cans.any (fun r => r.name == p.name && r.version == p.version) && files.any (isFile p.toolchain p.platform)

/-- The first thing of `old` that `new` breaks: a release that this rack reads, or else one that is gone or that needs
another rack than it did, or else a proof that is not in it. -/
def preservationBreak (old new : Listing) : Option Reason :=
  match old.cans.findSome? (fun r => canBreak r new.cans) with
  | some r => some (.canBroken r)
  | none =>
    if !old.needs.all (fun n => new.needs.contains n) then some .needChanged
    else if old.proofs.all (fun p => new.proofs.contains p) then none else some .proofWithdrawn

/-- Whether a client takes a list of cans, beside the catalog, with its owners, and the platform list that it
has just accepted, and against the newest list it took before, if any. Checks run in this order, and the
first that fails is the reason. -/
def decide (prior : Option Listing) (catalog : Snapshot) (owners : List (String × String)) (files : List Platforms.File) (c : Candidate) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !c.registryMatches then .reject .wrongRegistry
  else if c.listing.sequence ≠ catalog.sequence ∨ c.listing.catalogHash ≠ catalog.payloadHash then .reject .otherCatalog
  else if !(c.reviewOptional || c.listing.cans.all (·.reviewed)) then .reject .unreviewed
  else if c.listing.needs.any (fun n => catalog.cans.any n.takes) then .reject .listedTwice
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
