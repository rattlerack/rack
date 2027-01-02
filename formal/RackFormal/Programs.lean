/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What `rack install` decides about programs (specification sections 7.6 and 8.2):
`pick`, which version it takes and with which toolchain; `act`, whether it builds,
or what is there stays; `commands`, which of its files are commands; `used`, whether a program runs from a version's folder;
`goes`, when that is removed; `revoked`,
whether a program that is installed is to be used no more; and `tell`, when a
command says so. rack's crates/programs follows these definitions; a defect is
fixed here first.

The cans that a program is built from are the versions it was published with.
Each may be used as from a lock made while it was active, which
`Rack.Catalog.usable` decides: one that was yanked since is used, with a warning,
and one that was revoked is not. Building, and putting files in place, are
outside the model. Times are seconds.
-/
import RackFormal.Catalog
import RackFormal.SelfUpdate

namespace Rack.Programs

open Rack.Catalog (Status)
open Rack.Project (Version largest)

/-- A toolchain that the registry checked a release with. -/
structure Toolchain where
  id : Version
  state : Status
  /-- The registry has a file of it for this computer. -/
  here : Bool
  /-- It is or was promoted here, was not taken back, and this rack can use it. -/
  promoted : Bool
  deriving DecidableEq, Repr

/-- A release of the program, as the catalog has it. -/
structure Release where
  version : Version
  state : Status
  toolchains : List Toolchain
  deriving DecidableEq, Repr

/-- Why nothing is installed. -/
inductive Why where
  /-- The catalog has no such version, or none at all. -/
  | unlisted
  /-- The version asked for was yanked. -/
  | yanked
  /-- The version asked for was revoked. -/
  | revoked
  /-- None was asked for, and every one was yanked or revoked. -/
  | noneActive
  /-- None was asked for, and those that are active are pre-releases, of which this
  is the newest. -/
  | preReleasesAlone (newest : Version)
  /-- None was asked for, and no active toolchain that it was checked with is there for this computer and promoted. -/
  | noToolchain
  deriving DecidableEq, Repr

inductive Choice where
  | take (version toolchain : Version)
  | refuse (why : Why)
  deriving DecidableEq, Repr

/-- The versions of the releases that are active. -/
def activeVersions : List Release → List Version
  | [] => []
  | r :: rest => if r.state = .active then r.version :: activeVersions rest else activeVersions rest

/-- The toolchains that may build here. -/
def usableToolchains : List Toolchain → List Version
  | [] => []
  | t :: rest => if t.state = .active ∧ t.here = true ∧ t.promoted = true then t.id :: usableToolchains rest else usableToolchains rest

/-- The release of a version. A catalog has one at the most. -/
def releaseOf : List Release → Version → Option Release
  | [], _ => none
  | r :: rest, v => if r.version = v then some r else releaseOf rest v

/-- The version asked for if it is active, or the newest active release where none
is asked for, with the toolchain asked for by its number, or the newest that may
build it here. Whether the one asked for may be used is
`Rack.Promotions.byNumber`'s to say. A pre-release is installed only when it is
asked for by its version. -/
def pick (asked : Option Version) (named : Option Version) (releases : List Release) : Choice :=
  match (match asked with | some v => some v | none => largest ((activeVersions releases).filter (·.isRelease))) with
  | none => .refuse (
    if releases.isEmpty then .unlisted
    else match largest (activeVersions releases) with
      | none => .noneActive
      | some v => .preReleasesAlone v)
  | some v =>
    match releaseOf releases v with
    | none => .refuse .unlisted
    | some r =>
      match r.state with
      | .yanked => .refuse .yanked
      | .revoked => .refuse .revoked
      | .active =>
        match named with
        | some t => .take v t
        | none =>
          match largest (usableToolchains r.toolchains) with
          | none => .refuse .noToolchain
          | some t => .take v t

/-- What is where a program's command goes. -/
inductive At where
  | nothing
  /-- rack's link to this program. -/
  | ours
  /-- Anything else. -/
  | other
  deriving DecidableEq, Repr

/-- A program that is installed. -/
structure Standing where
  version : Version
  /-- The one that it was built with. -/
  toolchain : Version
  /-- It came from the registry, and not from a project's folder. -/
  published : Bool
  /-- Its files are all there, as they were built. -/
  whole : Bool
  /-- Every proof was checked on this computer. -/
  proved : Bool
  /-- It, a can in it or the toolchain it was built with was revoked since. -/
  revoked : Bool
  deriving DecidableEq, Repr

