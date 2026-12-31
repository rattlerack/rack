/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack accepts as a workspace, the order it takes the members in, and what
stops a member's publication (specification sections 7.1, 8.2 and 8.4, F22).
rack's crates/project and crates/workflow follow these definitions; a defect
is fixed here first.

`decide` reads the members in the order rack-workspace.toml lists them and says whether
they are a workspace: if so, an order with every member after those it
depends on, and if not, why, naming the members concerned. `unpublished`
names the members that a publication waits for. `turn` says what a command that
prepares several members for the registry does with one, when it comes to it in that
order. Reading the files, the catalog's answer about a release, and whether a
member's own check passes are outside the model.
-/
import RackFormal.Project

namespace Rack.Workspace

open Rack.Project (Request Version)

/-- One member: its folder, as the list gives it, and what its rack.toml
says. -/
structure Member where
  folder : String
  name : String
  isProgram : Bool
  version : Version
  toolchain : String
  /-- The folder of a member whose sources hold this one's folder: it would be
  built and packed as a part of that member. -/
  inside : Option String
  /-- Its direct dependencies, members and cans alike. -/
  dependencies : List Request
  deriving DecidableEq, Repr

/-- Why a list of members is no workspace. -/
inductive Refusal where
  /-- The list names no member. -/
  | empty
  /-- The folder is listed twice. -/
  | folderTwice (folder : String)
  /-- Two folders hold members of one name. -/
  | nameTwice (name first second : String)
  /-- The first folder lies in the sources of the member in the second. -/
  | insideSources (folder outer : String)
  /-- Two members select different toolchains. -/
  | toolchainDiffers (first second : String)
  /-- A member depends on one that is a program. -/
  | onProgram (member dependency : String)
  /-- A member asks for a version of another that its folder does not give:
  a later one, one of another major version, or a release where it has a
  pre-release of other numbers. -/
  | notGiven (member dependency : String)
  /-- Each of these depends on the next, and the last on the first. -/
  | cycle (path : List String)
  deriving DecidableEq, Repr

inductive Verdict where
  /-- The members' names, each after those it depends on. -/
  | accepted (order : List String)
  | refused (why : Refusal)
  deriving DecidableEq, Repr

/-- The member of a name. -/
def find (ms : List Member) (n : String) : Option Member :=
  ms.find? (fun m => m.name == n)

def names (ms : List Member) : List String :=
  ms.map (·.name)

/-- The members that a member depends on, by name. Its other dependencies are
cans, from the registry. -/
def below (ms : List Member) (m : Member) : List String :=
  (m.dependencies.map (·.name)).filter (fun n => (names ms).contains n)

/-- The first folder that an earlier member has too. -/
def repeatedFolder : List Member → Option String
  | [] => none
  | m :: rest => if rest.any (fun o => o.folder == m.folder) then some m.folder else repeatedFolder rest

/-- The first name that a later member has too, with both folders. -/
def repeatedName : List Member → Option (String × String × String)
  | [] => none
  | m :: rest =>
    match rest.find? (fun o => o.name == m.name) with
    | some o => some (m.name, m.folder, o.folder)
    | none => repeatedName rest

/-- The first member that lies in another's sources, with the other. -/
def nested (ms : List Member) : Option (String × String) :=
  ms.findSome? (fun m => m.inside.map (fun outer => (m.folder, outer)))

/-- The first member whose toolchain is not the first one's, with the first. -/
def otherToolchain : List Member → Option (String × String)
  | [] => none
  | m :: rest => (rest.find? (fun o => o.toolchain != m.toolchain)).map (fun o => (m.name, o.name))

/-- What is wrong with a request for a member, if anything. -/
def badRequest (ms : List Member) (m : Member) (r : Request) : Option Refusal :=
  match find ms r.name with
  | none => none
  | some o =>
    if o.isProgram then some (.onProgram m.name o.name)
    else if o.version.gives r.version then none
    else some (.notGiven m.name o.name)

def firstBad (ms : List Member) : List Member → Option Refusal
  | [] => none
  | m :: rest =>
    match m.dependencies.findSome? (badRequest ms m) with
    | some r => some r
    | none => firstBad ms rest

/-- Whether every member that `m` depends on is in `done`. -/
def ready (ms : List Member) (done : List String) (m : Member) : Bool :=
  (below ms m).all (fun n => done.contains n)

/-- Takes ready members one at a time, the first in the list's order each
time. It gives those taken, in order, and those left when none is ready. -/
def peel (ms : List Member) : Nat → List String → List Member → List String × List Member
  | 0, done, left => (done, left)
  | fuel + 1, done, left =>
    match left.find? (ready ms done) with
    | none => (done, left)
    | some m => peel ms fuel (done ++ [m.name]) (left.erase m)

/-- The part of a path from `n` on. -/
def from? (n : String) : List String → List String
  | [] => []
  | x :: rest => if x == n then x :: rest else from? n rest

/-- Follows, from the last of `path`, the first dependency that is left too,
until it comes to a member already passed: a cycle. -/
def follow (ms left : List Member) : Nat → List String → Member → List String
  | 0, path, _ => path
  | fuel + 1, path, m =>
    match (below ms m).find? (fun n => (names left).contains n) with
    | none => path
    | some n =>
      if path.contains n then from? n path
      else
        match find left n with
        | none => path
        | some o => follow ms left fuel (path ++ [n]) o

/-- Orders the members, or finds a cycle among those that cannot be. -/
def order (ms : List Member) : Verdict :=
  match peel ms ms.length [] ms with
  | (done, []) => .accepted done
  | (_, m :: rest) => .refused (.cycle (follow ms (m :: rest) (m :: rest).length [m.name] m))

/-- Whether the members listed are a workspace. -/
def decide (ms : List Member) : Verdict :=
  if ms.isEmpty then .refused .empty
  else
    match repeatedFolder ms with
    | some f => .refused (.folderTwice f)
    | none =>
      match repeatedName ms with
      | some (n, a, b) => .refused (.nameTwice n a b)
      | none =>
        match nested ms with
        | some (f, outer) => .refused (.insideSources f outer)
        | none =>
          match otherToolchain ms with
          | some (a, b) => .refused (.toolchainDiffers a b)
          | none =>
            match firstBad ms ms with
            | some r => .refused r
            | none => order ms

/-- The requests for members that a publication waits for: those whose
version the registry has not published. `published` are the releases it has;
whether a new lock may use one, the resolution says. -/
def unpublished (ms : List Member) (published : List Request) (m : Member) : List Request :=
  m.dependencies.filter (fun r => (names ms).contains r.name && !published.contains r)

/-- What a command that prepares several members does with one of them. -/
inductive Turn where
  /-- The registry has it in this version: there is nothing to prepare. -/
  | published
  /-- It is left out: each of these members, in the version it asks for, is
  neither published nor prepared by this command. -/
  | waits (requests : List Request)
  /-- It is checked now, against what is published and what this command has
  prepared. -/
  | check
  deriving DecidableEq, Repr

/-- The turn of `m`. `prepared` are the members that the command has prepared so
far: the registry takes them before this one, so to it they are as good as
published. -/
def turn (ms : List Member) (published prepared : List Request) (m : Member) : Turn :=
  if published.contains { name := m.name, version := m.version } then .published
  else
    match unpublished ms (published ++ prepared) m with
    | [] => .check
    | r :: rest => .waits (r :: rest)

end Rack.Workspace
