/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

A project's decisions about its lock and generated files, and the version
rule rack checks Bazel's resolution against (specification sections 7.5,
8.2, 8.3, F07 and F09). rack's crates/project and
crates/registry follow these definitions; a defect is fixed here first.

`decideFresh` says whether a frozen build, test, verify, run, fetch or deps
may use the lock. `decideGenerated` says what rack lock does with the
MODULE.bazel and BUILD.bazel generated for each of its members. `wanted` is minimal version
selection's choice for one can: the largest of the versions requested,
which Bazel selects and rack checks it did. The facts each decision reads
(digests, file states, the requests Bzlmod reads) are computed outside the
model.
-/
namespace Rack.Project

/-- How a generated file on disk compares with what the manifest generates:
the same, written by rack from an earlier manifest (its seal holds), absent,
or edited by hand (its seal does not hold). -/
inductive GeneratedState where
  | current
  | stale
  | missing
  | modified
  deriving DecidableEq, Repr

/-- What is compared of one member of the lock. -/
structure MemberFacts where
  /-- Its folder, which names it in a verdict. -/
  folder : String
  /-- The lock's digest of its manifest is the manifest's: of all it says but
  the member's own version, which no lock rests on. -/
  manifestMatches : Bool
  module : GeneratedState
  build : GeneratedState
  /-- The lock's digests of its generated files are those of what its
  manifest generates. -/
  generatedInLock : Bool
  deriving DecidableEq, Repr

/-- What decides whether a lock is fresh. A project in no workspace is the
one member of its lock. -/
structure LockFacts where
  /-- rack.lock exists. -/
  lockPresent : Bool
  /-- The lock's members are the workspace's, by folder and name. -/
  membersMatch : Bool
  /-- The lock's toolchain is the one the manifests select. -/
  toolchainMatches : Bool
  members : List MemberFacts
  deriving DecidableEq, Repr

/-- Whether a frozen operation may use the lock, and if not, why, with the
first member it is so of. -/
inductive LockVerdict where
  | fresh
  | missing
  | membersChanged
  | manifestChanged (folder : String)
  | toolchainChanged
  | generatedModified (folder : String)
  | generatedOutdated (folder : String)
  | generatedMismatch (folder : String)
  deriving DecidableEq, Repr

def MemberFacts.isModified (m : MemberFacts) : Bool :=
  m.module = .modified ∨ m.build = .modified

def MemberFacts.isOutdated (m : MemberFacts) : Bool :=
  m.module ≠ .current ∨ m.build ≠ .current

/-- What is wrong with the members' generated files, if anything. -/
def decideFiles (ms : List MemberFacts) : LockVerdict :=
  match ms.find? (·.isModified) with
  | some m => .generatedModified m.folder
  | none =>
    match ms.find? (·.isOutdated) with
    | some m => .generatedOutdated m.folder
    | none =>
      match ms.find? (fun m => !m.generatedInLock) with
      | some m => .generatedMismatch m.folder
      | none => .fresh

def decideFresh (f : LockFacts) : LockVerdict :=
  if !f.lockPresent then .missing
  else if !f.membersMatch then .membersChanged
  else
    match f.members.find? (fun m => !m.manifestMatches) with
    | some m => .manifestChanged m.folder
    | none => if !f.toolchainMatches then .toolchainChanged else decideFiles f.members

/-- What rack lock does with the generated files. -/
inductive GeneratedVerdict where
  /-- Write what the manifests generate. -/
  | write
  /-- Keep a copy of each hand-edited file, then write. -/
  | writeWithBackup
  /-- Change nothing. -/
  | refuse
  deriving DecidableEq, Repr

/-- `files` are the states of every member's generated files: one that was
edited by hand holds back all of them. -/
def decideGenerated (files : List GeneratedState) (regenerate : Bool) : GeneratedVerdict :=
  if !files.contains .modified then .write
  else if regenerate then .writeWithBackup
  else .refuse

/-! ## Versions -/

