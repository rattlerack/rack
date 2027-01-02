/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The promotion list of specification section 7.4: a signed list with a number of its own, which
says for each platform which toolchains were promoted, one after another. It names a toolchain's
file of the platform list and repeats nothing of it. `decide` is whether a client takes a list,
`current` which toolchain is promoted for a computer, `waits` the one that a newer rack could use,
`needs` which rack a toolchain asks for, and `apply` the registry's step for each event that changes
the list. `act` and `tell` are what a command does about a promoted toolchain that is not the
user's default. rack's crates/trust, crates/publish and crates/release follow these definitions; a
defect is fixed here first.

A rack reads of an entry that needs a later one its platform, toolchain, rack and whether it was
taken back, and the digest of all else, so that any field may be new there. Times are seconds.
-/
import RackFormal.Platforms
import RackFormal.SelfUpdate

namespace Rack.Promotions

open Rack.Catalog (Status Snapshot)
open Rack.Platforms (File isFile fileUse)
open Rack.Project (Version)
open Rack.SelfUpdate (Setting allowed elapsed)

/-- That a toolchain was promoted for a platform. -/
structure Entry where
  platform : String
  /-- The toolchain's id, as the catalog and the platform list have it. -/
  toolchain : String
  /-- The same id, read as a version. -/
  number : Version
  /-- The oldest rack that can use it. -/
  rack : Version
  /-- The digest of every field but the reason for which it was taken back. -/
  immutable : String
  /-- Why it was taken back, if it was. -/
  takenBack : Option String
  deriving DecidableEq, Repr

/-- The parts of a promotion list the decision reads. `catalogSequence` and `catalogHash` are those of
the catalog whose platform list has each file that is named here. -/
structure Listing where
  number : Nat
  payloadHash : String
  previousHash : Option String
  catalogSequence : Nat
  catalogHash : String
  entries : List Entry
  deriving DecidableEq, Repr

/-- A fetched promotion list, as facts about its envelope and payload. -/
structure Candidate where
  keyMatches : Bool
  signatureValid : Bool
  registryMatches : Bool
  listing : Listing
  deriving DecidableEq, Repr

/-- Why a promotion list is refused. -/
inductive Reason where
  | wrongKey
  | badSignature
  | wrongRegistry
  /-- It was made with a later catalog than the one at hand. -/
  | laterCatalog
  /-- It was made with another catalog of the number at hand. -/
  | otherCatalog
  /-- It names a toolchain that the platform list has no file of for that platform. -/
  | unlistedFile
  | rollback
  | equivocation
  | brokenChain
  | entryRemoved
  | entryChanged
  | entryRestored
  deriving DecidableEq, Repr

/-- The decision on a promotion list. -/
inductive Verdict where
  | accept
  | reject (reason : Reason)
  deriving DecidableEq, Repr

/-- What, if anything, a newer list breaks of an entry. -/
def entryBreak (old new : Entry) : Option Reason :=
  if { new with takenBack := old.takenBack } ≠ old then some .entryChanged
  else if old.takenBack ≠ none ∧ new.takenBack ≠ old.takenBack then some .entryRestored
  else none

/-- The first thing that a newer list breaks of an older one. Entries keep their places, since the last one counts. -/
def keeps : List Entry → List Entry → Option Reason
  | [], _ => none
  | _ :: _, [] => some .entryRemoved
  | o :: os, n :: ns =>
    match entryBreak o n with
    | some r => some r
    | none => keeps os ns

/-- Whether the platform list has the file that an entry names. -/
def fileThere (files : List File) (e : Entry) : Bool := files.any (isFile e.toolchain e.platform)

