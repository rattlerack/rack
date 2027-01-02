/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about promoted toolchains guarantee, proved, and registered with lungo as
claims about `decide`, `current`, `waits`, `needs`, `apply`, `withShipped`, `act` and `tell`.
-/
import Lungo
import RackFormal.Promotions
import RackFormal.ProjectLaws
import RackFormal.SelfUpdateLaws

namespace Rack.Promotions

open Rack.Catalog (Status Snapshot)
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
def With (s : Snapshot) (files : List File) (c : Candidate) : Prop :=
  c.listing.catalogSequence ≤ s.sequence ∧
  (c.listing.catalogSequence = s.sequence → c.listing.catalogHash = s.payloadHash) ∧
  c.listing.entries.all (fileThere files) = true

theorem of_accept {p : Option Listing} {s : Snapshot} {files : List File} {c : Candidate} (h : decide p s files c = .accept) :
    c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true ∧ With s files c ∧ After p c := by
  unfold decide at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  rename_i hk hs hr hl ho hf
  refine ⟨by simpa using hk, by simpa using hs, by simpa using hr, ⟨by omega, ?_, by simpa using hf⟩, ?_⟩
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
abbrev Decision := Option Listing → Snapshot → List File → Candidate → Verdict

/-- An accepted list carries the embedded key's id, a valid signature, and the embedded registry's id. -/
@[lungo_spec "lungo.property"]
def Authentic (f : Decision) : Prop :=
  ∀ p s files c, f p s files c = .accept → c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true

/-- An accepted list was made with the catalog at hand or an earlier one, and names only files that the platform list has. -/
@[lungo_spec "lungo.property"]
def NamesWhatIsListed (f : Decision) : Prop :=
  ∀ p s files c, f p s files c = .accept →
    c.listing.catalogSequence ≤ s.sequence ∧
    (c.listing.catalogSequence = s.sequence → c.listing.catalogHash = s.payloadHash) ∧
    (∀ e ∈ c.listing.entries, ∃ x ∈ files, x.toolchain = e.toolchain ∧ x.platform = e.platform)

/-- An accepted list is never older than the one taken before, and one of the same number is the same. -/
@[lungo_spec "lungo.property"]
def NoRollback (f : Decision) : Prop :=
  ∀ t s files c, f (some t) s files c = .accept →
    t.number ≤ c.listing.number ∧ (c.listing.number = t.number → c.listing.payloadHash = t.payloadHash)

/-- An accepted list one number ahead chains to the one taken before. -/
@[lungo_spec "lungo.property"]
def Chained (f : Decision) : Prop :=
  ∀ t s files c, f (some t) s files c = .accept → c.listing.number = t.number + 1 → c.listing.previousHash = some t.payloadHash

/-- An accepted newer list has every entry of the older in its place, the same but that it may have been taken back since; one that was
taken back stays so, for the same reason. -/
@[lungo_spec "lungo.property"]
def Preserves (f : Decision) : Prop :=
  ∀ t s files c, f (some t) s files c = .accept → t.number < c.listing.number →
    ∀ (i : Nat) (o : Entry), t.entries[i]? = some o → ∃ n, c.listing.entries[i]? = some n ∧
      { n with takenBack := o.takenBack } = o ∧ (o.takenBack ≠ none → n.takenBack = o.takenBack)

theorem entryBreak_eq_none {o n : Entry} : entryBreak o n = none ↔
    { n with takenBack := o.takenBack } = o ∧ (o.takenBack ≠ none → n.takenBack = o.takenBack) := by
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
    ∃ n, ns[i]? = some n ∧ { n with takenBack := o.takenBack } = o ∧ (o.takenBack ≠ none → n.takenBack = o.takenBack)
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
  intro p s files c h
  have := of_accept h
  exact ⟨this.1, this.2.1, this.2.2.1⟩

@[lungo_claim "lungo.law" subject decide spec NamesWhatIsListed]
theorem decide_names_what_is_listed : NamesWhatIsListed decide := by
  intro p s files c h
  obtain ⟨h₁, h₂, h₃⟩ := (of_accept h).2.2.2.1
  refine ⟨h₁, h₂, fun e he => ?_⟩
  simpa [fileThere, isFile] using List.all_eq_true.mp h₃ e he

@[lungo_claim "lungo.law" subject decide spec NoRollback]
theorem decide_no_rollback : NoRollback decide := by
  intro t s files c h
  rcases (of_accept h).2.2.2.2 with ⟨he, hh⟩ | ⟨hlt, _, _⟩
  · exact ⟨by omega, fun _ => hh⟩
  · exact ⟨by omega, fun he => by omega⟩

@[lungo_claim "lungo.law" subject decide spec Chained]
theorem decide_chained : Chained decide := by
  intro t s files c h hn
  rcases (of_accept h).2.2.2.2 with ⟨he, _⟩ | ⟨_, hc, _⟩
  · omega
  · exact hc hn

