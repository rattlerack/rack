/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The index of cans (specification sections 8.4 and 8.5): what a run does so that
the registry has what the index says, and who may change a can's entry in the
index; and what is done next about a pull request. rack's crates/publish follows these definitions; a defect is fixed here
first.

The index says what should be and the registry's ledger records what is, so
both are one kind of listing here: releases, each with its source and state,
and each can's owner. A release's source is its repository, folder, commit and
archive digest, taken as one value. Fetching a source, the publication policy,
the build and a second person's review are outside this decision: the ledger's
own (`Rack.Ledger.apply`) still takes or refuses each event.
-/
import RackFormal.Catalog

namespace Rack.Index

open Rack.Catalog (Status)

/-- A version of a can: where its source is, and its state. -/
structure Release where
  name : String
  version : String
  source : String
  state : Status
  deriving DecidableEq, Repr

/-- What the index asks for, or what the registry has. An owner is (can, GitHub
login). -/
structure Listing where
  releases : List Release
  owners : List (String × String)
  deriving DecidableEq, Repr

/-- One thing to do to the registry. -/
inductive Step where
  /-- Give a can another owner. -/
  | setOwner (name owner : String)
  /-- Yank, restore or revoke a release. -/
  | setState (name version : String) (state : Status)
  /-- Build a version from its source and publish it, as its owner's. -/
  | publish (release : Release) (owner : String)
  deriving DecidableEq, Repr

/-- Why the index cannot be followed. -/
inductive Refusal where
  /-- The index lists a version twice. -/
  | repeated (name version : String)
  /-- The index lists a version of a can that it gives no owner. -/
  | ownerless (name : String)
  /-- A published version is not in the index. -/
  | dropped (name version : String)
  /-- A published version's source is another in the index. -/
  | changed (name version : String)
  /-- A revoked version is not revoked in the index. -/
  | restored (name version : String)
  deriving DecidableEq, Repr

/-- What a run does. -/
inductive Plan where
  | steps (todo : List Step)
  | refused (why : Refusal)
  deriving DecidableEq, Repr

/-- The release of a can at a version. -/
def find (l : List Release) (name version : String) : Option Release :=
  l.find? (fun p => p.name == name && p.version == version)

/-- A can's owner. -/
def ownerOf (owners : List (String × String)) (name : String) : Option String :=
  (owners.find? (fun o => o.1 == name)).map (·.2)

/-- The first version listed twice. -/
def firstRepeated : List Release → Option Refusal
  | [] => none
  | p :: rest => if (find rest p.name p.version).isSome then some (.repeated p.name p.version) else firstRepeated rest

/-- What the index may not say of a published release. -/
def releaseProblem (index : List Release) (p : Release) : Option Refusal :=
  match find index p.name p.version with
  | none => some (.dropped p.name p.version)
  | some w =>
    if w.source ≠ p.source then some (.changed p.name p.version)
    else if p.state = .revoked ∧ w.state ≠ .revoked then some (.restored p.name p.version)
    else none

/-- Why the index cannot be followed, if it cannot. -/
def problem (index registry : Listing) : Option Refusal :=
  match firstRepeated index.releases with
  | some r => some r
  | none =>
    match index.releases.find? (fun w => (ownerOf index.owners w.name).isNone) with
    | some w => some (.ownerless w.name)
    | none => registry.releases.findSome? (releaseProblem index.releases)

/-- The change of owner a can needs. -/
def ownerStep (index : List (String × String)) (o : String × String) : Option Step :=
  match ownerOf index o.1 with
  | none => none
  | some n => if n = o.2 then none else some (.setOwner o.1 n)

/-- The change of state a published release needs. -/
def stateStep (index : List Release) (p : Release) : Option Step :=
  match find index p.name p.version with
  | none => none
  | some w => if w.state = p.state then none else some (.setState p.name p.version w.state)

/-- The publication a version of the index needs: one that is active there and
not published. A version withdrawn before it was published never is. -/
def publishStep (owners : List (String × String)) (registry : List Release) (w : Release) : Option Step :=
  if w.state = .active ∧ (find registry w.name w.version).isNone then
    (ownerOf owners w.name).map (Step.publish w)
  else none

/-- What a run does: owners first, since only a can's owner publishes it, then
what is withdrawn or restored, and what is new last. -/
def plan (index registry : Listing) : Plan :=
  match problem index registry with
  | some r => .refused r
  | none => .steps (registry.owners.filterMap (ownerStep index.owners)
      ++ (registry.releases.filterMap (stateStep index.releases)
        ++ index.releases.filterMap (publishStep index.owners registry.releases)))

/-! ## Who may change an entry -/

/-- What is known of a pull request that changes one can's entry. People are
GitHub's numeric ids: a login can be given up and taken by someone else. -/
structure Change where
  /-- The owner the entry names now, if the can has one. -/
  before : Option Nat
  /-- The owner it would name, if the entry stays. -/
  after : Option Nat
  /-- Who opened the pull request, and who approved the very commit it now
  stands at. -/
  agreed : List Nat
  /-- One of them is a maintainer of the registry. -/
  maintainer : Bool
  /-- All it does is yank or revoke versions. -/
  onlyWithdraws : Bool
  /-- A version of the can is published. -/
  published : Bool
  deriving DecidableEq, Repr

/-- Whether a pull request may change the entry. -/
inductive Permission where
  | allowed
  /-- The entry is neither there nor added. -/
  | nothing
  /-- A published can's entry stays. -/
  | removed
  /-- This owner neither opened the pull request nor approved it. -/
  | silent (owner : Nat)
  deriving DecidableEq, Repr

def permit (c : Change) : Permission :=
  match c.before, c.after with
  | none, none => .nothing
  | none, some n => if n ∈ c.agreed then .allowed else .silent n
  | some o, none =>
    if c.published then .removed
    else if o ∈ c.agreed then .allowed
    else .silent o
  | some o, some n =>
    if o = n ∧ c.maintainer = true ∧ c.onlyWithdraws = true then .allowed
    else if o ∉ c.agreed then .silent o
    else if n ∉ c.agreed then .silent n
    else .allowed

/-! ## What is done next about a pull request -/

/-- A run on a guest about one exact entry, as it stands. A run about another
entry, such as the one before a push, is no run about this one. -/
inductive Run where
  | none
  | going
  | passed
  | failed
  deriving DecidableEq, Repr

/-- What is known of a pull request that `permit` allows. -/
structure Progress where
  /-- The check of the entry, which runs nothing of the can's. -/
  entry : Run
  /-- A maintainer opened the pull request, or approved the very commit it
  stands at. -/
  approved : Bool
  /-- It adds or changes a version to publish. -/
  publishes : Bool
  /-- The build, with every proof checked and every test run. -/
  build : Run
  deriving DecidableEq, Repr

inductive Next where
  /-- Start the check of the entry. -/
  | checkEntry
  /-- Wait for the run that is going. -/
  | wait
  /-- Wait for a maintainer to approve the commit. -/
  | awaitApproval
  /-- Build the version. -/
  | build
  /-- It may be merged. -/
  | ready
  /-- It is refused as it stands. -/
  | refused
  deriving DecidableEq, Repr

def next (p : Progress) : Next :=
  if !p.publishes then .ready
  else match p.entry with
    | .none => .checkEntry
    | .going => .wait
    | .failed => .refused
    | .passed =>
      match p.build with
      | .going => .wait
      | .passed => .ready
      | .failed => .refused
      | .none => if p.approved then .build else .awaitApproval

end Rack.Index