/-- What is asked for. -/
structure Asked where
  version : Version
  /-- The toolchain that is asked for by its number. -/
  toolchain : Option Version
  /-- It is a project's, by --path. -/
  project : Bool
  /-- By --verify: every proof is to be checked here. -/
  prove : Bool
  /-- By --force: it is to be built whatever is there. -/
  anew : Bool
  deriving DecidableEq, Repr

inductive Act where
  /-- A file that rack did not put there is where the command goes. -/
  | refuse
  /-- What is asked for is there already. -/
  | keep
  | build
  deriving DecidableEq, Repr

/-- What is there is what is asked for. -/
def Standing.meets (s : Standing) (a : Asked) : Bool :=
  s.version = a.version && a.toolchain.all (· == s.toolchain) && s.published && s.whole && !s.revoked && (s.proved || !a.prove)

def act (standing : Option Standing) (place : At) (a : Asked) : Act :=
  if place = .other then .refuse
  else if a.anew || a.project then .build
  else match standing with
    | none => .build
    | some s => if place = .ours && s.meets a then .keep else .build

/-- What the system says of the programs that may run from a version's folder. A
process can hide from the others of its user, as one may that holds secrets. -/
structure Signs where
  /-- A process that does not hide was started from it. -/
  seen : Bool
  /-- The system refuses to have a file of it written, since it is being executed. -/
  busy : Bool
  /-- This system refuses that of every file that is being executed. Some versions
  of Linux do not. -/
  refuses : Bool
  /-- A process of this user hides which file it was started from. -/
  hidden : Bool
  deriving DecidableEq, Repr

inductive Used where
  | idle
  | runs
  /-- It cannot be told. -/
  | untold
  deriving DecidableEq, Repr

/-- Whether a program runs from a folder. -/
def used (s : Signs) : Used :=
  if s.seen || s.busy then .runs
  else if s.refuses || !s.hidden then .idle
  else .untold

/-- The folder of one version of a program. -/
structure Folder where
  /-- The program's command leads to it. -/
  current : Bool
  used : Used
  deriving DecidableEq, Repr

/-- Whether an install or an uninstall removes it. -/
def goes (f : Folder) : Bool := !f.current && f.used == .idle

/-- The commands of a package: the file of its name, wherever that comes from, or
else each of its programs. `files` are those that can be started and lie at the top
of its folder, its programs among them. -/
def commands (name : String) (files programs : List String) : List String :=
  if files.contains name then [name] else programs

/-- Who runs `rack install --system`. -/
structure Caller where
  /-- It is root, who alone can put a program in the system's place. -/
  root : Bool
  /-- sudo says that another person started it, who is not root. -/
  behind : Bool
  deriving DecidableEq, Repr

inductive Builder where
  /-- Nothing is built. -/
  | nobody
  /-- The person behind sudo, with their own rights. -/
  | person
  /-- root, who is alone there. -/
  | root
  deriving DecidableEq, Repr

/-- Who builds a program for the system's place: root only where there is nobody
else, since a build may run a build script. -/
def builder (c : Caller) : Builder :=
  if !c.root then .nobody else if c.behind then .person else .root

/-- What there is to know of the leave that AppArmor gives. -/
structure Leave where
  /-- Whoever installs the program lets it make user namespaces. -/
  asked : Bool
  /-- This Linux can keep them from programs that no profile names. -/
  restricts : Bool
  /-- It is put where root alone can write, and so is every folder above. -/
  closed : Bool
  deriving DecidableEq, Repr

/-- Whether rack gives a program a profile: only where whoever installs it says so,
where it matters, and where nobody else can put another program in its place. -/
def profiled (l : Leave) : Bool := l.asked && l.restricts && l.closed

/-- Whether something of an installed program was revoked. The parts are the
program itself, its cans and its toolchain, with the states that the catalog
gives them: none for what it does not list, as a project of one's own. -/
def revoked : List (Option Status) → Bool
  | [] => false
  | p :: rest => p = some .revoked || revoked rest

/-- A command at `now`: whether it says that an installed program was revoked,
and when that was said last. `reads` is that a person reads what it says, and
not CI. -/
def tell (reads found : Bool) (toldAt now : Nat) : Bool × Nat :=
  if reads && found && SelfUpdate.elapsed toldAt now then (true, now) else (false, toldAt)

end Rack.Programs
