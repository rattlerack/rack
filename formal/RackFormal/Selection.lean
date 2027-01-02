/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Which cans a project or a workspace gets, each in which version, and what keeps
it from getting any (specification section 8.3): minimal version selection, as
Bazel's modules have it. `rack lock` writes what `select` gives; every build has
Bazel resolve the same graph and refuses another. rack's crates/registry follows
these definitions; a defect is fixed here first.

`walk` reads every release that is asked for, by the crates at hand or by a
release that it has read, each in the version that the request names, and
refuses the first that it may not use. Of each can the largest version asked for
is then chosen (`Rack.Project.wanted`), also where only a release that is not
chosen itself asked for it. `pick` takes those that the crates at hand lead to:
a can that only releases ask for that are not chosen drops out. What is taken is
refused where its crates depend on each other in a circle, or are too many.

Outside the model: the signatures of the catalog, what it says of a release's
state (`Rack.Catalog.usable`), and the modules of the toolchain itself, which
depend on no can.
-/
import RackFormal.Catalog
import RackFormal.Project

namespace Rack.Selection

open Rack.Catalog (UseVerdict)
open Rack.Project (Request Version wanted unmet)

/-- A release as the catalog has it. -/
structure Release where
  name : String
  version : Version
  /-- Whether it may be used for what is resolved, by `Rack.Catalog.usable`. -/
  use : UseVerdict
  /-- Whether whoever asks may use it with the toolchain that runs, by `Rack.Fits.taken`. -/
  fits : Bool
  /-- What it asks for where it is read from the registry. -/
  dependencies : List Request
  deriving DecidableEq, Repr

/-- A crate at hand: the project, or a member of the workspace. -/
structure Own where
  name : String
  version : Version
  /-- Whether the others, and the cans, may use it: a member of a workspace
  stands for its name, and a project that is alone stands for nothing. -/
  isMember : Bool
  /-- What it asks for where it is read from its folder. -/
  dependencies : List Request
  deriving DecidableEq, Repr

inductive Refusal where
  /-- A can needs the project itself. -/
  | onProject (asked : Request)
  /-- The workspace's member of this name has a version that does not give what is asked. -/
  | memberNotGiven (asked : Request)
  /-- The catalog does not list it. -/
  | unknown (asked : Request)
  /-- It was yanked or revoked. -/
  | notUsable (asked : Request)
  /-- It does not fit the toolchain that runs: `Release.fits` is false. -/
  | doesNotFit (asked : Request)
  /-- More releases are asked for than are read. -/
  | readsTooMany
  /-- Two requests for a can name different major versions. -/
  | twoMajors (first second : Request)
  /-- The version chosen for the can does not give this request. -/
  | notGiven (asked : Request)
  /-- Each of these crates needs another of them. -/
  | circle (names : List String)
  /-- More cans are needed than a lock holds. -/
  | tooMany
  deriving DecidableEq, Repr

inductive Verdict where
  | locked (cans : List Release)
  | refused (why : Refusal)
  deriving DecidableEq, Repr

/-- What was read so far. -/
structure Found where
  /-- The requests for cans. -/
  requests : List Request
  releases : List Release
  deriving DecidableEq, Repr

inductive Walk where
  | read (found : Found)
  | refused (why : Refusal)
  deriving DecidableEq, Repr

/-- Whether a release is the one that a request names. -/
def Release.isNamed (r : Release) (q : Request) : Bool :=
  r.name == q.name && r.version == q.version

/-- The release that a request names. -/
def release (rs : List Release) (q : Request) : Option Release :=
  rs.find? (·.isNamed q)

/-- The crate at hand of a name. -/
def ownOf (own : List Own) (n : String) : Option Own :=
  own.find? (fun o => o.name == n)

def UseVerdict.isAllowed : UseVerdict → Bool
  | .allow | .allowWithWarning => true
  | _ => false

/-- What keeps a release that was asked for from being used, if anything. -/
def Release.fault (r : Release) (q : Request) : Option Refusal :=
  if !UseVerdict.isAllowed r.use then some (.notUsable q)
  else if !r.fits then some (.doesNotFit q)
  else none

