/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Which cans are locked, fetched and proved for whom (specification sections 7.1
and 8.3). A crate may name cans that only its tests need. It is built with its
tests where it is read from its folder, in its own project or workspace, and
without them where it is read from the registry, so its test-only cans are asked
for in the one place and not in the other. It may also name cans that only its
build script uses. That runs wherever the crate is built, so they are asked for
in both. rack's crates follow these definitions; a defect is fixed here first.

`reads` gives every request that a resolution meets, from the tables of the
crates at hand and of the releases that they reach. Which version of each can is
selected of those is `Rack.Project.wanted`'s. `label` tells the cans of a locked
graph apart.
-/
import RackFormal.Project

namespace Rack.Dependencies

open Rack.Project (Request Version)

/-- Where a build reads a crate from. -/
inductive Place where
  /-- Its own folder: a project, or a member of a workspace. -/
  | folder
  /-- The registry, for a project that uses it or a user who installs it. -/
  | registry
  deriving DecidableEq, Repr

/-- A crate, by what its rack.toml says of the cans it needs. -/
structure Crate where
  name : String
  version : Version
  /-- Those that the crate itself uses. -/
  dependencies : List Request
  /-- Those that its build script uses. The crate itself may use one of them too,
  and names it in both tables then. -/
  buildDependencies : List Request
  /-- Those that only its tests use. -/
  testDependencies : List Request
  deriving DecidableEq, Repr

/-- Whether a crate is built, and proved, with its tests. -/
def withTests : Place → Bool
  | .folder => true
  | .registry => false

/-- What a crate needs wherever it is built. -/
def always (c : Crate) : List Request :=
  c.dependencies ++ c.buildDependencies

/-- What a crate asks for where it is read. -/
def asks (place : Place) (c : Crate) : List Request :=
  if withTests place then always c ++ c.testDependencies else always c

/-- The release that a request names. -/
def release (cs : List Crate) (r : Request) : Option Crate :=
  cs.find? (fun c => c.name = r.name && c.version = r.version)

/-- What the release that a request names asks for. -/
def uses (cs : List Crate) (r : Request) : List Request :=
  match release cs r with
  | none => []
  | some c => asks .registry c

/-- The requests for cans: a crate at hand stands for its name, whoever asks. -/
def forCans (own : List Crate) (rs : List Request) : List Request :=
  rs.filter (fun r => !own.any (fun c => c.name = r.name))

/-- What the requests met so far lead to and was not met yet. -/
def further (cs own : List Crate) (met : List Request) : List Request :=
  (forCans own (met.flatMap (uses cs))).filter (fun r => !met.contains r)

/-- Follows the requests until none is new. -/
def follow (cs own : List Crate) : Nat → List Request → List Request
  | 0, met => met
  | fuel + 1, met =>
    if (further cs own met).isEmpty then met else follow cs own fuel (met ++ further cs own met)

/-- Every request for a can that a resolution meets, for the crates at hand: a
project alone, or a workspace's members. -/
def reads (cs own : List Crate) : List Request :=
  follow cs own (cs.flatMap always).length (forCans own (own.flatMap (asks .folder)))

/-! ## The locked graph -/

inductive Label where
  /-- A crate at hand uses it itself. -/
  | direct
  /-- A can that those crates use needs it. -/
  | transitive
  /-- Only build scripts need it: theirs, but not they themselves. -/
  | build
  /-- Only their tests need it. -/
  | test
  deriving DecidableEq, Repr

/-- A crate without its test table. -/
def bare (c : Crate) : Crate := { c with testDependencies := [] }

/-- A crate with the table of what it uses itself alone. -/
def core (c : Crate) : Crate := { c with testDependencies := [], buildDependencies := [] }

/-- A request in the version that is locked. -/
def settled (cs : List Crate) (r : Request) : Request :=
  match cs.find? (fun c => c.name = r.name) with
  | none => r
  | some c => { r with version := c.version }

/-- A crate that asks for the versions that are locked. -/
def settle (cs : List Crate) (c : Crate) : Crate :=
  { c with
    dependencies := c.dependencies.map (settled cs)
    buildDependencies := c.buildDependencies.map (settled cs)
    testDependencies := c.testDependencies.map (settled cs) }

/-- The requests of a locked graph that the crates at hand lead to by those of
their tables that `part` leaves them. -/
def needed (part : Crate → Crate) (cs own : List Crate) : List Request :=
  reads (cs.map (settle cs)) (own.map (fun c => part (settle cs c)))

/-- What a can of the locked graph `cs` is to the crates at hand. A can that is
below another may be there for the script of that one alone: neither its release
nor the lock tells its tables apart. -/
def label (cs own : List Crate) (name : String) : Label :=
  if own.any (fun c => c.dependencies.any (fun r => r.name = name)) then .direct
  else if (needed core cs own).any (fun r => r.name = name) then .transitive
  else if (needed bare cs own).any (fun r => r.name = name) then .build
  else .test

end Rack.Dependencies
