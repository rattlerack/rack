/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about promoted toolchains guarantee, proved, and registered with lungo as
claims about `decide`, `current`, `waits`, `place`, `byNumber`, `withdrawn`, `apply`, `act` and `tell`.
-/
import Lungo
import RackFormal.Promotions
import RackFormal.ProjectLaws
import RackFormal.SelfUpdateLaws

namespace Rack.Promotions

open Rack.Catalog (Status Snapshot Use UseVerdict)
open Rack.Platforms (File isFile fileUse)
open Rack.Project (Version)
open Rack.SelfUpdate (Setting allowed elapsed elapsed_within interval)

/-! ## Taking a list -/

/-- What `decide` asks of a list against the newest one taken before. -/
def After : Option Listing → Candidate → Prop
  | none, _ => True
  | some t, c =>
    (c.listing.number = t.number ∧ c.listing.payloadHash = t.payloadHash) ∨
    (t.number < c.listing.number ∧
      (c.listing.number = t.number + 1 → c.listing.previousHash = some t.payloadHash) ∧
      keeps t.entries c.listing.entries = none)

/-- What `decide` asks of a list with the catalog and the platform list at hand. -/
def With (s : Snapshot) (files : List File) (client : Client) (c : Candidate) : Prop :=
  c.listing.catalogSequence ≤ s.sequence ∧
  (c.listing.catalogSequence = s.sequence → c.listing.catalogHash = s.payloadHash) ∧
  c.listing.entries.all (fun e => e.platform != client.platform || fileThere files e) = true

