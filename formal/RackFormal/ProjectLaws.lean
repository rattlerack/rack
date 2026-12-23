/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a project's decisions guarantee, proved, and registered with lungo as
claims about `decideFresh`, `decideGenerated` and `wanted`.
-/
import Lungo
import RackFormal.Project

namespace Rack.Project

/-! ## Lemmas about versions -/

theorem Version.le_refl (a : Version) : a.le a = true := by
  simp [Version.le]

theorem Version.le_total {a b : Version} (h : a.le b = false) : b.le a = true := by
  simp only [Version.le, decide_eq_true_eq, decide_eq_false_iff_not] at *
  omega

theorem Version.le_trans {a b c : Version} (hab : a.le b = true) (hbc : b.le c = true) : a.le c = true := by
  simp only [Version.le, decide_eq_true_eq] at *
  omega

theorem Version.le_max_left (a b : Version) : a.le (Version.max a b) = true := by
  unfold Version.max
  cases h : a.le b
  · simp [Version.le_refl]
  · simpa using h

theorem Version.le_max_right (a b : Version) : b.le (Version.max a b) = true := by
  unfold Version.max
  cases h : a.le b
  · exact Version.le_total h
  · simp [Version.le_refl]

/-! ## Lemmas about `wanted` -/

theorem wanted_isSome {rs : List Request} {n : String} {r : Request} (hr : r ∈ rs) (hn : r.name = n) :
    (wanted rs n).isSome := by
  induction rs with
  | nil => cases hr
  | cons x rest ih =>
    unfold wanted
    rcases List.mem_cons.mp hr with h | h
    · subst h
      cases hw : wanted rest n <;> simp [hn]
    · have := ih h
      cases hw : wanted rest n with
      | none => rw [hw] at this; cases this
      | some w => by_cases hx : x.name = n <;> simp [hx]

theorem wanted_mem {rs : List Request} {n : String} {v : Version} (h : wanted rs n = some v) :
    ∃ r ∈ rs, r.name = n ∧ r.version = v := by
  induction rs with
  | nil => simp [wanted] at h
  | cons x rest ih =>
    unfold wanted at h
    cases hw : wanted rest n with
    | none =>
      rw [hw] at h
      by_cases hx : x.name = n
      · simp [hx] at h
        exact ⟨x, List.mem_cons_self .., hx, h⟩
      · simp [hx] at h
    | some w =>
      rw [hw] at h
      by_cases hx : x.name = n
      · simp only [hx, ite_true, Option.some.injEq] at h
        unfold Version.max at h
        by_cases hle : x.version.le w = true
        · simp [hle] at h
          subst h
          obtain ⟨r, hr, hrn, hrv⟩ := ih hw
          exact ⟨r, List.mem_cons_of_mem _ hr, hrn, hrv⟩
        · simp [hle] at h
          exact ⟨x, List.mem_cons_self .., hx, h⟩
      · simp only [hx, ite_false, Option.some.injEq] at h
        subst h
        obtain ⟨r, hr, hrn, hrv⟩ := ih hw
        exact ⟨r, List.mem_cons_of_mem _ hr, hrn, hrv⟩

theorem wanted_largest {rs : List Request} {n : String} {v : Version} (h : wanted rs n = some v) :
    ∀ r ∈ rs, r.name = n → r.version.le v = true := by
  induction rs generalizing v with
  | nil => intro r hr; cases hr
  | cons x rest ih =>
    intro r hr hrn
    unfold wanted at h
    cases hw : wanted rest n with
    | none =>
      rw [hw] at h
      rcases List.mem_cons.mp hr with e | e
      · subst e
        simp [hrn] at h
        rw [← h]
        exact Version.le_refl _
      · have := wanted_isSome e hrn
        rw [hw] at this
        cases this
    | some w =>
      rw [hw] at h
      by_cases hx : x.name = n
      · simp only [hx, ite_true, Option.some.injEq] at h
        subst h
        rcases List.mem_cons.mp hr with e | e
        · subst e
          exact Version.le_max_left _ _
        · exact Version.le_trans (ih hw r e hrn) (Version.le_max_right _ _)
      · simp only [hx, ite_false, Option.some.injEq] at h
        subst h
        rcases List.mem_cons.mp hr with e | e
        · subst e
          exact absurd hrn hx
        · exact ih hw r e hrn

