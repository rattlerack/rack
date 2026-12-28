/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The toolchain store's decisions (specification sections 7.6, 8.2 and 9, "toolchain install
state", F04): installing a toolchain, making one the default, and removing one.
rack's crates/toolchain follows these definitions; a defect is fixed here
first.

The store is what the decisions read: each installed toolchain's id with the digest
of the archive it was installed from, the default toolchain, the toolchains that a
running operation holds, and those found damaged. Whether the catalog allows a toolchain's use is decided by
`Rack.Catalog.usable` and given here as a Boolean; whether every stage of an
install (fetch, verification, extraction, smoke check) completed is given the
same way. The filesystem steps that carry a decision out are outside the model.
-/
namespace Rack.ToolchainStore

/-- One installed toolchain: its id and the digest of the archive it came from, `none`
when the record that says so is damaged. -/
structure Installed where
  id : String
  digest : Option String
  deriving DecidableEq, Repr

/-- The toolchain store. -/
structure Store where
  installed : List Installed
  default : Option String
  inUse : List String
  /-- The toolchains whose files are not, or not all, as they were installed. -/
  damaged : List String
  deriving DecidableEq, Repr

/-- What is known of the archive an installed toolchain came from, if it is installed. -/
def lookup : List Installed → String → Option (Option String)
  | [], _ => none
  | i :: rest, id => if i.id = id then some i.digest else lookup rest id

/-- What an install of an id from an archive does. -/
inductive InstallVerdict where
  /-- Fetch, verify and install the toolchain. -/
  | proceed
  /-- The same archive is installed: check it again, change nothing. -/
  | revalidate
  /-- The id is installed from another archive: refuse. -/
  | mismatch
  /-- The toolchain is damaged: fetch, verify and install it anew in its place. -/
  | repair
  /-- The toolchain is damaged, and a running operation holds it: refuse. -/
  | refuseInUse
  deriving DecidableEq, Repr

/-- A damaged toolchain is one that was found so, or whose record is. One that is known to
be from another archive is refused, damaged or not. -/
def decideInstall (s : Store) (id digest : String) : InstallVerdict :=
  match lookup s.installed id with
  | none => .proceed
  | some known =>
    if known ≠ none ∧ known ≠ some digest then .mismatch
    else if known = some digest ∧ s.damaged.contains id = false then .revalidate
    else if s.inUse.contains id then .refuseInUse
    else .repair

/-- The store after an install of `id` from an archive with `digest`, which the
catalog allows when `usable`, and whose every stage completed when
`completed`. What was there of a damaged toolchain gives way to the new one, and
the default stays what it was. -/
def install (s : Store) (id digest : String) (usable completed : Bool) : Store :=
  if !usable then s
  else if (decideInstall s id digest = .proceed ∨ decideInstall s id digest = .repair) ∧ completed = true then
    { s with
      installed := ⟨id, some digest⟩ :: s.installed.filter (fun i => i.id != id)
      damaged := s.damaged.filter (fun d => d != id) }
  else s

/-- What a removal of an id does. -/
inductive RemoveVerdict where
  /-- The id is not installed: nothing to do. -/
  | absent
  /-- The default toolchain is never removed: a damaged one is installed anew instead. -/
  | refuseDefault
  /-- A toolchain a running operation holds is never removed. -/
  | refuseInUse
  /-- Remove it. -/
  | proceed
  deriving DecidableEq, Repr

def decideRemove (s : Store) (id : String) : RemoveVerdict :=
  match lookup s.installed id with
  | none => .absent
  | some _ =>
    if s.default = some id then .refuseDefault
    else if s.inUse.contains id then .refuseInUse
    else .proceed

def remove (s : Store) (id : String) : Store :=
  if decideRemove s id = .proceed then
    { s with
      installed := s.installed.filter (fun i => i.id != id)
      damaged := s.damaged.filter (fun d => d != id) }
  else s

/-- What making an id the default does. -/
inductive DefaultVerdict where
  /-- Only an installed toolchain can be the default. -/
  | notInstalled
  /-- The catalog does not allow new use of it. -/
  | refuseCatalog
  /-- Make it the default. -/
  | proceed
  deriving DecidableEq, Repr

def decideDefault (s : Store) (id : String) (usable : Bool) : DefaultVerdict :=
  match lookup s.installed id with
  | none => .notInstalled
  | some _ => if usable then .proceed else .refuseCatalog

def setDefault (s : Store) (id : String) (usable : Bool) : Store :=
  if decideDefault s id usable = .proceed then { s with default := some id } else s

end Rack.ToolchainStore
