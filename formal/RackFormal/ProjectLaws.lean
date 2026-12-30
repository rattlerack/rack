/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a project's decisions guarantee, proved, and registered with lungo as
claims about `decideFresh`, `decideGenerated`, the versions' order, what a version
gives, `newest`, `update`, `wanted` and `unmet`.
-/
import Lungo
import RackFormal.Project

namespace Rack.Project

/-! ## Lemmas about versions -/

theorem wordLe_refl (a : List Nat) : wordLe a a = true := by
  induction a <;> simp_all [wordLe]

theorem wordLe_total {a b : List Nat} : wordLe a b = false → wordLe b a = true := by
  induction a generalizing b with
  | nil => simp [wordLe]
  | cons x xs ih =>
    cases b with
    | nil => simp [wordLe]
    | cons y ys =>
      simp only [wordLe, Bool.or_eq_false_iff, Bool.and_eq_false_iff, decide_eq_false_iff_not, beq_eq_false_iff_ne, Bool.or_eq_true,
        Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
      rintro ⟨h, h' | h'⟩
      · exact .inl (by omega)
      · by_cases e : x = y
        · exact .inr ⟨e.symm, ih h'⟩
        · exact .inl (by omega)

theorem wordLe_trans {a b c : List Nat} : wordLe a b = true → wordLe b c = true → wordLe a c = true := by
  induction a generalizing b c with
  | nil => simp [wordLe]
  | cons x xs ih =>
    cases b with
    | nil => simp [wordLe]
    | cons y ys =>
      cases c with
      | nil => simp [wordLe]
      | cons z zs =>
        simp only [wordLe, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
        rintro (h | ⟨h, h'⟩) (k | ⟨k, k'⟩)
        · exact .inl (by omega)
        · exact .inl (by omega)
        · exact .inl (by omega)
        · exact .inr ⟨h.trans k, ih h' k'⟩

theorem wordLe_antisymm {a b : List Nat} : wordLe a b = true → wordLe b a = true → a = b := by
  induction a generalizing b with
  | nil => cases b <;> simp [wordLe]
  | cons x xs ih =>
    cases b with
    | nil => simp [wordLe]
    | cons y ys =>
      simp only [wordLe, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq, beq_iff_eq]
      rintro (h | ⟨h, h'⟩) (k | ⟨k, k'⟩)
      · omega
      · omega
      · omega
      · rw [h, ih h' k']

theorem Part.le_refl (a : Part) : a.le a = true := by
  cases a <;> simp [Part.le, wordLe_refl]

theorem Part.le_total {a b : Part} (h : a.le b = false) : b.le a = true := by
  cases a <;> cases b <;> simp only [Part.le, decide_eq_true_eq, decide_eq_false_iff_not] at *
  · omega
  · cases h
  · exact wordLe_total h

theorem Part.le_trans {a b c : Part} (h : a.le b = true) (k : b.le c = true) : a.le c = true := by
  cases a <;> cases b <;> cases c <;> simp only [Part.le, decide_eq_true_eq] at * <;> first | omega | exact wordLe_trans h k | simp_all

theorem Part.le_antisymm {a b : Part} (h : a.le b = true) (k : b.le a = true) : a = b := by
  cases a <;> cases b <;> simp only [Part.le, decide_eq_true_eq] at *
  · rw [Nat.le_antisymm h k]
  · cases k
  · cases h
  · rw [wordLe_antisymm h k]

theorem partsLe_refl (a : List Part) : partsLe a a = true := by
  induction a <;> simp_all [partsLe]

theorem partsLe_total {a b : List Part} : partsLe a b = false → partsLe b a = true := by
  induction a generalizing b with
  | nil => simp [partsLe]
  | cons x xs ih =>
    cases b with
    | nil => simp [partsLe]
    | cons y ys =>
      by_cases e : x = y
      · subst e; simpa [partsLe] using ih
      · have e' : ¬y = x := fun h => e h.symm
        simpa [partsLe, e, e'] using Part.le_total

theorem partsLe_trans {a b c : List Part} : partsLe a b = true → partsLe b c = true → partsLe a c = true := by
  induction a generalizing b c with
  | nil => simp [partsLe]
  | cons x xs ih =>
    cases b with
    | nil => simp [partsLe]
    | cons y ys =>
      cases c with
      | nil => simp [partsLe]
      | cons z zs =>
        by_cases e : x = y
        · subst e
          by_cases f : x = z
          · subst f; simpa [partsLe] using ih
          · simp [partsLe, f]
        · by_cases f : y = z
          · subst f; simp only [partsLe, e, if_false]; exact fun h _ => h
          · simp only [partsLe, e, f, if_false]
            intro h k
            have g : ¬x = z := by rintro rfl; exact e (Part.le_antisymm h k)
            simpa [g] using Part.le_trans h k

theorem partsLe_antisymm {a b : List Part} : partsLe a b = true → partsLe b a = true → a = b := by
  induction a generalizing b with
  | nil => cases b <;> simp [partsLe]
  | cons x xs ih =>
    cases b with
    | nil => simp [partsLe]
    | cons y ys =>
      by_cases e : x = y
      · subst e; simp only [partsLe, if_true]; exact fun h k => by rw [ih h k]
      · have e' : ¬y = x := fun h => e h.symm
        simp only [partsLe, e, e', if_false]
        exact fun h k => absurd (Part.le_antisymm h k) e

theorem preLe_refl (a : List Part) : preLe a a = true := by
  cases a <;> simp [preLe, partsLe_refl]

theorem preLe_total {a b : List Part} (h : preLe a b = false) : preLe b a = true := by
  cases a <;> cases b <;> simp [preLe] at *
  exact partsLe_total h

theorem preLe_trans {a b c : List Part} (h : preLe a b = true) (k : preLe b c = true) : preLe a c = true := by
  cases a <;> cases b <;> cases c <;> simp [preLe] at *
  exact partsLe_trans h k

theorem preLe_antisymm {a b : List Part} (h : preLe a b = true) (k : preLe b a = true) : a = b := by
  cases a <;> cases b <;> simp [preLe] at *
  simpa using partsLe_antisymm h k

theorem Version.le_iff {a b : Version} : a.le b = true ↔ a.major < b.major ∨ (a.major = b.major ∧ (a.minor < b.minor ∨
    (a.minor = b.minor ∧ (a.patch < b.patch ∨ (a.patch = b.patch ∧ preLe a.pre b.pre = true))))) := by
  simp only [Version.le, decide_eq_true_eq]

theorem Version.le_refl (a : Version) : a.le a = true := by
  simp [Version.le_iff, preLe_refl]

theorem Version.le_total {a b : Version} (h : a.le b = false) : b.le a = true := by
  have h : ¬a.le b = true := by simp [h]
  rw [Version.le_iff] at *
  by_cases p : preLe a.pre b.pre = true
  · simp only [p, and_true] at h; omega
  · have q := preLe_total (Bool.eq_false_iff.mpr p)
    simp only [q, and_true]; simp only [p] at h; omega

theorem Version.le_trans {a b c : Version} (hab : a.le b = true) (hbc : b.le c = true) : a.le c = true := by
  rw [Version.le_iff] at *
  by_cases p : preLe a.pre c.pre = true
  · simp only [p, and_true]; omega
  · have q : ¬(preLe a.pre b.pre = true ∧ preLe b.pre c.pre = true) := fun q => p (preLe_trans q.1 q.2)
    simp only [p, and_false, or_false, Bool.false_eq_true]
    by_cases r : preLe a.pre b.pre = true
    · have s : ¬preLe b.pre c.pre = true := fun s => q ⟨r, s⟩
      simp only [r, and_true] at hab
      simp only [s, and_false, or_false, Bool.false_eq_true] at hbc
      omega
    · simp only [r, and_false, or_false, Bool.false_eq_true] at hab
      by_cases s : preLe b.pre c.pre = true
      · simp only [s, and_true] at hbc; omega
      · simp only [s, and_false, or_false, Bool.false_eq_true] at hbc; omega

theorem Version.le_antisymm {a b : Version} (hab : a.le b = true) (hba : b.le a = true) : a = b := by
  rw [Version.le_iff] at *
  have h : a.major = b.major ∧ a.minor = b.minor ∧ a.patch = b.patch := by omega
  obtain ⟨h1, h2, h3⟩ := h
  have p : preLe a.pre b.pre = true ∧ preLe b.pre a.pre = true := by
    simp only [h1, h2, h3, Nat.lt_irrefl, false_or, true_and] at hab hba
    exact ⟨hab, hba⟩
  cases a; cases b
  simp only at h1 h2 h3 p
  rw [h1, h2, h3, preLe_antisymm p.1 p.2]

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

/-! ## Lemmas about the newest -/

theorem largest_mem {vs : List Version} {v : Version} (h : largest vs = some v) : v ∈ vs := by
  induction vs generalizing v with
  | nil => cases h
  | cons x rest ih =>
    unfold largest at h
    cases hl : largest rest with
    | none => rw [hl] at h; injection h with h; simp [h]
    | some w =>
      rw [hl] at h
      injection h with h
      unfold Version.max at h
      split at h
      · subst h; exact List.mem_cons_of_mem _ (ih hl)
      · subst h; simp

theorem largest_none {vs : List Version} (h : largest vs = none) : vs = [] := by
  cases vs with
  | nil => rfl
  | cons x rest => unfold largest at h; split at h <;> cases h

theorem largest_largest {vs : List Version} {v : Version} (h : largest vs = some v) : ∀ w ∈ vs, w.le v = true := by
  induction vs generalizing v with
  | nil => intro w hw; cases hw
  | cons x rest ih =>
    unfold largest at h
    intro w hw
    cases hl : largest rest with
    | none =>
      rw [hl] at h; injection h with h
      rw [largest_none hl] at hw
      rw [List.mem_singleton.mp hw, h]; exact Version.le_refl _
    | some y =>
      rw [hl] at h; injection h with h; subst h
      rcases List.mem_cons.mp hw with rfl | hw
      · exact Version.le_max_left _ _
      · exact Version.le_trans (ih hl w hw) (Version.le_max_right _ _)

theorem newest_mem {vs : List Version} {v : Version} (h : newest vs = some v) : v ∈ vs := by
  unfold newest at h
  split at h
  next w hw => injection h with h; subst h; exact (List.mem_filter.mp (largest_mem hw)).1
  next => exact largest_mem h

theorem newest_none {vs : List Version} (h : newest vs = none) : vs = [] := by
  unfold newest at h
  split at h
  · cases h
  · exact largest_none h

/-- No release is later than the newest, and where that is a pre-release, there
is no release and no version is later. -/
theorem newest_latest {vs : List Version} {v : Version} (h : newest vs = some v) :
    (∀ w ∈ vs, w.isRelease = true → v.isRelease = true ∧ w.le v = true) ∧
      (v.isRelease = false → ∀ w ∈ vs, w.isRelease = false ∧ w.le v = true) := by
  unfold newest at h
  split at h
  next x hx =>
    injection h with h; subst h
    have hr := (List.mem_filter.mp (largest_mem hx)).2
    refine ⟨fun w hw r => ⟨hr, largest_largest hx w (List.mem_filter.mpr ⟨hw, r⟩)⟩, fun p => ?_⟩
    rw [hr] at p; cases p
  next hx =>
    have none : ∀ w ∈ vs, w.isRelease = false := by
      intro w hw
      cases r : w.isRelease with
      | false => rfl
      | true =>
        have : w ∈ vs.filter (·.isRelease) := List.mem_filter.mpr ⟨hw, r⟩
        rw [largest_none hx] at this; cases this
    refine ⟨fun w hw r => ?_, fun _ w hw => ⟨none w hw, largest_largest h w hw⟩⟩
    rw [none w hw] at r; cases r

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

/-! ## The order of versions, and what a version gives -/

/-- The type of the versions' order. -/
abbrev Order := Version → Version → Bool

/-- A version of the first major version with no minor or patch, as the examples have it. -/
def one (pre : List Part) : Version := ⟨1, 0, 0, pre⟩

/-- The words of the examples: alpha, beta and rc. -/
def alpha : Part := .word [97, 108, 112, 104, 97]
def beta : Part := .word [98, 101, 116, 97]
def rc : Part := .word [114, 99]

/-- The examples of Semantic Versioning 2.0.0, section 11: 1.0.0 before 2.0.0
before 2.1.0 before 2.1.1, and 1.0.0-alpha before 1.0.0-alpha.1 before
1.0.0-alpha.beta before 1.0.0-beta before 1.0.0-beta.2 before 1.0.0-beta.11
before 1.0.0-rc.1 before 1.0.0. -/
def examples : List (List Version) :=
  [[⟨1, 0, 0, []⟩, ⟨2, 0, 0, []⟩, ⟨2, 1, 0, []⟩, ⟨2, 1, 1, []⟩],
   [one [alpha], one [alpha, .number 1], one [alpha, beta], one [beta], one [beta, .number 2], one [beta, .number 11],
    one [rc, .number 1], one []]]

/-- Each version is before the next, and not after it. -/
def Ascends (le : Order) : List Version → Prop
  | a :: b :: rest => le a b = true ∧ le b a = false ∧ Ascends le (b :: rest)
  | _ => True

/-- Any two versions are ordered, two that are each no later than the other are
one, and the order is that of the specification's examples. -/
@[lungo_spec "lungo.state"]
def OrdersAll (le : Order) : Prop :=
  (∀ a b, le a b = true ∨ le b a = true) ∧ (∀ a b, le a b = true → le b a = true → a = b) ∧
    (∀ a b c, le a b = true → le b c = true → le a c = true) ∧ ∀ e ∈ examples, Ascends le e

@[lungo_claim "lungo.law" subject Version.le spec OrdersAll]
theorem le_orders_all : OrdersAll Version.le := by
  refine ⟨fun a b => ?_, fun _ _ => Version.le_antisymm, fun _ _ _ => Version.le_trans, ?_⟩
  · cases h : a.le b with
    | true => exact .inl rfl
    | false => exact .inr (Version.le_total h)
  · intro e he
    simp only [examples, List.mem_cons, List.not_mem_nil, or_false] at he
    rcases he with rfl | rfl
    · refine ⟨?_, ?_, ?_, ?_, ?_, ?_, trivial⟩ <;> decide
    · refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, trivial⟩ <;> decide

/-- What gives a request is of its major version and no earlier; a release of
that kind always does, and a pre-release exactly where the request names one of
the same three numbers. -/
@[lungo_spec "lungo.state"]
def GivesWhatIsAsked (gives : Order) : Prop :=
  ∀ own asked, gives own asked = true ↔
    own.major = asked.major ∧ asked.le own = true ∧
      (own.pre ≠ [] → asked.pre ≠ [] ∧ own.major = asked.major ∧ own.minor = asked.minor ∧ own.patch = asked.patch)

@[lungo_claim "lungo.law" subject Version.gives spec GivesWhatIsAsked]
theorem gives_what_is_asked : GivesWhatIsAsked Version.gives := by
  intro own asked
  simp only [Version.gives, Version.sameNumbers, Version.isRelease, Bool.and_eq_true, Bool.or_eq_true, beq_iff_eq, List.isEmpty_iff]
  constructor
  · rintro ⟨⟨m, l⟩, r⟩
    refine ⟨m, l, fun p => ?_⟩
    rcases r with r | ⟨⟨_, n⟩, t⟩
    · exact absurd r p
    · refine ⟨fun q => ?_, m, n, t⟩
      rw [Version.le_iff] at l
      simp only [m, n, t, Nat.lt_irrefl, false_or, true_and, q] at l
      cases h : own.pre with
      | nil => exact p h
      | cons x xs => simp [preLe, h] at l
  · rintro ⟨m, l, r⟩
    refine ⟨⟨m, l⟩, ?_⟩
    by_cases p : own.pre = []
    · exact .inl p
    · obtain ⟨_, _, n, t⟩ := r p
      exact .inr ⟨⟨m, n⟩, t⟩

/-- What is taken where nothing is asked for: one of those there, if there are
any; never a pre-release where there is a release; and none that is later is
passed over, but for a pre-release where there is a release. -/
@[lungo_spec "lungo.state"]
def TakesReleasesFirst (f : List Version → Option Version) : Prop :=
  ∀ vs, (f vs = none → vs = []) ∧ ∀ v, f vs = some v → v ∈ vs ∧
    (∀ w ∈ vs, w.isRelease = true → v.isRelease = true ∧ w.le v = true) ∧
    (v.isRelease = false → ∀ w ∈ vs, w.isRelease = false ∧ w.le v = true)

@[lungo_claim "lungo.law" subject newest spec TakesReleasesFirst]
theorem newest_takes_releases_first : TakesReleasesFirst newest :=
  fun _ => ⟨newest_none, fun _ h => ⟨newest_mem h, newest_latest h⟩⟩

/-- An update never goes back, nor to another major version; it takes a
pre-release only from one of the same three numbers, and only while no release
gives what is there. -/
@[lungo_spec "lungo.state"]
def UpdatesForward (f : Version → List Version → Option Version) : Prop :=
  ∀ current vs v, f current vs = some v →
    v ∈ vs ∧ v.gives current = true ∧
      (v.isRelease = false → current.isRelease = false ∧ ∀ w ∈ vs, w.gives current = true → w.isRelease = false ∧ w.le v = true) ∧
      ∀ w ∈ vs, w.gives current = true → w.isRelease = true → w.le v = true

@[lungo_claim "lungo.law" subject update spec UpdatesForward]
theorem update_goes_forward : UpdatesForward update := by
  intro current vs v h
  unfold update at h
  obtain ⟨mem, given⟩ := List.mem_filter.mp (newest_mem h)
  obtain ⟨first, only⟩ := newest_latest h
  refine ⟨mem, given, fun p => ⟨?_, fun w hw g => only p w (List.mem_filter.mpr ⟨hw, g⟩)⟩, fun w hw g r =>
    (first w (List.mem_filter.mpr ⟨hw, g⟩) r).2⟩
  have q : v.pre ≠ [] := by intro e; simp [Version.isRelease, e] at p
  have := (((gives_what_is_asked v current).mp given).2.2 q).1
  simpa [Version.isRelease] using this

/-- A request is named exactly where the version picked for its can does not give
it; so where none is, the version picked gives every request. -/
@[lungo_spec "lungo.state"]
def NamesWhatIsUnmet (f : List Request → String → Option Request) : Prop :=
  ∀ rs n, (∀ r, f rs n = some r → r ∈ rs ∧ r.name = n ∧ ∃ v, wanted rs n = some v ∧ v.gives r.version = false) ∧
    (f rs n = none → ∀ v, wanted rs n = some v → ∀ r ∈ rs, r.name = n → v.gives r.version = true)

@[lungo_claim "lungo.law" subject unmet spec NamesWhatIsUnmet]
theorem unmet_names_what_is_unmet : NamesWhatIsUnmet unmet := by
  intro rs n
  unfold unmet
  cases hw : wanted rs n with
  | none => simp
  | some v =>
    refine ⟨fun r h => ?_, fun h w e r hr hn => ?_⟩
    · have p := List.find?_some h
      simp only [Bool.and_eq_true, beq_iff_eq, Bool.not_eq_true'] at p
      exact ⟨List.mem_of_find?_eq_some h, p.1, v, rfl, p.2⟩
    · injection e with e; subst e
      have := List.find?_eq_none.mp h r hr
      simpa [hn] using this

end Rack.Project