/-! ## Specifications and claims -/

/-- The type of the freshness decision. -/
abbrev FreshDecision := LockFacts → LockVerdict

/-- A lock is fresh exactly when it exists, was written for these members and
their toolchain, and of every member the manifest is the one it was written for,
each generated file is what the manifest generates, and the lock records those
files' digests: a frozen operation never uses a stale lock, and never refuses
a fresh one. -/
@[lungo_spec "lungo.state"]
def FreshExactlyWhenEverythingMatches (f : FreshDecision) : Prop :=
  ∀ facts, f facts = .fresh ↔
    (facts.lockPresent = true ∧ facts.membersMatch = true ∧ facts.toolchainMatches = true ∧
      ∀ m ∈ facts.members, m.manifestMatches = true ∧ m.module = .current ∧ m.build = .current ∧ m.generatedInLock = true)

/-- A hand-edited generated file is reported as such, before any other
difference of any member's generated files, whenever the lock is otherwise for
these manifests and this toolchain. -/
@[lungo_spec "lungo.state"]
def HandEditIsReported (f : FreshDecision) : Prop :=
  ∀ facts, facts.lockPresent = true → facts.membersMatch = true → facts.toolchainMatches = true →
    (∀ m ∈ facts.members, m.manifestMatches = true) → (∃ m ∈ facts.members, m.module = .modified ∨ m.build = .modified) →
      ∃ folder, f facts = .generatedModified folder

/-- The member a verdict names is one it is true of. -/
@[lungo_spec "lungo.state"]
def NamesAMemberAtFault (f : FreshDecision) : Prop :=
  ∀ facts folder,
    (f facts = .manifestChanged folder → ∃ m ∈ facts.members, m.folder = folder ∧ m.manifestMatches = false) ∧
    (f facts = .generatedModified folder → ∃ m ∈ facts.members, m.folder = folder ∧ (m.module = .modified ∨ m.build = .modified)) ∧
    (f facts = .generatedOutdated folder → ∃ m ∈ facts.members, m.folder = folder ∧ (m.module ≠ .current ∨ m.build ≠ .current)) ∧
    (f facts = .generatedMismatch folder → ∃ m ∈ facts.members, m.folder = folder ∧ m.generatedInLock = false)

@[lungo_claim "lungo.law" subject decideFresh spec FreshExactlyWhenEverythingMatches]
theorem decideFresh_exact : FreshExactlyWhenEverythingMatches decideFresh := by
  intro facts
  constructor
  · intro h
    unfold decideFresh decideFiles at h
    repeat' split at h
    all_goals first | cases h | skip
    rename_i hl hw _ hm hs _ hmod _ hout _ hin
    refine ⟨by simpa using hl, by simpa using hw, by simpa using hs, fun m hmem => ?_⟩
    have h1 := List.find?_eq_none.mp hm m hmem
    have h2 := List.find?_eq_none.mp hout m hmem
    have h3 := List.find?_eq_none.mp hin m hmem
    simp only [MemberFacts.isOutdated, decide_eq_true_eq, not_or, Decidable.not_not] at h2
    exact ⟨by simpa using h1, h2.1, h2.2, by simpa using h3⟩
  · rintro ⟨hl, hw, hs, hall⟩
    have h1 : facts.members.find? (fun m => !m.manifestMatches) = none :=
      List.find?_eq_none.mpr fun m hm => by simp [(hall m hm).1]
    have h2 : facts.members.find? (·.isModified) = none :=
      List.find?_eq_none.mpr fun m hm => by simp [MemberFacts.isModified, (hall m hm).2.1, (hall m hm).2.2.1]
    have h3 : facts.members.find? (·.isOutdated) = none :=
      List.find?_eq_none.mpr fun m hm => by simp [MemberFacts.isOutdated, (hall m hm).2.1, (hall m hm).2.2.1]
    have h4 : facts.members.find? (fun m => !m.generatedInLock) = none :=
      List.find?_eq_none.mpr fun m hm => by simp [(hall m hm).2.2.2]
    simp [decideFresh, decideFiles, hl, hw, hs, h1, h2, h3, h4]