@[lungo_claim "lungo.law" subject decide spec Preserves]
theorem decide_preserves : Preserves decide := by
  intro t s files c h hlt
  rcases (of_accept h).2.2.2.2 with ⟨he, _⟩ | ⟨_, _, hk⟩
  · omega
  · exact keeps_at hk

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

/-- The type of the choice of the toolchain that is promoted for a computer. -/
abbrev Choosing := Snapshot → List File → String → Version → List Entry → Option Entry

/-- The toolchain that is promoted is one that the list promotes for this very platform and did not take back, that may be used afresh,
and that this rack can use. A published toolchain that no entry names is never given. -/
@[lungo_spec "lungo.property"]
def GivesOnlyWhatWasPromoted (f : Choosing) : Prop :=
  ∀ s files platform rack es e, f s files platform rack es = some e →
    e ∈ es ∧ e.platform = platform ∧ e.takenBack = none ∧ e.rack.le rack = true ∧
    fileUse (statusOf s e.toolchain) (fileStatus files e.toolchain e.platform) .fresh = .allow

/-- It is the last of those, and there is one wherever any is. -/
@[lungo_spec "lungo.property"]
def GivesTheLast (f : Choosing) : Prop :=
  ∀ s files platform rack es, (∀ e, f s files platform rack es = some e →
      ∃ before after, es = before ++ e :: after ∧ ∀ x ∈ after, ¬(stands s files platform x = true ∧ x.rack.le rack = true)) ∧
    (f s files platform rack es = none → ∀ x ∈ es, ¬(stands s files platform x = true ∧ x.rack.le rack = true))

/-- What is promoted on other platforms changes nothing. -/
@[lungo_spec "lungo.property"]
def EachPlatformByItself (f : Choosing) : Prop :=
  ∀ s files platform rack es, f s files platform rack es = f s files platform rack (es.filter (·.platform == platform))

theorem lastWith_filter {p q : Entry → Bool} (h : ∀ e, p e = true → q e = true) : ∀ es : List Entry,
    lastWith p es = lastWith p (es.filter q)
  | [] => rfl
  | a :: rest => by
    by_cases hq : q a = true
    · simp [lastWith, hq, lastWith_filter h rest]
    · have hp : p a = false := by
        cases hp : p a with
        | false => rfl
        | true => exact absurd (h a hp) hq
      simp only [lastWith, List.filter_cons, hq, hp, Bool.false_eq_true, ite_false, ← lastWith_filter h rest]
      cases lastWith p rest <;> rfl

@[lungo_claim "lungo.law" subject current spec GivesOnlyWhatWasPromoted]
theorem current_gives_only_what_was_promoted : GivesOnlyWhatWasPromoted current := by
  intro s files platform rack es e h
  obtain ⟨hp, before, after, he, _⟩ := lastWith_some h
  simp only [Bool.and_eq_true] at hp
  obtain ⟨h₁, h₂, h₃⟩ := stands_iff.mp hp.1
  exact ⟨by simp [he], h₁, h₂, hp.2, h₃⟩

@[lungo_claim "lungo.law" subject current spec GivesTheLast]
theorem current_gives_the_last : GivesTheLast current := by
  intro s files platform rack es
  constructor
  · intro e h
    obtain ⟨_, before, after, he, ha⟩ := lastWith_some h
    refine ⟨before, after, he, fun x hx hc => ?_⟩
    simpa [hc.1, hc.2] using ha x hx
  · intro h x hx hc
    simpa [hc.1, hc.2] using lastWith_none h x hx

@[lungo_claim "lungo.law" subject current spec EachPlatformByItself]
theorem current_each_platform_by_itself : EachPlatformByItself current := by
  intro s files platform rack es
  refine lastWith_filter (fun e he => ?_) es
  simp only [Bool.and_eq_true] at he
  simpa using (stands_iff.mp he.1).1

/-- A rack is told to be too old exactly where the toolchain that is promoted asks for a newer one. -/
@[lungo_spec "lungo.property"]
def WaitsForANewerRack (f : Choosing) : Prop :=
  ∀ s files platform rack es e, f s files platform rack es = some e ↔
    standing s files platform es = some e ∧ e.rack.le rack = false

@[lungo_claim "lungo.law" subject waits spec WaitsForANewerRack]
theorem waits_for_a_newer_rack : WaitsForANewerRack waits := by
  intro s files platform rack es e
  unfold waits
  cases hs : standing s files platform es with
  | none => simp
  | some x =>
    cases hr : x.rack.le rack with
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