/-- Reads what the requests in `queue` name, and what that asks for in turn,
`room` releases at most. -/
def walk (rs : List Release) (own : List Own) (room : Nat) (queue : List Request) (f : Found) : Walk :=
  match queue with
  | [] => .read f
  | q :: rest =>
    match ownOf own q.name with
    | some o =>
      if !o.isMember then .refused (.onProject q)
      else if o.version.gives q.version then walk rs own room rest f
      else .refused (.memberNotGiven q)
    | none =>
      match f.requests.find? (fun p => p.name == q.name && p.version.major != q.version.major) with
      | some p => .refused (.twoMajors p q)
      | none =>
        if f.releases.any (·.isNamed q) then walk rs own room rest { f with requests := f.requests ++ [q] }
        else
          match release rs q with
          | none => .refused (.unknown q)
          | some r =>
            match r.fault q with
            | some why => .refused why
            | none =>
              match room with
              | 0 => .refused .readsTooMany
              | room + 1 => walk rs own room (rest ++ r.dependencies) ⟨f.requests ++ [q], f.releases ++ [r]⟩
  termination_by (room, queue.length)

/-- The first request that the version chosen for its can does not give. -/
def firstUnmet (qs : List Request) : Option Request :=
  qs.findSome? (fun q => unmet qs q.name)

/-- The releases read that are chosen: of each can the largest version asked for. -/
def chosen (f : Found) : List Release :=
  f.releases.filter (fun r => wanted f.requests r.name == some r.version)

/-- Takes of `left` the releases that the names in `queue` lead to. -/
def pick (left : List Release) (queue : List String) (got : List Release) : List Release :=
  match queue with
  | [] => got
  | n :: rest =>
    match _h : left.find? (fun r => r.name == n) with
    | none => pick left rest got
    | some r => pick (left.erase r) (rest ++ r.dependencies.map (·.name)) (got ++ [r])
  termination_by (left.length, queue.length)
  decreasing_by
    · exact Prod.Lex.right _ (by simp)
    · refine Prod.Lex.left _ _ ?_
      have hm := List.mem_of_find?_eq_some _h
      have := List.length_erase_of_mem hm
      have := List.length_pos_of_mem hm
      omega

/-- A crate with the names of those that it needs. -/
structure Node where
  name : String
  needs : List String
  deriving DecidableEq, Repr

/-- The crates of a build: those at hand, and the cans. -/
def nodes (own : List Own) (cans : List Release) : List Node :=
  own.map (fun o => ⟨o.name, o.dependencies.map (·.name)⟩) ++ cans.map (fun r => ⟨r.name, r.dependencies.map (·.name)⟩)

/-- Takes one crate after another all of whose needs are `done`, and gives those
that are left when there is none. -/
def peel (done : List String) (left : List Node) : List Node :=
  match _h : left.find? (fun n => n.needs.all (fun b => done.contains b)) with
  | none => left
  | some n => peel (n.name :: done) (left.erase n)
  termination_by left.length
  decreasing_by
    have hm := List.mem_of_find?_eq_some _h
    have := List.length_erase_of_mem hm
    have := List.length_pos_of_mem hm
    omega

/-- How many releases one resolution reads, and how many cans a lock holds, at most. -/
def mostRead : Nat := 500
def mostLocked : Nat := 256

/-- What is wrong with the cans taken, if anything. -/
def faultOf (own : List Own) (cans : List Release) : Option Refusal :=
  if cans.length > mostLocked then some .tooMany
  else
    match peel [] (nodes own cans) with
    | [] => none
    | n :: rest => some (.circle ((n :: rest).map (·.name)))

/-- What the crates at hand ask for. -/
def asked (own : List Own) : List Request :=
  own.flatMap (·.dependencies)

/-- The cans that the crates at hand get from these releases. -/
def select (rs : List Release) (own : List Own) : Verdict :=
  match walk rs own mostRead (asked own) ⟨[], []⟩ with
  | .refused why => .refused why
  | .read f =>
    match firstUnmet f.requests with
    | some q => .refused (.notGiven q)
    | none =>
      let cans := pick (chosen f) ((asked own).map (·.name)) []
      match faultOf own cans with
      | some why => .refused why
      | none => .locked cans

end Rack.Selection