/-- Whether a client takes a promotion list, with the catalog and the platform list it has accepted and against the newest
promotion list it took before, if any. Checks run in this order, and the first that fails is the reason. -/
def decide (prior : Option Listing) (catalog : Snapshot) (files : List File) (c : Candidate) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !c.registryMatches then .reject .wrongRegistry
  else if catalog.sequence < c.listing.catalogSequence then .reject .laterCatalog
  else if c.listing.catalogSequence = catalog.sequence ∧ c.listing.catalogHash ≠ catalog.payloadHash then .reject .otherCatalog
  else if !c.listing.entries.all (fileThere files) then .reject .unlistedFile
  else match prior with
    | none => .accept
    | some t =>
      if c.listing.number < t.number then .reject .rollback
      else if c.listing.number = t.number then
        (if c.listing.payloadHash = t.payloadHash then .accept else .reject .equivocation)
      else if c.listing.number = t.number + 1 ∧ c.listing.previousHash ≠ some t.payloadHash then .reject .brokenChain
      else match keeps t.entries c.listing.entries with
        | some r => .reject r
        | none => .accept

/-! ## Which toolchain is promoted -/

/-- The state of a toolchain in the catalog. -/
def statusOf (s : Snapshot) (toolchain : String) : Option Status :=
  (s.toolchains.find? (fun t => t.id == toolchain)).map (·.status)

/-- The state of a toolchain's file in the platform list. -/
def fileStatus (files : List File) (toolchain platform : String) : Option Status :=
  (files.find? (isFile toolchain platform)).map (·.status)

/-- Whether an entry counts for a platform: it was not taken back, and its toolchain may be used afresh there. -/
def stands (s : Snapshot) (files : List File) (platform : String) (e : Entry) : Bool :=
  e.platform == platform && e.takenBack.isNone &&
  fileUse (statusOf s e.toolchain) (fileStatus files e.toolchain e.platform) .fresh == .allow

/-- The last entry that a test holds for. -/
def lastWith (p : Entry → Bool) : List Entry → Option Entry
  | [] => none
  | e :: rest =>
    match lastWith p rest with
    | some found => some found
    | none => if p e then some e else none

/-- The toolchain that is promoted for a platform, whatever rack asks. -/
def standing (s : Snapshot) (files : List File) (platform : String) (entries : List Entry) : Option Entry :=
  lastWith (stands s files platform) entries

/-- The toolchain that is promoted for a computer with this rack: the last that the rack can use. -/
def current (s : Snapshot) (files : List File) (platform : String) (rack : Version) (entries : List Entry) : Option Entry :=
  lastWith (fun e => stands s files platform e && e.rack.le rack) entries

/-- The promoted toolchain that this rack is too old for, if it is. -/
def waits (s : Snapshot) (files : List File) (platform : String) (rack : Version) (entries : List Entry) : Option Entry :=
  match standing s files platform entries with
  | none => none
  | some e => if e.rack.le rack then none else some e

/-- The oldest rack that can use a toolchain on a platform, if it was ever promoted there. -/
def needs (platform toolchain : String) (entries : List Entry) : Option Version :=
  (lastWith (fun e => e.platform == platform && e.toolchain == toolchain) entries).map (·.rack)

/-! ## The registry's step -/

/-- A change the maintainer makes. -/
inductive Event where
  | promote (entry : Entry)
  /-- Take a toolchain back on a platform, so that the one before it is promoted again. -/
  | takeBack (platform toolchain reason : String)
  deriving DecidableEq, Repr

/-- Why an event is refused. -/
inductive Refusal where
  | platformUnknown
  /-- The new entry says that it was taken back. -/
  | takenBackAlready
  /-- The toolchain, or its file for the platform, is not there or not active. -/
  | fileUnusable
  /-- The toolchain that is promoted is as new, or newer. -/
  | notNewer
  /-- The toolchain is not promoted there, or was taken back. -/
  | notPromoted
  /-- No earlier toolchain could take its place. -/
  | noneBefore
  deriving DecidableEq, Repr

/-- What an event does: the entries after it, or why it is refused. -/
inductive Outcome where
  | ok (entries : List Entry)
  | refused (reason : Refusal)
  deriving DecidableEq, Repr