/-- One part of what makes a version a pre-release: a number, or a word by the
codes of its characters, which are ASCII letters, digits and hyphens. -/
inductive Part where
  | number (n : Nat)
  | word (codes : List Nat)
  deriving DecidableEq, Repr

/-- A version as Semantic Versioning 2.0.0 orders it: major, minor and patch,
and the parts of its pre-release, or none of a release. Build metadata has no
part in the order and none in what a request takes, so it is not here. The
versions of rack and of toolchains are releases. -/
structure Version where
  major : Nat
  minor : Nat
  patch : Nat
  pre : List Part
  deriving DecidableEq, Repr

/-- Words are ordered by their characters, and one that begins another comes before it. -/
def wordLe : List Nat → List Nat → Bool
  | [], _ => true
  | _ :: _, [] => false
  | a :: as, b :: bs => a < b || (a == b && wordLe as bs)

/-- Numbers are ordered as numbers, and come before words. -/
def Part.le : Part → Part → Bool
  | .number a, .number b => a ≤ b
  | .number _, .word _ => true
  | .word _, .number _ => false
  | .word a, .word b => wordLe a b

/-- The first part that differs decides, and fewer parts come before more. -/
def partsLe : List Part → List Part → Bool
  | [], _ => true
  | _ :: _, [] => false
  | a :: as, b :: bs => if a = b then partsLe as bs else a.le b

/-- Whether a version is a release, and no pre-release. -/
def Version.isRelease (v : Version) : Bool := v.pre.isEmpty

/-- A pre-release comes before its release. -/
def preLe (a b : List Part) : Bool :=
  if b.isEmpty then true else if a.isEmpty then false else partsLe a b

/-- The versions' order. -/
def Version.le (a b : Version) : Bool :=
  a.major < b.major ∨ (a.major = b.major ∧ (a.minor < b.minor ∨ (a.minor = b.minor ∧
    (a.patch < b.patch ∨ (a.patch = b.patch ∧ preLe a.pre b.pre = true)))))

/-- The larger of two versions. -/
def Version.max (a b : Version) : Version := if a.le b then b else a

/-- Whether two versions have the same three numbers. -/
def Version.sameNumbers (a b : Version) : Bool :=
  a.major == b.major && a.minor == b.minor && a.patch == b.patch

/-- Whether a version gives what a request asks: the same major version, and no
earlier; and a pre-release only where the request names one of the same three
numbers. -/
def Version.gives (own asked : Version) : Bool :=
  own.major == asked.major && asked.le own && (own.isRelease || own.sameNumbers asked)

/-- The largest of some versions. -/
def largest : List Version → Option Version
  | [] => none
  | v :: rest =>
    match largest rest with
    | none => some v
    | some w => some (v.max w)

/-- The newest of some versions: the largest release, or where there is none the
largest pre-release. -/
def newest (vs : List Version) : Option Version :=
  match largest (vs.filter (·.isRelease)) with
  | some v => some v
  | none => largest vs

/-- What an update takes for a dependency that is at `current`: the newest that
gives it, `current` itself among them. -/
def update (current : Version) (vs : List Version) : Option Version :=
  newest (vs.filter (·.gives current))

/-- One minimum version that a manifest or a release asks for. -/
structure Request where
  name : String
  version : Version
  deriving DecidableEq, Repr

/-- The version minimal version selection picks for a can: the largest
requested, if any is. -/
def wanted : List Request → String → Option Version
  | [], _ => none
  | r :: rest, n =>
    match wanted rest n with
    | none => if r.name = n then some r.version else none
    | some v => if r.name = n then some (Version.max r.version v) else some v

/-- A request that the version picked for its can does not give, if there is one:
one of another major version, or one that names no pre-release of a can for which
another request does. -/
def unmet (rs : List Request) (n : String) : Option Request :=
  match wanted rs n with
  | none => none
  | some v => rs.find? (fun r => r.name == n && !v.gives r.version)

end Rack.Project