theorem of_accept {p : Option Listing} {s : Snapshot} {files : List File} {client : Client} {c : Candidate}
    (h : decide p s files client c = .accept) :
    c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true ∧ With s files client c ∧ After p c ∧
      unknown client c.listing.needs = [] := by
  unfold decide at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  rename_i hk hs hu hr hl ho hf
  have hf := by simpa only [Bool.not_eq_true, Bool.not_eq_false'] using hf
  refine ⟨by simpa using hk, by simpa using hs, by simpa using hr, ⟨by omega, ?_, hf⟩, ?_, by simpa using hu⟩
  · intro he
    by_cases hh : c.listing.catalogHash = s.payloadHash
    · exact hh
    · exact absurd ⟨he, hh⟩ ho
  cases p with
  | none => trivial
  | some t =>
    simp only at h
    split at h; · simp at h
    rename_i hlt
    split at h
    · rename_i heq
      split at h
      · rename_i hh; exact .inl ⟨heq, hh⟩
      · simp at h
    rename_i hne
    split at h; · simp at h
    rename_i hc
    refine .inr ⟨by omega, ?_, ?_⟩
    · intro hn
      by_cases hv : c.listing.previousHash = some t.payloadHash
      · exact hv
      · exact absurd ⟨hn, hv⟩ hc
    · cases hb : keeps t.entries c.listing.entries with
      | none => rfl
      | some r => simp [hb] at h

/-- The type of a decision on a promotion list. -/
abbrev Decision := Option Listing → Snapshot → List File → Client → Candidate → Verdict

/-- An accepted list carries the embedded key's id, a valid signature, and the embedded registry's id. -/
@[lungo_spec "lungo.property"]
def Authentic (f : Decision) : Prop :=
  ∀ p s files client c, f p s files client c = .accept → c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true

/-- An accepted list was made with the catalog at hand or an earlier one, and names only files that the platform list has, as far as its own
platform goes. What is promoted on another is not its to check. -/
@[lungo_spec "lungo.property"]
def NamesWhatIsListed (f : Decision) : Prop :=
  ∀ p s files client c, f p s files client c = .accept →
    c.listing.catalogSequence ≤ s.sequence ∧
    (c.listing.catalogSequence = s.sequence → c.listing.catalogHash = s.payloadHash) ∧
    (∀ e ∈ c.listing.entries, e.platform = client.platform → ∃ x ∈ files, x.toolchain = e.toolchain ∧ x.platform = e.platform)

/-- An accepted list is never older than the one taken before, and one of the same number is the same. -/
@[lungo_spec "lungo.property"]
def NoRollback (f : Decision) : Prop :=
  ∀ t s files client c, f (some t) s files client c = .accept →
    t.number ≤ c.listing.number ∧ (c.listing.number = t.number → c.listing.payloadHash = t.payloadHash)

/-- An accepted list one number ahead chains to the one taken before. -/
@[lungo_spec "lungo.property"]
def Chained (f : Decision) : Prop :=
  ∀ t s files client c, f (some t) s files client c = .accept → c.listing.number = t.number + 1 → c.listing.previousHash = some t.payloadHash

/-- An accepted newer list has every entry of the older in its place, the same in all that the first form has but that it may have
been taken back since; one that was taken back stays so, for the same reason. -/
@[lungo_spec "lungo.property"]
def Preserves (f : Decision) : Prop :=
  ∀ t s files client c, f (some t) s files client c = .accept → t.number < c.listing.number →
    ∀ (i : Nat) (o : Entry), t.entries[i]? = some o → ∃ n, c.listing.entries[i]? = some n ∧
      { n with takenBack := o.takenBack, other := o.other } = o ∧ (o.takenBack ≠ none → n.takenBack = o.takenBack)

theorem entryBreak_eq_none {o n : Entry} : entryBreak o n = none ↔
    { n with takenBack := o.takenBack, other := o.other } = o ∧ (o.takenBack ≠ none → n.takenBack = o.takenBack) := by
  unfold entryBreak
  constructor
  · intro h
    split at h; · simp at h
    rename_i hc
    split at h; · simp at h
    rename_i hr
    refine ⟨by simpa using hc, fun hb => ?_⟩
    by_cases he : n.takenBack = o.takenBack
    · exact he
    · exact absurd ⟨hb, he⟩ hr
  · rintro ⟨hc, hr⟩
    rw [ite_eq_right (by simpa using hc), ite_eq_right (fun hb => hb.2 (hr hb.1))]

theorem keeps_at : ∀ {os ns : List Entry}, keeps os ns = none → ∀ (i : Nat) (o : Entry), os[i]? = some o →
    ∃ n, ns[i]? = some n ∧ { n with takenBack := o.takenBack, other := o.other } = o ∧ (o.takenBack ≠ none → n.takenBack = o.takenBack)
  | [], _, _, _, _, ho => by simp at ho
  | _ :: _, [], h, _, _, _ => by simp [keeps] at h
  | o :: os, n :: ns, h, i, x, hx => by
    simp only [keeps] at h
    cases hb : entryBreak o n with
    | some r => simp [hb] at h
    | none =>
      simp only [hb] at h
      cases i with
      | zero =>
        simp only [List.getElem?_cons_zero, Option.some.injEq] at hx
        subst hx
        exact ⟨n, by simp, entryBreak_eq_none.mp hb⟩
      | succ i =>
        simp only [List.getElem?_cons_succ] at hx ⊢
        exact keeps_at h i x hx

@[lungo_claim "lungo.law" subject decide spec Authentic]
theorem decide_authentic : Authentic decide := by
  intro p s files client c h
  have := of_accept h
  exact ⟨this.1, this.2.1, this.2.2.1⟩

@[lungo_claim "lungo.law" subject decide spec NamesWhatIsListed]
theorem decide_names_what_is_listed : NamesWhatIsListed decide := by
  intro p s files client c h
  obtain ⟨h₁, h₂, h₃⟩ := (of_accept h).2.2.2.1
  refine ⟨h₁, h₂, fun e he hp => ?_⟩
  simpa [fileThere, isFile, hp] using List.all_eq_true.mp h₃ e he

@[lungo_claim "lungo.law" subject decide spec NoRollback]
theorem decide_no_rollback : NoRollback decide := by
  intro t s files client c h
  rcases (of_accept h).2.2.2.2.1 with ⟨he, hh⟩ | ⟨hlt, _, _⟩
  · exact ⟨by omega, fun _ => hh⟩
  · exact ⟨by omega, fun he => by omega⟩

@[lungo_claim "lungo.law" subject decide spec Chained]
theorem decide_chained : Chained decide := by
  intro t s files client c h hn
  rcases (of_accept h).2.2.2.2.1 with ⟨he, _⟩ | ⟨_, hc, _⟩
  · omega
  · exact hc hn

@[lungo_claim "lungo.law" subject decide spec Preserves]
theorem decide_preserves : Preserves decide := by
  intro t s files client c h hlt
  rcases (of_accept h).2.2.2.2.1 with ⟨he, _⟩ | ⟨_, _, hk⟩
  · omega
  · exact keeps_at hk

/-- A list that needs something which the client does not understand is refused. -/
@[lungo_spec "lungo.property"]
def UnderstandsWhatIsNeeded (f : Decision) : Prop :=
  ∀ p s files client c, f p s files client c = .accept → ∀ n ∈ c.listing.needs, n ∈ client.understands

theorem unknown_nil {c : Client} {needs : List String} : unknown c needs = [] ↔ ∀ n ∈ needs, n ∈ c.understands := by
  simp [unknown]

@[lungo_claim "lungo.law" subject decide spec UnderstandsWhatIsNeeded]
theorem decide_understands_what_is_needed : UnderstandsWhatIsNeeded decide := by
  intro p s files client c h
  exact unknown_nil.mp (of_accept h).2.2.2.2.2

/-- A list that needs more is taken only where it would be taken without that. -/
@[lungo_spec "lungo.property"]
def NeedingMoreTakesNothing (f : Decision) : Prop :=
  ∀ p s files client c more, f p s files client { c with listing := { c.listing with needs := c.listing.needs ++ more } } = .accept →
    f p s files client c = .accept

@[lungo_claim "lungo.law" subject decide spec NeedingMoreTakesNothing]
theorem decide_needing_more_takes_nothing : NeedingMoreTakesNothing decide := by
  intro p s files client c more h
  have hm := unknown_nil.mp (of_accept h).2.2.2.2.2
  have h₁ : unknown client (c.listing.needs ++ more) = [] := unknown_nil.mpr hm
  have h₂ : unknown client c.listing.needs = [] := unknown_nil.mpr fun n hn => hm n (List.mem_append_left _ hn)
  simp only [decide, h₁] at h
  simp only [decide, h₂]
  exact h

/-- An entry without the fields that a client does not know. -/
def Entry.plain (e : Entry) : Entry := { e with other := [] }

/-- A list without them. -/
def Listing.plain (l : Listing) : Listing := { l with entries := l.entries.map Entry.plain, other := [] }

/-- The fields that a client does not know change nothing of whether it takes a list, whichever list has them. -/
@[lungo_spec "lungo.property"]
def PassesOverUnknownFields (f : Decision) : Prop :=
  ∀ p s files client c, f (p.map Listing.plain) s files client { c with listing := c.listing.plain } = f p s files client c

theorem entryBreak_plain (o n : Entry) : entryBreak o.plain n.plain = entryBreak o n := by
  obtain ⟨_, _, _, _, _, _, _, _⟩ := o
  obtain ⟨_, _, _, _, _, _, _, _⟩ := n
  simp only [entryBreak, Entry.plain, Entry.mk.injEq, and_true, ne_eq]
  congr

theorem keeps_plain : ∀ os ns : List Entry, keeps (os.map Entry.plain) (ns.map Entry.plain) = keeps os ns
  | [], ns => by cases ns <;> rfl
  | _ :: _, [] => rfl
  | o :: os, n :: ns => by simp only [List.map_cons, keeps, entryBreak_plain, keeps_plain os ns]

@[lungo_claim "lungo.law" subject decide spec PassesOverUnknownFields]
theorem decide_passes_over_unknown_fields : PassesOverUnknownFields decide := by
  intro p s files client c
  have hall : (c.listing.entries.map Entry.plain).all (fun e => e.platform != client.platform || fileThere files e) =
      c.listing.entries.all (fun e => e.platform != client.platform || fileThere files e) := by
    rw [List.all_map]; rfl
  cases p with
  | none => simp only [decide, Listing.plain, Option.map_none, hall]
  | some t => simp only [decide, Listing.plain, Option.map_some, hall, keeps_plain]; rfl

/-! ## Which toolchain is promoted -/

theorem lastWith_some {p : Entry → Bool} : ∀ {es : List Entry} {e : Entry}, lastWith p es = some e →
    p e = true ∧ ∃ before after, es = before ++ e :: after ∧ ∀ x ∈ after, p x = false
  | [], _, h => by simp [lastWith] at h
  | a :: rest, e, h => by
    simp only [lastWith] at h
    cases hr : lastWith p rest with
    | some found =>
      simp only [hr, Option.some.injEq] at h
      subst h
      obtain ⟨hp, before, after, he, ha⟩ := lastWith_some hr
      exact ⟨hp, a :: before, after, by simp [he], ha⟩
    | none =>
      simp only [hr] at h
      split at h
      · rename_i hp
        simp only [Option.some.injEq] at h
        subst h
        refine ⟨hp, [], rest, rfl, ?_⟩
        exact lastWith_none_all hr
      · simp at h
where
  lastWith_none_all {p : Entry → Bool} : ∀ {es : List Entry}, lastWith p es = none → ∀ x ∈ es, p x = false
    | [], _, _, hx => by simp at hx
    | a :: rest, h, x, hx => by
      simp only [lastWith] at h
      cases hr : lastWith p rest with
      | some found => simp [hr] at h
      | none =>
        simp only [hr] at h
        split at h
        · simp at h
        · rename_i hp
          rcases List.mem_cons.mp hx with rfl | hx
          · simpa using hp
          · exact lastWith_none_all hr x hx

theorem lastWith_none {p : Entry → Bool} {es : List Entry} (h : lastWith p es = none) : ∀ x ∈ es, p x = false :=
  lastWith_some.lastWith_none_all h

theorem lastWith_append {p : Entry → Bool} {e : Entry} (hp : p e = true) : ∀ es : List Entry, lastWith p (es ++ [e]) = some e
  | [] => by simp [lastWith, hp]
  | _ :: rest => by simp [lastWith, lastWith_append hp rest]

theorem stands_iff {s : Snapshot} {files : List File} {platform : String} {e : Entry} :
    stands s files platform e = true ↔ e.platform = platform ∧ e.takenBack = none ∧
      fileUse (statusOf s e.toolchain) (fileStatus files e.toolchain e.platform) .fresh = .allow := by
  simp [stands, and_assoc]

theorem usableBy_iff {c : Client} {e : Entry} : usableBy c e = true ↔ e.rack.le c.rack = true ∧ ∀ n ∈ e.needs, n ∈ c.understands := by
  simp [usableBy, unknown]

/-- The type of the choice of the toolchain that is promoted for a computer. -/
abbrev Choosing := Snapshot → List File → Client → List Entry → Option Entry

/-- The toolchain that is promoted is one that the list promotes for this very platform and did not take back, that may be used afresh,
and that this rack can use, which understands all that it needs. A published toolchain that no entry names is never given. -/
@[lungo_spec "lungo.property"]
def GivesOnlyWhatWasPromoted (f : Choosing) : Prop :=
  ∀ s files c es e, f s files c es = some e →
    e ∈ es ∧ e.platform = c.platform ∧ e.takenBack = none ∧ e.rack.le c.rack = true ∧ (∀ n ∈ e.needs, n ∈ c.understands) ∧
    fileUse (statusOf s e.toolchain) (fileStatus files e.toolchain e.platform) .fresh = .allow

/-- It is the last of those, and there is one wherever any is. -/
@[lungo_spec "lungo.property"]
def GivesTheLast (f : Choosing) : Prop :=
  ∀ s files c es, (∀ e, f s files c es = some e →
      ∃ before after, es = before ++ e :: after ∧ ∀ x ∈ after, ¬(stands s files c.platform x = true ∧ usableBy c x = true)) ∧
    (f s files c es = none → ∀ x ∈ es, ¬(stands s files c.platform x = true ∧ usableBy c x = true))

/-- An entry that is not for a client: of another platform, or one that needs what the client does not understand. -/
def Strange (c : Client) (e : Entry) : Prop := e.platform ≠ c.platform ∨ ∃ n ∈ e.needs, n ∉ c.understands

/-- An entry that is not for the client changes nothing, wherever it stands in the list. -/
@[lungo_spec "lungo.property"]
def PassesOverStrangeEntries (f : Choosing) : Prop :=
  ∀ s files c before x after, Strange c x → f s files c (before ++ x :: after) = f s files c (before ++ after)

/-- The fields that a client does not know change nothing of what it is given. -/
@[lungo_spec "lungo.property"]
def ReadsOnlyWhatItKnows (f : Choosing) : Prop :=
  ∀ s files c es, f s files c (es.map Entry.plain) = (f s files c es).map Entry.plain

theorem lastWith_skip {p : Entry → Bool} {x : Entry} (hx : p x = false) (after : List Entry) : ∀ before : List Entry,
    lastWith p (before ++ x :: after) = lastWith p (before ++ after)
  | [] => by
    simp only [List.nil_append, lastWith, hx, Bool.false_eq_true, ite_false]
    cases lastWith p after <;> rfl
  | a :: rest => by simp only [List.cons_append, lastWith, lastWith_skip hx after rest]

theorem lastWith_plain {p : Entry → Bool} (hp : ∀ e, p e.plain = p e) : ∀ es : List Entry,
    lastWith p (es.map Entry.plain) = (lastWith p es).map Entry.plain
  | [] => rfl
  | a :: rest => by
    simp only [List.map_cons, lastWith, lastWith_plain hp rest, hp a]
    cases lastWith p rest with
    | some _ => rfl
    | none => cases p a <;> rfl

@[lungo_claim "lungo.law" subject current spec GivesOnlyWhatWasPromoted]
theorem current_gives_only_what_was_promoted : GivesOnlyWhatWasPromoted current := by
  intro s files c es e h
  obtain ⟨hp, before, after, he, _⟩ := lastWith_some h
  simp only [Bool.and_eq_true] at hp
  obtain ⟨h₁, h₂, h₃⟩ := stands_iff.mp hp.1
  obtain ⟨h₄, h₅⟩ := usableBy_iff.mp hp.2
  exact ⟨by simp [he], h₁, h₂, h₄, h₅, h₃⟩

@[lungo_claim "lungo.law" subject current spec GivesTheLast]
theorem current_gives_the_last : GivesTheLast current := by
  intro s files c es
  constructor
  · intro e h
    obtain ⟨_, before, after, he, ha⟩ := lastWith_some h
    refine ⟨before, after, he, fun x hx hc => ?_⟩
    simpa [hc.1, hc.2] using ha x hx
  · intro h x hx hc
    simpa [hc.1, hc.2] using lastWith_none h x hx

theorem not_usable_of_needs {c : Client} {e : Entry} (h : ∃ n ∈ e.needs, n ∉ c.understands) : usableBy c e = false := by
  cases hu : usableBy c e with
  | false => rfl
  | true =>
    obtain ⟨n, hn, hx⟩ := h
    exact absurd ((usableBy_iff.mp hu).2 n hn) hx

theorem strange_not_given {s : Snapshot} {files : List File} {c : Client} {x : Entry} (h : Strange c x) :
    (stands s files c.platform x && usableBy c x) = false := by
  rcases h with h | h
  · simp [stands, h]
  · simp [not_usable_of_needs h]

@[lungo_claim "lungo.law" subject current spec PassesOverStrangeEntries]
theorem current_passes_over_strange_entries : PassesOverStrangeEntries current := by
  intro s files c before x after h
  exact lastWith_skip (p := fun e => stands s files c.platform e && usableBy c e) (strange_not_given h) after before

@[lungo_claim "lungo.law" subject current spec ReadsOnlyWhatItKnows]
theorem current_reads_only_what_it_knows : ReadsOnlyWhatItKnows current := by
  intro s files c es
  exact lastWith_plain (fun _ => rfl) es

/-- A rack is told to be too old exactly where it cannot use the toolchain that is promoted. -/
@[lungo_spec "lungo.property"]
def WaitsForANewerRack (f : Choosing) : Prop :=
  ∀ s files c es e, f s files c es = some e ↔ standing s files c.platform es = some e ∧ usableBy c e = false

@[lungo_claim "lungo.law" subject waits spec WaitsForANewerRack]
theorem waits_for_a_newer_rack : WaitsForANewerRack waits := by
  intro s files c es e
  unfold waits
  cases hs : standing s files c.platform es with
  | none => simp
  | some x =>
    cases hr : usableBy c x with
    | true =>
      simp only [hr, ite_true, Option.some.injEq]
      constructor
      · intro h; simp at h
      · rintro ⟨rfl, hf⟩; simp [hr] at hf
    | false =>
      simp only [hr, Bool.false_eq_true, ite_false, Option.some.injEq]
      constructor
      · rintro rfl; exact ⟨rfl, hr⟩
      · exact fun h => h.1

theorem entryOf_some {platform toolchain : String} {es : List Entry} {e : Entry} (h : entryOf platform toolchain es = some e) :
    e ∈ es ∧ e.platform = platform ∧ e.toolchain = toolchain := by
  obtain ⟨hp, before, after, he, _⟩ := lastWith_some h
  simp only [Bool.and_eq_true, beq_iff_eq] at hp
  exact ⟨by simp [he], hp.1, hp.2⟩

theorem entryOf_none {platform toolchain : String} {es : List Entry} (h : entryOf platform toolchain es = none) :
    ∀ e ∈ es, ¬(e.platform = platform ∧ e.toolchain = toolchain) := by
  intro e he hc
  simpa [hc.1, hc.2] using lastWith_none h e he

/-- The type of what a toolchain is for a computer. -/
abbrev Placing := Snapshot → List File → Client → List Entry → String → Place

/-- A toolchain is called promoted exactly where it is the one that is given and its last promotion was not taken back, and is said to
have never been promoted exactly where no entry for this platform names it. -/
@[lungo_spec "lungo.property"]
def SaysWhatItIs (f : Placing) : Prop :=
  ∀ s files c es t,
    (f s files c es t = .never ↔ ∀ e ∈ es, ¬(e.platform = c.platform ∧ e.toolchain = t)) ∧
    (f s files c es t = .promoted → ∃ e, current s files c es = some e ∧ e.toolchain = t) ∧
    (f s files c es t = .waits → ∃ e, waits s files c es = some e ∧ e.toolchain = t) ∧
    (∀ reason, f s files c es t = .takenBack reason ↔ ∃ e, entryOf c.platform t es = some e ∧ e.takenBack = some reason) ∧
    (f s files c es t = .was → (∀ e, current s files c es = some e → e.toolchain ≠ t) ∧ ∀ e, waits s files c es = some e → e.toolchain ≠ t)

@[lungo_claim "lungo.law" subject place spec SaysWhatItIs]
theorem place_says_what_it_is : SaysWhatItIs place := by
  intro s files c es t
  unfold place
  cases he : entryOf c.platform t es with
  | none => exact ⟨by simpa using entryOf_none he, by simp, by simp, by simp, by simp⟩
  | some e =>
    obtain ⟨hm, hp, ht⟩ := entryOf_some he
    have never : ¬∀ e ∈ es, ¬(e.platform = c.platform ∧ e.toolchain = t) := fun h => h e hm ⟨hp, ht⟩
    cases hb : e.takenBack with
    | some reason => simp only [hb]; exact ⟨iff_of_false (by simp) never, by simp, by simp, by simp [hb], by simp⟩
    | none =>
      refine ⟨iff_of_false ?_ never, ?_⟩ <;> cases hc : current s files c es <;> cases hw : waits s files c es <;> simp [hb] <;>
        (repeat' split) <;> simp_all

theorem entryOf_plain (platform toolchain : String) (es : List Entry) :
    entryOf platform toolchain (es.map Entry.plain) = (entryOf platform toolchain es).map Entry.plain :=
  lastWith_plain (fun _ => rfl) es

theorem current_plain (s : Snapshot) (files : List File) (c : Client) (es : List Entry) :
    current s files c (es.map Entry.plain) = (current s files c es).map Entry.plain :=
  lastWith_plain (fun _ => rfl) es

theorem waits_plain (s : Snapshot) (files : List File) (c : Client) (es : List Entry) :
    waits s files c (es.map Entry.plain) = (waits s files c es).map Entry.plain := by
  have h : standing s files c.platform (es.map Entry.plain) = (standing s files c.platform es).map Entry.plain :=
    lastWith_plain (fun _ => rfl) es
  unfold waits
  rw [h]
  cases standing s files c.platform es with
  | none => rfl
  | some e =>
    have hu : usableBy c e.plain = usableBy c e := rfl
    simp only [Option.map_some, hu]
    cases usableBy c e <;> rfl

/-- The fields that a client does not know change nothing of what a toolchain is for it. -/
@[lungo_spec "lungo.property"]
def PlacesByWhatItKnows (f : Placing) : Prop :=
  ∀ s files c es t, f s files c (es.map Entry.plain) t = f s files c es t

@[lungo_claim "lungo.law" subject place spec PlacesByWhatItKnows]
theorem place_by_what_it_knows : PlacesByWhatItKnows place := by
  intro s files c es t
  have same : ∀ o : Option Entry, (o.map Entry.plain).any (·.toolchain == t) = o.any (·.toolchain == t) := by
    intro o; cases o <;> rfl
  simp only [place, entryOf_plain, current_plain, waits_plain, same]
  cases entryOf c.platform t es <;> rfl

/-- The type of the answer about a toolchain that is asked for by its number. -/
abbrev Asking := Snapshot → List File → Client → List Entry → String → Use → ByNumber

/-- A revoked toolchain is never used, whatever a promotion says of it, and one that is not published never either: a promotion gives
nothing that the catalog and the platform list do not. -/
@[lungo_spec "lungo.property"]
def AddsNoLeave (f : Asking) : Prop :=
  ∀ s files c es t use v, f s files c es t use = .listed v → v = fileUse (statusOf s t) (fileStatus files t c.platform) use

/-- One that no entry for this platform names is used as far as it is published: that it was never promoted holds nothing back. -/
@[lungo_spec "lungo.property"]
def AsksForNoPromotion (f : Asking) : Prop :=
  ∀ s files c es t use, (∀ e ∈ es, ¬(e.platform = c.platform ∧ e.toolchain = t)) →
    f s files c es t use = .listed (fileUse (statusOf s t) (fileStatus files t c.platform) use)

/-- One that is used is one that this rack can use, as its last promotion says, if it has one. -/
@[lungo_spec "lungo.property"]
def KeepsToTheRack (f : Asking) : Prop :=
  ∀ s files c es t use, (f s files c es t use = .listed .allow ∨ f s files c es t use = .listed .allowWithWarning) →
    ∀ e, entryOf c.platform t es = some e → usableBy c e = true

/-- No entry that is not for the client lets it use a toolchain that it could not use without that entry. -/
@[lungo_spec "lungo.property"]
def StrangeEntriesAllowNothing (f : Asking) : Prop :=
  ∀ s files c before x after t use, Strange c x →
    (f s files c (before ++ x :: after) t use = .listed .allow → f s files c (before ++ after) t use = .listed .allow) ∧
    (f s files c (before ++ x :: after) t use = .listed .allowWithWarning → f s files c (before ++ after) t use = .listed .allowWithWarning)

@[lungo_claim "lungo.law" subject byNumber spec AddsNoLeave]
theorem byNumber_adds_no_leave : AddsNoLeave byNumber := by
  intro s files c es t use v h
  simp only [byNumber] at h
  split at h
  · split at h
    · simp at h
    · simpa using h.symm
  · simpa using h.symm

@[lungo_claim "lungo.law" subject byNumber spec AsksForNoPromotion]
theorem byNumber_asks_for_no_promotion : AsksForNoPromotion byNumber := by
  intro s files c es t use h
  cases he : entryOf c.platform t es with
  | none => simp [byNumber, he]
  | some e =>
    obtain ⟨hm, hp⟩ := entryOf_some he
    exact absurd hp (h e hm)

theorem byNumber_usable {s : Snapshot} {files : List File} {c : Client} {es : List Entry} {t : String} {use : Use}
    (h : byNumber s files c es t use = .listed .allow ∨ byNumber s files c es t use = .listed .allowWithWarning) :
    ∀ e, entryOf c.platform t es = some e → usableBy c e = true := by
  intro e he
  cases hu : usableBy c e with
  | true => rfl
  | false =>
    simp only [byNumber, he, Option.filter, hu, Bool.not_false, ite_true] at h
    split at h
    · simp at h
    · rename_i hn
      rcases h with h | h <;> simp at h <;> simp [h] at hn

@[lungo_claim "lungo.law" subject byNumber spec KeepsToTheRack]
theorem byNumber_keeps_to_the_rack : KeepsToTheRack byNumber := by
  intro s files c es t use h
  exact byNumber_usable h

@[lungo_claim "lungo.law" subject byNumber spec StrangeEntriesAllowNothing]
theorem byNumber_strange_entries_allow_nothing : StrangeEntriesAllowNothing byNumber := by
  intro s files c before x after t use hx
  by_cases hm : (x.platform == c.platform && x.toolchain == t) = true
  · -- The entry is this toolchain's, and so needs what the client does not understand: wherever it counts, it refuses.
    have hbad : usableBy c x = false := by
      simp only [Bool.and_eq_true, beq_iff_eq] at hm
      rcases hx with h | h
      · exact absurd hm.1 h
      · exact not_usable_of_needs h
    have same : ∀ es : List Entry, (entryOf c.platform t (es ++ x :: after) = some x) ∨
        (entryOf c.platform t (es ++ x :: after) = entryOf c.platform t (es ++ after)) := by
      intro es
      cases ha : entryOf c.platform t after with
      | none => exact .inl (by
          induction es with
          | nil => simp only [entryOf] at ha ⊢; simp [lastWith, ha, hm]
          | cons a rest ih => simp only [entryOf] at ih ⊢; simp [lastWith, ih])
      | some y => exact .inr (by
          induction es with
          | nil => simp only [entryOf] at ha ⊢; simp [lastWith, ha]
          | cons a rest ih => simp only [entryOf] at ih ⊢; simp only [List.cons_append, lastWith, ih])
    rcases same before with h | h
    · constructor <;> intro ha
      · exact absurd (byNumber_usable (.inl ha) x h) (by simp [hbad])
      · exact absurd (byNumber_usable (.inr ha) x h) (by simp [hbad])
    · constructor <;> intro ha <;> simpa [byNumber, h] using ha
  · have h : entryOf c.platform t (before ++ x :: after) = entryOf c.platform t (before ++ after) :=
      lastWith_skip (p := fun e => e.platform == c.platform && e.toolchain == t) (by simpa using hm) after before
    constructor <;> intro ha <;> simpa [byNumber, h] using ha

/-- An answer, without the fields of its entry that a client does not know. -/
def ByNumber.plain : ByNumber → ByNumber
  | .listed v => .listed v
  | .needsNewerRack e => .needsNewerRack e.plain

/-- The fields that a client does not know change nothing of whether it may use a toolchain. -/
@[lungo_spec "lungo.property"]
def AllowsByWhatItKnows (f : Asking) : Prop :=
  ∀ s files c es t use, f s files c (es.map Entry.plain) t use = (f s files c es t use).plain

@[lungo_claim "lungo.law" subject byNumber spec AllowsByWhatItKnows]
theorem byNumber_allows_by_what_it_knows : AllowsByWhatItKnows byNumber := by
  intro s files c es t use
  simp only [byNumber, entryOf_plain]
  cases entryOf c.platform t es with
  | none => simp only [Option.map_none, Option.filter]; split <;> rfl
  | some e =>
    have hu : usableBy c e.plain = usableBy c e := rfl
    simp only [Option.map_some, Option.filter, hu]
    by_cases hb : usableBy c e = true
    · simp only [hb, Bool.not_true, Bool.false_eq_true, ite_false]; split <;> rfl
    · simp only [Bool.not_eq_true] at hb
      simp only [hb, Bool.not_false, ite_true]; split <;> rfl

/-- That a later list says more of each entry: it needs more, and has any fields that a client may not know. -/
def SaysMore : List Entry → List Entry → Prop
  | [], [] => True
  | o :: os, n :: ns => (∃ more other, n = { o with needs := o.needs ++ more, other := other }) ∧ SaysMore os ns
  | _, _ => False

/-- However much more entries need, and whatever fields are added to them, no toolchain is used that was refused without that. -/
@[lungo_spec "lungo.property"]
def NeedingMoreAllowsNothing (f : Asking) : Prop :=
  ∀ s files c es more t use, SaysMore es more →
    (f s files c more t use = .listed .allow → f s files c es t use = .listed .allow) ∧
    (f s files c more t use = .listed .allowWithWarning → f s files c es t use = .listed .allowWithWarning)

theorem entryOf_says_more {platform t : String} : ∀ {es more : List Entry}, SaysMore es more →
    (entryOf platform t es = none ∧ entryOf platform t more = none) ∨
    ∃ o n, entryOf platform t es = some o ∧ entryOf platform t more = some n ∧
      ∃ needs other, n = { o with needs := o.needs ++ needs, other := other }
  | [], [], _ => .inl ⟨rfl, rfl⟩
  | [], _ :: _, h => absurd h (by simp [SaysMore])
  | _ :: _, [], h => absurd h (by simp [SaysMore])
  | o :: os, n :: ns, h => by
    obtain ⟨⟨needs, other, hn⟩, hr⟩ := h
    rcases entryOf_says_more (platform := platform) (t := t) hr with ⟨h₁, h₂⟩ | ⟨a, b, h₁, h₂, hab⟩
    · simp only [entryOf] at h₁ h₂ ⊢
      simp only [lastWith, h₁, h₂]
      subst hn
      by_cases hp : (o.platform == platform && o.toolchain == t) = true
      · exact .inr ⟨o, _, by rw [ite_eq_left hp], by rw [ite_eq_left hp], needs, other, rfl⟩
      · exact .inl ⟨by rw [ite_eq_right hp], by rw [ite_eq_right hp]⟩
    · simp only [entryOf] at h₁ h₂ ⊢
      exact .inr ⟨a, b, by simp [lastWith, h₁], by simp [lastWith, h₂], hab⟩

theorem byNumber_of_usable {s : Snapshot} {files : List File} {c : Client} {es : List Entry} {t : String} {use : Use}
    (h : ∀ e, entryOf c.platform t es = some e → usableBy c e = true) :
    byNumber s files c es t use = .listed (fileUse (statusOf s t) (fileStatus files t c.platform) use) := by
  cases he : entryOf c.platform t es with
  | none => simp [byNumber, he]
  | some e => simp [byNumber, he, Option.filter, h e he]

@[lungo_claim "lungo.law" subject byNumber spec NeedingMoreAllowsNothing]
theorem byNumber_needing_more_allows_nothing : NeedingMoreAllowsNothing byNumber := by
  intro s files c es more t use hm
  have key : ∀ v, (v = .allow ∨ v = .allowWithWarning) → byNumber s files c more t use = .listed v → byNumber s files c es t use = .listed v := by
    intro v hv h
    have hl : byNumber s files c more t use = .listed .allow ∨ byNumber s files c more t use = .listed .allowWithWarning := by
      rcases hv with rfl | rfl
      · exact .inl h
      · exact .inr h
    have hu := byNumber_usable hl
    rw [byNumber_of_usable hu] at h
    rw [byNumber_of_usable (fun e he => ?_), h]
    rcases entryOf_says_more (platform := c.platform) (t := t) hm with ⟨h₁, _⟩ | ⟨o, n, h₁, h₂, needs, other, hn⟩
    · simp [h₁] at he
    · rw [h₁, Option.some.injEq] at he
      subst he
      have := usableBy_iff.mp (hu n h₂)
      subst hn
      exact usableBy_iff.mpr ⟨this.1, fun x hx => this.2 x (List.mem_append_left _ hx)⟩
  exact ⟨key _ (.inl rfl), key _ (.inr rfl)⟩

/-- A default gives way exactly where it was taken back or could not be taken afresh. -/
@[lungo_spec "lungo.property"]
def GivesWayWithReason (f : Snapshot → List File → Client → List Entry → String → Bool) : Prop :=
  ∀ s files c es t, f s files c es t = true ↔
    (∃ reason, place s files c es t = .takenBack reason) ∨ byNumber s files c es t .fresh ≠ .listed .allow

@[lungo_claim "lungo.law" subject withdrawn spec GivesWayWithReason]
theorem withdrawn_gives_way_with_reason : GivesWayWithReason withdrawn := by
  intro s files c es t
  have h := (place_says_what_it_is s files c es t).2.2.2.1
  simp only [withdrawn, Bool.or_eq_true, bne_iff_ne, h]
  refine or_congr_left ?_
  cases entryOf c.platform t es with
  | none => simp
  | some e => simp [Option.isSome_iff_exists]

/-! ## The registry's step -/

/-- The type of the registry's step. -/
abbrev Stepping := Snapshot → List File → List Entry → Event → Outcome

/-- What an event leaves, a client that took the list before takes: every entry is there still, in its place. -/
@[lungo_spec "lungo.state"]
def KeepsEntries (f : Stepping) : Prop :=
  ∀ s files es ev es', f s files es ev = .ok es' → keeps es es' = none

/-- What is promoted is promoted at once, for its own platform; it is newer than what was, and the registry has a file of it there
that may be used. -/
@[lungo_spec "lungo.state"]
def Promotes (f : Stepping) : Prop :=
  ∀ s files es e es', f s files es (.promote e) = .ok es' →
    es' = es ++ [e] ∧ fileThere files e = true ∧ standing s files e.platform es' = some e ∧
    (∀ now, standing s files e.platform es = some now → e.number.le now.number = false)

/-- A toolchain that is taken back is promoted on that platform no more, and another is in its place, which was promoted before. -/
@[lungo_spec "lungo.state"]
def TakesBack (f : Stepping) : Prop :=
  ∀ s files es platform toolchain reason es', f s files es (.takeBack platform toolchain reason) = .ok es' →
    (∃ e ∈ es, promotedAs platform toolchain e = true) ∧
    ∃ e ∈ es, standing s files platform es' = some e ∧ e.toolchain ≠ toolchain

theorem entryBreak_self (e : Entry) : entryBreak e e = none := entryBreak_eq_none.mpr ⟨rfl, fun _ => rfl⟩

theorem keeps_append (more : List Entry) : ∀ es : List Entry, keeps es (es ++ more) = none
  | [] => by cases more <;> rfl
  | e :: rest => by simp [keeps, entryBreak_self, keeps_append more rest]

theorem keeps_map {g : Entry → Entry} (h : ∀ e, entryBreak e (g e) = none) : ∀ es : List Entry, keeps es (es.map g) = none
  | [] => rfl
  | e :: rest => by simp [keeps, h e, keeps_map h rest]

theorem withdraw_break (platform toolchain reason : String) (e : Entry) : entryBreak e (withdraw platform toolchain reason e) = none := by
  unfold withdraw
  split
  · rename_i hp
    simp only [promotedAs, Bool.and_eq_true, Option.isNone_iff_eq_none] at hp
    exact entryBreak_eq_none.mpr ⟨rfl, fun hb => absurd hp.2 hb⟩
  · exact entryBreak_self e

@[lungo_claim "lungo.law" subject apply spec KeepsEntries]
theorem apply_keeps_entries : KeepsEntries apply := by
  intro s files es ev es' h
  cases ev with
  | promote e =>
    simp only [apply] at h
    split at h; · simp at h
    split at h; · simp at h
    split at h
    · injection h with h; subst h; exact keeps_append [e] es
    · split at h; · simp at h
      injection h with h; subst h; exact keeps_append [e] es
  | takeBack platform toolchain reason =>
    simp only [apply] at h
    split at h; · simp at h
    split at h; · simp at h
    injection h with h; subst h
    exact keeps_map (withdraw_break platform toolchain reason) es

theorem file_of_stands {s : Snapshot} {files : List File} {platform : String} {e : Entry} (h : stands s files platform e = true) :
    fileThere files e = true := by
  have hu := (stands_iff.mp h).2.2
  cases hf : files.find? (isFile e.toolchain e.platform) with
  | none => cases hs : statusOf s e.toolchain <;> simp [fileStatus, hf, hs, fileUse] at hu
  | some x => exact List.any_eq_true.mpr ⟨x, List.mem_of_find?_eq_some hf, List.find?_some hf⟩

@[lungo_claim "lungo.law" subject apply spec Promotes]
theorem apply_promotes : Promotes apply := by
  intro s files es e es' h
  simp only [apply] at h
  split at h; · simp at h
  split at h; · simp at h
  rename_i hs
  have hs : stands s files e.platform e = true := by simpa using hs
  have hk : fileThere files e = true := file_of_stands hs
  split at h
  · rename_i hn
    injection h with h; subst h
    exact ⟨rfl, hk, lastWith_append hs es, fun now he => by simp [hn] at he⟩
  · rename_i now hn
    split at h; · simp at h
    rename_i hle
    injection h with h; subst h
    refine ⟨rfl, hk, lastWith_append hs es, fun other he => ?_⟩
    rw [hn, Option.some.injEq] at he
    subst he
    simpa using hle

@[lungo_claim "lungo.law" subject apply spec TakesBack]
theorem apply_takes_back : TakesBack apply := by
  intro s files es platform toolchain reason es' h
  simp only [apply] at h
  split at h; · simp at h
  rename_i ha
  split at h; · simp at h
  rename_i hl
  injection h with h; subst h
  refine ⟨by simpa using ha, ?_⟩
  cases hc : standing s files platform (es.map (withdraw platform toolchain reason)) with
  | none => simp [hc] at hl
  | some n =>
    obtain ⟨hp, before, after, he, _⟩ := lastWith_some hc
    obtain ⟨h₁, h₂, _⟩ := stands_iff.mp hp
    have hm : n ∈ es.map (withdraw platform toolchain reason) := by rw [he]; simp
    obtain ⟨o, ho, hw⟩ := List.mem_map.mp hm
    unfold withdraw at hw
    split at hw
    · subst hw; simp at h₂
    · rename_i hnot
      subst hw
      exact ⟨o, ho, rfl, fun ht => hnot (by simp [promotedAs, h₁, h₂, ht])⟩

/-! ## What a command does about it -/

theorem offered_some {h : Here} {p : Version} (hp : offered h = some p) :
    h.promoted = some p ∧ h.own ≠ some p ∧ ∀ d, h.own = some d → h.withdrawn = true ∨ p.le d = false := by
  obtain ⟨own, withdrawn, promoted, declined⟩ := h
  cases promoted with
  | none => simp [offered] at hp
  | some q =>
    cases own with
    | none => simp_all [offered]
    | some d =>
      simp only [offered] at hp
      split at hp; · simp at hp
      rename_i hne
      split at hp
      · rename_i hw
        simp only [Option.some.injEq] at hp
        subst hp
        refine ⟨rfl, fun he => hne (by simpa using he.symm), fun e he => ?_⟩
        simp only [Option.some.injEq] at he
        subst he
        simpa using hw
      · simp at hp

/-- The type of a command's decision about the promoted toolchain. -/
abbrev Acting := Moment → Bool → Bool → Here → Act

/-- Nothing is installed unasked but where the user has no toolchain yet, or says `--yes` to `rack toolchain update`. -/
@[lungo_spec "lungo.state"]
def TakesNothingUnasked (f : Acting) : Prop :=
  ∀ m terminal yes h p, f m terminal yes h = .take p → h.own = none ∨ (m = .update ∧ yes = true)

/-- A question is asked only at a terminal, by `rack setup`, `rack init` and `rack toolchain update` alone; and the first two do not ask
again about a toolchain that the user did not want. -/
@[lungo_spec "lungo.state"]
def AsksOnlyWhereItMay (f : Acting) : Prop :=
  ∀ m terminal yes h p, f m terminal yes h = .ask p →
    terminal = true ∧ m ≠ .other ∧ (m = .update ∨ h.declined ≠ some p)

/-- What is taken or asked about is the promoted toolchain, and never an older one than the user's, unless the user's was withdrawn. -/
@[lungo_spec "lungo.state"]
def NeverGoesBack (f : Acting) : Prop :=
  ∀ m terminal yes h p, (f m terminal yes h = .take p ∨ f m terminal yes h = .ask p ∨ f m terminal yes h = .unanswered p) →
    h.promoted = some p ∧ ∀ d, h.own = some d → h.withdrawn = true ∨ p.le d = false

/-- A first `rack setup` or `rack init` takes the promoted toolchain. -/
@[lungo_spec "lungo.state"]
def StartsWithThePromoted (f : Acting) : Prop :=
  ∀ m terminal yes h p, m ≠ .other → h.own = none → h.promoted = some p → f m terminal yes h = .take p

/-- A command stops exactly where it needs a promoted toolchain and there is none: at `rack toolchain update`, and at a `rack setup` or a
`rack init` of a user who has no toolchain yet. rack never takes another in its place. -/
@[lungo_spec "lungo.state"]
def StopsWhereThereIsNone (f : Acting) : Prop :=
  ∀ m terminal yes h, f m terminal yes h = .stop ↔ h.promoted = none ∧ m ≠ .other ∧ (m = .update ∨ h.own = none)

@[lungo_claim "lungo.law" subject act spec StopsWhereThereIsNone]
theorem act_stops_where_there_is_none : StopsWhereThereIsNone act := by
  intro m terminal yes ⟨own, withdrawn, promoted, declined⟩
  cases promoted <;> cases own <;> cases m <;> simp [act, offered] <;> (repeat' split) <;> simp_all

@[lungo_claim "lungo.law" subject act spec TakesNothingUnasked]
theorem act_takes_nothing_unasked : TakesNothingUnasked act := by
  intro m terminal yes h p ha
  cases hw : h.own with
  | none => exact .inl rfl
  | some d =>
    refine .inr ?_
    cases ho : offered h <;> cases m <;> cases yes <;> cases terminal <;> simp_all [act] <;> (split at ha <;> simp at ha)

@[lungo_claim "lungo.law" subject act spec AsksOnlyWhereItMay]
theorem act_asks_only_where_it_may : AsksOnlyWhereItMay act := by
  intro m terminal yes h p ha
  cases ho : offered h with
  | none => cases m <;> simp [act, ho] at ha <;> split at ha <;> simp at ha
  | some q =>
    cases hw : h.own <;> cases m <;> cases yes <;> cases terminal <;> simp_all [act] <;>
      (split at ha <;> simp_all)

@[lungo_claim "lungo.law" subject act spec NeverGoesBack]
theorem act_never_goes_back : NeverGoesBack act := by
  intro m terminal yes h p ha
  cases ho : offered h with
  | none => cases m <;> simp [act, ho] at ha <;> split at ha <;> simp at ha
  | some q =>
    have hq : q = p := by
      cases m <;> simp only [act, ho] at ha
      · split at ha
        · simpa using ha
        · split at ha
          · simpa using ha
          · simp at ha
      · split at ha
        · simpa using ha
        · split at ha
          · simpa using ha
          · simp at ha
      · split at ha
        · simpa using ha
        · split at ha <;> simpa using ha
      · simp at ha
    subst hq
    obtain ⟨h₁, _, h₃⟩ := offered_some ho
    exact ⟨h₁, h₃⟩

@[lungo_claim "lungo.law" subject act spec StartsWithThePromoted]
theorem act_starts_with_the_promoted : StartsWithThePromoted act := by
  intro m terminal yes h p hm hw hp
  have ho : offered h = some p := by simp [offered, hw, hp]
  cases m <;> simp_all [act]

/-- The type of a command's decision to tell of a promoted toolchain. -/
abbrev Telling := Setting → Nat → Here → Nat → Option Version × Nat

/-- What is told is the promoted toolchain, to a user who has another and did not decline it, and only where checks are allowed. -/
@[lungo_spec "lungo.state"]
def TellsOnlyWhatIsNew (f : Telling) : Prop :=
  ∀ s at' h now p, (f s at' h now).1 = some p →
    allowed s = true ∧ h.promoted = some p ∧ h.declined ≠ some p ∧
    ∃ d, h.own = some d ∧ d ≠ p ∧ (h.withdrawn = true ∨ p.le d = false)

/-- Once a toolchain was told, no command within a day of it tells another. -/
@[lungo_spec "lungo.state"]
def TellsOnceADay (f : Telling) : Prop :=
  ∀ s s' at' h h' now later p, (f s at' h now).1 = some p → now ≤ later → later < now + interval →
    (f s' (f s at' h now).2 h' later).1 = none

theorem tell_some {s : Setting} {at' : Nat} {h : Here} {now : Nat} {p : Version} (ht : (tell s at' h now).1 = some p) :
    offered h = some p ∧ allowed s = true ∧ h.own.isSome = true ∧ h.declined ≠ some p ∧ (tell s at' h now).2 = now := by
  unfold tell at ht ⊢
  cases ho : offered h with
  | none => simp [ho] at ht
  | some q =>
    simp only [ho] at ht ⊢
    split at ht
    · rename_i hc
      simp only [Option.some.injEq] at ht
      subst ht
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      simp [hc.1.1.1, hc.1.1.2, hc.1.2, hc.2]
    · simp at ht

@[lungo_claim "lungo.law" subject tell spec TellsOnlyWhatIsNew]
theorem tell_only_what_is_new : TellsOnlyWhatIsNew tell := by
  intro s at' h now p ht
  obtain ⟨ho, ha, hw, hd, _⟩ := tell_some ht
  obtain ⟨h₁, h₂, h₃⟩ := offered_some ho
  obtain ⟨d, hw⟩ := Option.isSome_iff_exists.mp hw
  exact ⟨ha, h₁, hd, d, hw, fun he => h₂ (by rw [hw, he]), h₃ d hw⟩

@[lungo_claim "lungo.law" subject tell spec TellsOnceADay]
theorem tell_once_a_day : TellsOnceADay tell := by
  intro s s' at' h h' now later p ht h₁ h₂
  obtain ⟨_, _, _, _, hs⟩ := tell_some ht
  rw [hs]
  have he : elapsed now later = false := elapsed_within h₁ h₂
  unfold tell
  split <;> simp [he]

end Rack.Promotions
