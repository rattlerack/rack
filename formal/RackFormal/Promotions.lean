/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The promotion list of specification section 7.4: a signed list with a number of its own, which
says for each platform which toolchains were promoted, one after another. It names a toolchain's
file of the platform list and repeats nothing of it. `decide` is whether a client takes a list,
`current` which toolchain is promoted for a computer, `waits` the one that only a newer rack could
use, `place` what a toolchain is there, `byNumber` whether one that is asked for by its number may be
used, `withdrawn` whether one gives way to another, and `apply` the registry's step for each event
that changes the list. `act` and `tell` are what a command does about a promoted toolchain that is not
the user's default. rack's crates/trust, crates/publish and crates/release follow these definitions; a
defect is fixed here first.

A list grows without breaking a client that knows less. What the client does not know of it is in
`other`, and is passed over. What it may not pass over has a name, which the list or the entry says
that it `needs`. Times are seconds.
-/
import RackFormal.Platforms
import RackFormal.SelfUpdate

namespace Rack.Promotions

open Rack.Catalog (Status Snapshot Use UseVerdict)
open Rack.Platforms (File isFile fileUse)
open Rack.Project (Version)
open Rack.SelfUpdate (Setting allowed elapsed)

/-- That a toolchain was promoted for a platform. -/
structure Entry where
  /-- Any name: one that a client does not know is another computer's. -/
  platform : String
  /-- The toolchain's id, as the catalog and the platform list have it. -/
  toolchain : String
  /-- The same id, read as a version. -/
  number : Version
  /-- The oldest rack that can use it. -/
  rack : Version
  promotedAt : Nat
  /-- What a rack has to understand beyond the first form of an entry to use this one, by name. -/
  needs : List String
  /-- Why it was taken back, if it was. -/
  takenBack : Option String
  /-- The fields that the client does not know. -/
  other : List (String × String)
  deriving DecidableEq, Repr

/-- The parts of a promotion list the decision reads. `catalogSequence` and `catalogHash` are those of
the catalog whose platform list has each file that is named here. -/
structure Listing where
  number : Nat
  payloadHash : String
  previousHash : Option String
  catalogSequence : Nat
  catalogHash : String
  /-- What a rack has to understand beyond the first form of a list to take this one, by name. -/
  needs : List String
  entries : List Entry
  /-- The fields that the client does not know. -/
  other : List (String × String)
  deriving DecidableEq, Repr

/-- A fetched promotion list, as facts about its envelope and payload. -/
structure Candidate where
  keyMatches : Bool
  signatureValid : Bool
  registryMatches : Bool
  listing : Listing
  deriving DecidableEq, Repr

/-- Who reads a list: a rack on a computer. -/
structure Client where
  platform : String
  rack : Version
  /-- The names that it understands where a list or an entry needs them. -/
  understands : List String
  deriving DecidableEq, Repr

/-- Those of some names that a client does not understand. -/
def unknown (c : Client) (needs : List String) : List String := needs.filter (!c.understands.contains ·)

/-- Whether a client can use the toolchain of an entry. -/
def usableBy (c : Client) (e : Entry) : Bool := e.rack.le c.rack && (unknown c e.needs).isEmpty

/-- Why a promotion list is refused. -/
inductive Reason where
  | wrongKey
  | badSignature
  /-- It needs something that the client does not understand, which then reads nothing more of it. -/
  | needsNewerRack
  | wrongRegistry
  /-- It was made with a later catalog than the one at hand. -/
  | laterCatalog
  /-- It was made with another catalog of the number at hand. -/
  | otherCatalog
  /-- It names a toolchain for the client's platform that the platform list has no file of there. -/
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

/-- What, if anything, a newer list breaks of an entry. A field that the client does not know may have come, gone or changed. -/
def entryBreak (old new : Entry) : Option Reason :=
  if { new with takenBack := old.takenBack, other := old.other } ≠ old then some .entryChanged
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
def decide (prior : Option Listing) (catalog : Snapshot) (files : List File) (client : Client) (c : Candidate) : Verdict :=
  if !c.keyMatches then .reject .wrongKey
  else if !c.signatureValid then .reject .badSignature
  else if !(unknown client c.listing.needs).isEmpty then .reject .needsNewerRack
  else if !c.registryMatches then .reject .wrongRegistry
  else if catalog.sequence < c.listing.catalogSequence then .reject .laterCatalog
  else if c.listing.catalogSequence = catalog.sequence ∧ c.listing.catalogHash ≠ catalog.payloadHash then .reject .otherCatalog
  else if !c.listing.entries.all (fun e => e.platform != client.platform || fileThere files e) then .reject .unlistedFile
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
def current (s : Snapshot) (files : List File) (c : Client) (entries : List Entry) : Option Entry :=
  lastWith (fun e => stands s files c.platform e && usableBy c e) entries