@[lungo_claim "lungo.law" subject decideFresh spec HandEditIsReported]
theorem decideFresh_reports_hand_edits : HandEditIsReported decideFresh := by
  intro facts hl hw hs hall ⟨m, hm, he⟩
  have h1 : facts.members.find? (fun m => !m.manifestMatches) = none :=
    List.find?_eq_none.mpr fun x hx => by simp [hall x hx]
  cases h2 : facts.members.find? (·.isModified) with
  | none =>
    have := List.find?_eq_none.mp h2 m hm
    simp [MemberFacts.isModified, he] at this
  | some x => exact ⟨x.folder, by simp [decideFresh, decideFiles, hl, hw, hs, h1, h2]⟩

@[lungo_claim "lungo.law" subject decideFresh spec NamesAMemberAtFault]
theorem decideFresh_names_a_member_at_fault : NamesAMemberAtFault decideFresh := by
  intro facts folder
  refine ⟨fun h => ?_, fun h => ?_, fun h => ?_, fun h => ?_⟩ <;>
    unfold decideFresh decideFiles at h <;> (repeat' split at h) <;> first | cases h | skip
  all_goals
    rename_i m hm
    refine ⟨m, List.mem_of_find?_eq_some hm, rfl, ?_⟩
    have := List.find?_some hm
    simpa [MemberFacts.isModified, MemberFacts.isOutdated] using this

/-- The type of the generated-files decision. -/
abbrev GeneratedDecision := List GeneratedState → Bool → GeneratedVerdict

/-- rack lock never overwrites a hand-edited generated file unless told to
(F07), and then writes none of the others either. -/
@[lungo_spec "lungo.state"]
def NoSilentOverwrite (f : GeneratedDecision) : Prop :=
  ∀ files, .modified ∈ files → f files false = .refuse

/-- Told to, it keeps a copy of what it replaces. -/
@[lungo_spec "lungo.state"]
def RegenerateKeepsACopy (f : GeneratedDecision) : Prop :=
  ∀ files, .modified ∈ files → f files true = .writeWithBackup

/-- Files that were not edited by hand are always written, and never
refused. -/
@[lungo_spec "lungo.state"]
def UneditedAreWritten (f : GeneratedDecision) : Prop :=
  ∀ files r, .modified ∉ files → f files r = .write

@[lungo_claim "lungo.law" subject decideGenerated spec NoSilentOverwrite]
theorem decideGenerated_no_silent_overwrite : NoSilentOverwrite decideGenerated := by
  intro files h
  simp [decideGenerated, h]

@[lungo_claim "lungo.law" subject decideGenerated spec RegenerateKeepsACopy]
theorem decideGenerated_regenerate_keeps_a_copy : RegenerateKeepsACopy decideGenerated := by
  intro files h
  simp [decideGenerated, h]

@[lungo_claim "lungo.law" subject decideGenerated spec UneditedAreWritten]
theorem decideGenerated_unedited_written : UneditedAreWritten decideGenerated := by
  intro files r h
  simp [decideGenerated, h]

/-- The type of minimal version selection's choice. -/
abbrev Selection := List Request → String → Option Version

/-- The version picked for a can is one that was requested, and is no
smaller than any request for it; a can that is requested gets a version
(section 8.3: the largest requested minimum, not the newest release). -/
@[lungo_spec "lungo.state"]
def PicksTheLargestRequest (f : Selection) : Prop :=
  ∀ rs n,
    (∀ v, f rs n = some v → (∃ r ∈ rs, r.name = n ∧ r.version = v) ∧ ∀ r ∈ rs, r.name = n → r.version.le v = true) ∧
      ((∃ r ∈ rs, r.name = n) → (f rs n).isSome)

@[lungo_claim "lungo.law" subject wanted spec PicksTheLargestRequest]
theorem wanted_picks_the_largest_request : PicksTheLargestRequest wanted := by
  intro rs n
  refine ⟨fun v h => ⟨wanted_mem h, wanted_largest h⟩, ?_⟩
  rintro ⟨r, hr, hn⟩
  exact wanted_isSome hr hn

end Rack.Project
