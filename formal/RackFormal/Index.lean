/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The index of cans (specification sections 8.4 and 8.5): what a run does so that
the registry has what the index says. rack's crates/publish follows these
definitions; a defect is fixed here first.

The index says what should be and the registry's ledger records what is, so
both are one kind of listing here: releases, each with its source and state,
and each can's owner. A release's source is its place, which is its repository,
folder, commit and archive digest taken as one value, and the recipe it is
packaged by, if the registry packages it. The recipes are files of the index,
each for one version. Fetching a source, the publication policy,
the build and a second person's review are outside this decision: the ledger's
own (`Rack.Ledger.apply`) still takes or refuses each event.
-/
import RackFormal.Catalog

namespace Rack.Index

open Rack.Catalog (Status)

/-- What a version is made from: its place, and the digest of the recipe that
packages it, or none when its author does. -/
structure Source where
  place : String
  recipe : Option String
  deriving DecidableEq, Repr

/-- A recipe of the index: the version it is for, and its file's digest. -/
structure RecipeFile where
  name : String
  version : String
  digest : String
  deriving DecidableEq, Repr

/-- A version of a can: where its source is, and its state. -/
structure Release where
  name : String
  version : String
  source : Source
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
  /-- The index lists a version twice, or two that differ in build metadata or in case alone. -/
  | repeated (name version : String)
  /-- The index lists a version of a can that it gives no owner. -/
  | ownerless (name : String)
  /-- A published version is not in the index. -/
  | dropped (name version : String)
  /-- A published version's place is another in the index. -/
  | changed (name version : String)
  /-- A published version has another recipe in the index, has one there that it
  was published without, or lacks the one that it was published by. -/
  | repackaged (name version : String)
  /-- A version names a recipe that the index does not have. -/
  | recipeMissing (name version : String)
  /-- A version names another recipe than the index has for it. -/
  | recipeOther (name version : String)
  /-- The index has a recipe that no version names. -/
  | recipeStray (name version : String)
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

/-- The first version listed twice, or beside one that differs from it in build metadata or in case alone. -/
def firstRepeated : List Release → Option Refusal
  | [] => none
  | p :: rest => if rest.any (fun q => q.name == p.name && Catalog.slot q.version == Catalog.slot p.version) then some (.repeated p.name p.version) else firstRepeated rest

/-- What the index may not say of a published release. -/
def releaseProblem (index : List Release) (p : Release) : Option Refusal :=
  match find index p.name p.version with
  | none => some (.dropped p.name p.version)
  | some w =>
    if w.source.place ≠ p.source.place then some (.changed p.name p.version)
    else if w.source.recipe ≠ p.source.recipe then some (.repackaged p.name p.version)
    else if p.state = .revoked ∧ w.state ≠ .revoked then some (.restored p.name p.version)
    else none

/-- The index's recipe for a version. -/
def findRecipe (l : List RecipeFile) (name version : String) : Option RecipeFile :=
  l.find? (fun f => f.name == name && f.version == version)

/-- What is wrong with the recipe that a version names. -/
def namedProblem (recipes : List RecipeFile) (w : Release) : Option Refusal :=
  match w.source.recipe with
  | none => none
  | some digest =>
    match findRecipe recipes w.name w.version with
    | none => some (.recipeMissing w.name w.version)
    | some f => if f.digest = digest then none else some (.recipeOther w.name w.version)

/-- What is wrong with a recipe that the index has. -/
def fileProblem (index : List Release) (f : RecipeFile) : Option Refusal :=
  match (find index f.name f.version).bind (·.source.recipe) with
  | none => some (.recipeStray f.name f.version)
  | some digest => if digest = f.digest then none else some (.recipeOther f.name f.version)

/-- What is wrong between the index's versions and its recipes. -/
def recipeProblem (recipes : List RecipeFile) (index : List Release) : Option Refusal :=
  match index.findSome? (namedProblem recipes) with
  | some r => some r
  | none => recipes.findSome? (fileProblem index)

/-- Why the index cannot be followed, if it cannot. -/
def problem (recipes : List RecipeFile) (index registry : Listing) : Option Refusal :=
  match firstRepeated index.releases with
  | some r => some r
  | none =>
    match index.releases.find? (fun w => (ownerOf index.owners w.name).isNone) with
    | some w => some (.ownerless w.name)
    | none =>
      match recipeProblem recipes index.releases with
      | some r => some r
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
def plan (recipes : List RecipeFile) (index registry : Listing) : Plan :=
  match problem recipes index registry with
  | some r => .refused r
  | none => .steps (registry.owners.filterMap (ownerStep index.owners)
      ++ (registry.releases.filterMap (stateStep index.releases)
        ++ index.releases.filterMap (publishStep index.owners registry.releases)))

end Rack.Index