/-- The rack that a toolchain needs is known, also once it was taken back, exactly where it was ever promoted, and is its last entry's. -/
@[lungo_spec "lungo.property"]
def KnowsTheRack (f : String → String → List Entry → Option Version) : Prop :=
  ∀ platform toolchain es,
    (∀ v, f platform toolchain es = some v → ∃ e ∈ es, e.platform = platform ∧ e.toolchain = toolchain ∧ e.rack = v) ∧
    (f platform toolchain es = none → ∀ e ∈ es, ¬(e.platform = platform ∧ e.toolchain = toolchain))

@[lungo_claim "lungo.law" subject needs spec KnowsTheRack]
theorem needs_knows_the_rack : KnowsTheRack needs := by
  intro platform toolchain es
  constructor
  · intro v h
    simp only [needs, Option.map_eq_some_iff] at h
    obtain ⟨e, he, hv⟩ := h
    obtain ⟨hp, before, after, hes, _⟩ := lastWith_some he
    simp only [Bool.and_eq_true, beq_iff_eq] at hp
    exact ⟨e, by simp [hes], hp.1, hp.2, hv⟩
  · intro h e he hc
    simp only [needs, Option.map_eq_none_iff] at h
    simpa [hc.1, hc.2] using lastWith_none h e he

/-! ## The registry's step -/

/-- The type of the registry's step. -/
abbrev Stepping := List String → Snapshot → List File → List Entry → Event → Outcome

/-- What an event leaves, a client that took the list before takes: every entry is there still, in its place. -/
@[lungo_spec "lungo.state"]
def KeepsEntries (f : Stepping) : Prop :=
  ∀ known s files es ev es', f known s files es ev = .ok es' → keeps es es' = none

/-- What is promoted is promoted at once, for its own platform; it is newer than what was, of a platform that the registry publishes
for, and may be used there. -/
@[lungo_spec "lungo.state"]
def Promotes (f : Stepping) : Prop :=
  ∀ known s files es e es', f known s files es (.promote e) = .ok es' →
    es' = es ++ [e] ∧ known.contains e.platform = true ∧ standing s files e.platform es' = some e ∧
    (∀ now, standing s files e.platform es = some now → e.number.le now.number = false)

/-- A toolchain that is taken back is promoted on that platform no more, and another is in its place, which was promoted before. -/
@[lungo_spec "lungo.state"]
def TakesBack (f : Stepping) : Prop :=
  ∀ known s files es platform toolchain reason es', f known s files es (.takeBack platform toolchain reason) = .ok es' →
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
  intro known s files es ev es' h
  cases ev with
  | promote e =>
    simp only [apply] at h
    split at h; · simp at h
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

@[lungo_claim "lungo.law" subject apply spec Promotes]
theorem apply_promotes : Promotes apply := by
  intro known s files es e es' h
  simp only [apply] at h
  split at h; · simp at h
  rename_i hk
  split at h; · simp at h
  split at h; · simp at h
  rename_i hs
  have hs : stands s files e.platform e = true := by simpa using hs
  have hk : known.contains e.platform = true := by simpa using hk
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
  intro known s files es platform toolchain reason es' h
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

/-- While a rack names a toolchain of its own, that one counts only where it was not taken back and no newer one is promoted; and nothing
but these two is ever taken. -/
@[lungo_spec "lungo.state"]
def StartsFromTheNewer (f : Version → Bool → Option Version → Option Version) : Prop :=
  ∀ shipped takenBack promoted v, f shipped takenBack promoted = some v →
    (promoted = some v ∧ (takenBack = true ∨ shipped.le v = true)) ∨
    (v = shipped ∧ takenBack = false ∧ ∀ p, promoted = some p → p.le shipped = true)

@[lungo_claim "lungo.law" subject withShipped spec StartsFromTheNewer]
theorem withShipped_starts_from_the_newer : StartsFromTheNewer withShipped := by
  intro shipped takenBack promoted v h
  cases promoted with
  | none => cases takenBack <;> simp_all [withShipped]
  | some p =>
    cases takenBack with
    | true => simp_all [withShipped]
    | false =>
      cases hl : shipped.le p with
      | true => simp_all [withShipped]
      | false =>
        simp only [withShipped, hl, Bool.not_false, Bool.and_self, ite_true, Option.some.injEq] at h
        refine .inr ⟨h.symm, rfl, fun q hq => ?_⟩
        simp only [Option.some.injEq] at hq
        subst hq
        exact Rack.Project.Version.le_total hl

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
  | none => cases m <;> simp [act, ho] at ha
  | some q =>
    cases hw : h.own <;> cases m <;> cases yes <;> cases terminal <;> simp_all [act] <;>
      (split at ha <;> simp_all)

@[lungo_claim "lungo.law" subject act spec NeverGoesBack]
theorem act_never_goes_back : NeverGoesBack act := by
  intro m terminal yes h p ha
  cases ho : offered h with
  | none => cases m <;> simp [act, ho] at ha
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
