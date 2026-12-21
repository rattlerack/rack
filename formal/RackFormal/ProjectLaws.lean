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

/-- A lock is fresh exactly when it exists, was written for this manifest and
SDK, each generated file is what the manifest generates, and the lock records
those files' digests: a frozen operation never uses a stale lock, and never
refuses a fresh one. -/
@[lungo_spec "lungo.state"]
def FreshExactlyWhenEverythingMatches (f : FreshDecision) : Prop :=
  ∀ facts, f facts = .fresh ↔
    (facts.lockPresent = true ∧ facts.manifestMatches = true ∧ facts.sdkMatches = true ∧
      facts.module = .current ∧ facts.build = .current ∧ facts.generatedInLock = true)

/-- A hand-edited generated file is reported as such, before any other
difference of the generated files, whenever the lock is otherwise for this
manifest and SDK. -/
@[lungo_spec "lungo.state"]
def HandEditIsReported (f : FreshDecision) : Prop :=
  ∀ facts, facts.lockPresent = true → facts.manifestMatches = true → facts.sdkMatches = true →
    (facts.module = .modified ∨ facts.build = .modified) → f facts = .generatedModified

@[lungo_claim "lungo.law" subject decideFresh spec FreshExactlyWhenEverythingMatches]
theorem decideFresh_exact : FreshExactlyWhenEverythingMatches decideFresh := by
  intro facts
  obtain ⟨lp, mm, sm, mo, bu, gl⟩ := facts
  cases lp <;> cases mm <;> cases sm <;> cases mo <;> cases bu <;> cases gl <;> simp [decideFresh]

@[lungo_claim "lungo.law" subject decideFresh spec HandEditIsReported]
theorem decideFresh_reports_hand_edits : HandEditIsReported decideFresh := by
  intro facts hl hm hs he
  obtain ⟨lp, mm, sm, mo, bu, gl⟩ := facts
  simp only at hl hm hs he
  subst hl hm hs
  cases mo <;> cases bu <;> simp_all [decideFresh]

/-- The type of the generated-files decision. -/
abbrev GeneratedDecision := GeneratedState → GeneratedState → Bool → GeneratedVerdict

/-- rack lock never overwrites a hand-edited generated file unless told to
(F07). -/
@[lungo_spec "lungo.state"]
def NoSilentOverwrite (f : GeneratedDecision) : Prop :=
  ∀ m b, (m = .modified ∨ b = .modified) → f m b false = .refuse

/-- Told to, it keeps a copy of what it replaces. -/
@[lungo_spec "lungo.state"]
def RegenerateKeepsACopy (f : GeneratedDecision) : Prop :=
  ∀ m b, (m = .modified ∨ b = .modified) → f m b true = .writeWithBackup

/-- Files that were not edited by hand are always written, and never
refused. -/
@[lungo_spec "lungo.state"]
def UneditedAreWritten (f : GeneratedDecision) : Prop :=
  ∀ m b r, m ≠ .modified → b ≠ .modified → f m b r = .write

@[lungo_claim "lungo.law" subject decideGenerated spec NoSilentOverwrite]
theorem decideGenerated_no_silent_overwrite : NoSilentOverwrite decideGenerated := by
  intro m b h
  cases m <;> cases b <;> simp_all [decideGenerated]

@[lungo_claim "lungo.law" subject decideGenerated spec RegenerateKeepsACopy]
theorem decideGenerated_regenerate_keeps_a_copy : RegenerateKeepsACopy decideGenerated := by
  intro m b h
  cases m <;> cases b <;> simp_all [decideGenerated]

@[lungo_claim "lungo.law" subject decideGenerated spec UneditedAreWritten]
theorem decideGenerated_unedited_written : UneditedAreWritten decideGenerated := by
  intro m b r hm hb
  simp [decideGenerated, hm, hb]

/-- The type of minimal version selection's choice. -/
abbrev Selection := List Request → String → Option Version

/-- The version picked for a package is one that was requested, and is no
smaller than any request for it; a package that is requested gets a version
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