/-- The promoted toolchain that this rack cannot use, if it cannot. -/
def waits (s : Snapshot) (files : List File) (c : Client) (entries : List Entry) : Option Entry :=
  match standing s files c.platform entries with
  | none => none
  | some e => if usableBy c e then none else some e

/-- The last promotion of a toolchain on a platform, which alone counts for it. -/
def entryOf (platform toolchain : String) (entries : List Entry) : Option Entry :=
  lastWith (fun e => e.platform == platform && e.toolchain == toolchain) entries

/-- What a toolchain is for a computer. -/
inductive Place where
  | never
  /-- The one that is promoted. -/
  | promoted
  /-- It was promoted, and another has its place. -/
  | was
  /-- It is the one that is promoted, and this rack cannot use it. -/
  | waits
  | takenBack (reason : String)
  deriving DecidableEq, Repr

def place (s : Snapshot) (files : List File) (c : Client) (entries : List Entry) (toolchain : String) : Place :=
  match entryOf c.platform toolchain entries with
  | none => .never
  | some e =>
    match e.takenBack with
    | some reason => .takenBack reason
    | none =>
      if (current s files c entries).any (·.toolchain == toolchain) then .promoted
      else if (waits s files c entries).any (·.toolchain == toolchain) then .waits
      else .was

/-- Whether a toolchain that is asked for by its number may be used. -/
inductive ByNumber where
  /-- As far as the catalog and the platform list let it. -/
  | listed (verdict : UseVerdict)
  /-- This rack cannot use it, as its promotion says. -/
  | needsNewerRack (entry : Entry)
  deriving DecidableEq, Repr

/-- Any toolchain that is published may be asked for, promoted or not. Only a promotion says which rack one needs. -/
def byNumber (s : Snapshot) (files : List File) (c : Client) (entries : List Entry) (toolchain : String) (use : Use) : ByNumber :=
  let verdict := fileUse (statusOf s toolchain) (fileStatus files toolchain c.platform) use
  if verdict = .allow ∨ verdict = .allowWithWarning then
    match (entryOf c.platform toolchain entries).filter (!usableBy c ·) with
    | some e => .needsNewerRack e
    | none => .listed verdict
  else .listed verdict

/-- Whether a toolchain that somebody has as the default gives way to the one that is promoted, be that older: it was taken back, or
could not be taken afresh. -/
def withdrawn (s : Snapshot) (files : List File) (c : Client) (entries : List Entry) (toolchain : String) : Bool :=
  (entryOf c.platform toolchain entries).any (·.takenBack.isSome) || byNumber s files c entries toolchain .fresh != .listed .allow

/-! ## The registry's step -/

/-- A change the maintainer makes. -/
inductive Event where
  | promote (entry : Entry)
  /-- Take a toolchain back on a platform, so that the one before it is promoted again. -/
  | takeBack (platform toolchain reason : String)
  deriving DecidableEq, Repr

/-- Why an event is refused. -/
inductive Refusal where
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

/-- The entries after an event, or why it is refused. A platform that the registry does not publish for has no file, so nothing is
promoted there. -/
def apply (s : Snapshot) (files : List File) (entries : List Entry) : Event → Outcome
  | .promote e =>
    if e.takenBack ≠ none then .refused .takenBackAlready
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
  /-- It gives way to the promoted one, as `withdrawn` says. -/
  withdrawn : Bool
  /-- The toolchain that is promoted for this computer. -/
  promoted : Option Version
  /-- The toolchain that the user was last asked about and did not want. -/
  declined : Option Version
  deriving DecidableEq, Repr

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
  /-- Stop and say why: there is no promoted toolchain to take, and rack guesses none. -/
  | stop
  deriving DecidableEq, Repr

/-- What a command does, at a terminal or not, and with `--yes` or not. -/
def act (m : Moment) (terminal yes : Bool) (h : Here) : Act :=
  match m, offered h with
  | .other, _ => .keep
  | _, none => if h.promoted.isNone && (m = .update || h.own.isNone) then .stop else .keep
  | .update, some p => if yes || h.own.isNone then .take p else if terminal then .ask p else .unanswered p
  | _, some p => if h.own.isNone then .take p else if terminal && h.declined ≠ some p then .ask p else .keep

/-- A command at `now`: the promoted toolchain that it tells, if it tells one, and when one was last told. -/
def tell (s : Setting) (notifiedAt : Nat) (h : Here) (now : Nat) : Option Version × Nat :=
  match offered h with
  | none => (none, notifiedAt)
  | some p =>
    if allowed s && h.own.isSome && h.declined ≠ some p && elapsed notifiedAt now then (some p, now) else (none, notifiedAt)

end Rack.Promotions