/-- Whether an entry is a toolchain's on a platform, and was not taken back. -/
def promotedAs (platform toolchain : String) (e : Entry) : Bool :=
  e.platform == platform && e.toolchain == toolchain && e.takenBack.isNone

/-- An entry, taken back when it is one of the toolchain on the platform. -/
def withdraw (platform toolchain reason : String) (e : Entry) : Entry :=
  if promotedAs platform toolchain e then { e with takenBack := some reason } else e

/-- The entries after an event, or why it is refused. `known` are the platforms that this registry publishes for. -/
def apply (known : List String) (s : Snapshot) (files : List File) (entries : List Entry) : Event → Outcome
  | .promote e =>
    if !known.contains e.platform then .refused .platformUnknown
    else if e.takenBack ≠ none then .refused .takenBackAlready
    else if !stands s files e.platform e then .refused .fileUnusable
    else match standing s files e.platform entries with
      | none => .ok (entries ++ [e])
      | some now => if e.number.le now.number then .refused .notNewer else .ok (entries ++ [e])
  | .takeBack platform toolchain reason =>
    if !entries.any (promotedAs platform toolchain) then .refused .notPromoted
    else
      let left := entries.map (withdraw platform toolchain reason)
      if (standing s files platform left).isNone then .refused .noneBefore else .ok left

/-! ## What a command does about it -/

/-- The commands that take note of a promoted toolchain. -/
inductive Moment where
  | setup
  | init
  /-- `rack toolchain update`. -/
  | update
  /-- Any other command, which asks nothing. -/
  | other
  deriving DecidableEq, Repr

/-- What is known where a command runs. -/
structure Here where
  /-- The user's default toolchain. -/
  own : Option Version
  /-- It was taken back, or may not be used afresh. -/
  withdrawn : Bool
  /-- The toolchain that is promoted for this computer. -/
  promoted : Option Version
  /-- The toolchain that the user was last asked about and did not want. -/
  declined : Option Version
  deriving DecidableEq, Repr

/-- The toolchain to start from while a rack still names one itself: the promoted one, or the rack's own where that is newer and was
not taken back. -/
def withShipped (shipped : Version) (takenBack : Bool) (promoted : Option Version) : Option Version :=
  match promoted with
  | none => if takenBack then none else some shipped
  | some p => if !takenBack && !shipped.le p then some shipped else some p

/-- The promoted toolchain, where it is to take the place of the user's: it is newer, or the user's was withdrawn. -/
def offered (h : Here) : Option Version :=
  match h.promoted, h.own with
  | none, _ => none
  | some p, none => some p
  | some p, some d => if p = d then none else if h.withdrawn || !p.le d then some p else none

/-- What a command does about the promoted toolchain. -/
inductive Act where
  /-- Go on with what is there. -/
  | keep
  /-- Install it, and make it the default. -/
  | take (toolchain : Version)
  /-- Ask whether to. -/
  | ask (toolchain : Version)
  /-- Change nothing and say how to answer: nobody is there to be asked. -/
  | unanswered (toolchain : Version)
  deriving DecidableEq, Repr

/-- What a command does, at a terminal or not, and with `--yes` or not. -/
def act (m : Moment) (terminal yes : Bool) (h : Here) : Act :=
  match m, offered h with
  | .other, _ => .keep
  | _, none => .keep
  | .update, some p => if yes || h.own.isNone then .take p else if terminal then .ask p else .unanswered p
  | _, some p => if h.own.isNone then .take p else if terminal && h.declined ≠ some p then .ask p else .keep

/-- A command at `now`: the promoted toolchain that it tells, if it tells one, and when one was last told. -/
def tell (s : Setting) (notifiedAt : Nat) (h : Here) (now : Nat) : Option Version × Nat :=
  match offered h with
  | none => (none, notifiedAt)
  | some p =>
    if allowed s && h.own.isSome && h.declined ≠ some p && elapsed notifiedAt now then (some p, now) else (none, notifiedAt)

end Rack.Promotions
