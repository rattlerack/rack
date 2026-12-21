/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

A project's decisions about its lock and generated files, and the version
rule rack checks Bazel's resolution against (specification sections 7.5,
8.2, 8.3, F07 and F09). rack's crates/project and
crates/registry follow these definitions; a defect is fixed here first.

`decideFresh` says whether a frozen build, test, verify, run, fetch or deps
may use the lock. `decideGenerated` says what rack lock does with the
generated MODULE.bazel and BUILD.bazel. `wanted` is minimal version
selection's choice for one package: the largest of the versions requested,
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

/-- What decides whether a lock is fresh. -/
structure LockFacts where
  /-- rack.lock exists. -/
  lockPresent : Bool
  /-- The lock's manifest digest is the manifest's. -/
  manifestMatches : Bool
  /-- The lock's SDK is the one the manifest selects. -/
  sdkMatches : Bool
  module : GeneratedState
  build : GeneratedState
  /-- The lock's digests of the generated files are those of what the
  manifest generates. -/
  generatedInLock : Bool
  deriving DecidableEq, Repr

/-- Whether a frozen operation may use the lock, and if not, why. -/
inductive LockVerdict where
  | fresh
  | missing
  | manifestChanged
  | sdkChanged
  | generatedModified
  | generatedOutdated
  | generatedMismatch
  deriving DecidableEq, Repr

def decideFresh (f : LockFacts) : LockVerdict :=
  if !f.lockPresent then .missing
  else if !f.manifestMatches then .manifestChanged
  else if !f.sdkMatches then .sdkChanged
  else if f.module = .modified ∨ f.build = .modified then .generatedModified
  else if f.module ≠ .current ∨ f.build ≠ .current then .generatedOutdated
  else if !f.generatedInLock then .generatedMismatch
  else .fresh

/-- What rack lock does with the generated files. -/
inductive GeneratedVerdict where
  /-- Write what the manifest generates. -/
  | write
  /-- Keep a copy of each hand-edited file, then write. -/
  | writeWithBackup
  /-- Change nothing. -/
  | refuse
  deriving DecidableEq, Repr

def decideGenerated (module build : GeneratedState) (regenerate : Bool) : GeneratedVerdict :=
  if module ≠ .modified ∧ build ≠ .modified then .write
  else if regenerate then .writeWithBackup
  else .refuse

/-- A canonical version: major, minor and patch. -/
structure Version where
  major : Nat
  minor : Nat
  patch : Nat
  deriving DecidableEq, Repr

/-- The versions' numeric order. -/
def Version.le (a b : Version) : Bool :=
  a.major < b.major ∨ (a.major = b.major ∧ (a.minor < b.minor ∨ (a.minor = b.minor ∧ a.patch ≤ b.patch)))

/-- The larger of two versions. -/
def Version.max (a b : Version) : Version := if a.le b then b else a

/-- One minimum version that a manifest or a release asks for. -/
structure Request where
  name : String
  version : Version
  deriving DecidableEq, Repr

/-- The version minimal version selection picks for a package: the largest
requested, if any is. -/
def wanted : List Request → String → Option Version
  | [], _ => none
  | r :: rest, n =>
    match wanted rest n with
    | none => if r.name = n then some r.version else none
    | some v => if r.name = n then some (Version.max r.version v) else some v

end Rack.Project
