/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about a release that was checked with another toolchain guarantee, proved, and registered
with lungo as claims about `fit`, `taken`, `proposed` and `update`.
-/
import Lungo
import RackFormal.Fits
import RackFormal.ProjectLaws

namespace Rack.Fits

open Rack.Catalog (Status)
open Rack.Project (Version largest largest_mem largest_none largest_largest gives_what_is_asked)

theorem mem_counted {cs : List Check} {v : Version} : v ∈ counted cs ↔ ∃ c ∈ cs, c.toolchain = v ∧ c.state ≠ .revoked := by
  induction cs with
  | nil => simp [counted]
  | cons a rest ih =>
    simp only [counted]
    split <;> rename_i h
    · simp [ih, h]
    · simp [ih, h, @eq_comm _ v]

theorem smallest_mem {vs : List Version} {v : Version} (h : smallest vs = some v) : v ∈ vs := by
  induction vs generalizing v with
  | nil => cases h
  | cons x rest ih =>
    unfold smallest at h
    cases hl : smallest rest with
    | none => rw [hl] at h; injection h with h; simp [h]
    | some w =>
      rw [hl] at h
      injection h with h
      split at h
      · simp [h]
      · subst h; exact List.mem_cons_of_mem _ (ih hl)

theorem smallest_none {vs : List Version} (h : smallest vs = none) : vs = [] := by
  cases vs with
  | nil => rfl
  | cons x rest => unfold smallest at h; split at h <;> cases h

theorem smallest_smallest {vs : List Version} {v : Version} (h : smallest vs = some v) : ∀ w ∈ vs, v.le w = true := by
  induction vs generalizing v with
  | nil => intro w hw; cases hw
  | cons x rest ih =>
    unfold smallest at h
    intro w hw
    cases hl : smallest rest with
    | none =>
      rw [hl] at h; injection h with h
      rw [smallest_none hl] at hw
      rw [List.mem_singleton.mp hw, h]; exact Version.le_refl _
    | some y =>
      rw [hl] at h; injection h with h
      split at h <;> rename_i hx <;> subst h
      · rcases List.mem_cons.mp hw with rfl | hw
        · exact Version.le_refl _
        · exact Version.le_trans hx (ih hl w hw)
      · rcases List.mem_cons.mp hw with rfl | hw
        · exact Version.le_total (by simpa using hx)
        · exact ih hl w hw

/-- The type of the answer with which toolchain a release was checked. -/
abbrev Fitting := Version → List Check → Fit

/-- A release is said to be checked with the toolchain that runs exactly where the registry did so, and that toolchain was not revoked. -/
@[lungo_spec "lungo.property"]
def CallsNothingElseChecked (f : Fitting) : Prop :=
  ∀ running cs, f running cs = .same ↔ ∃ c ∈ cs, c.toolchain = running ∧ c.state ≠ .revoked

/-- Another toolchain that is named is one that the release was checked with, and not the one that runs: the newest of the older ones, or
where there is none the oldest of the newer ones. A revoked one is never named. -/
@[lungo_spec "lungo.property"]
def NamesTheNearest (f : Fitting) : Prop :=
  ∀ running cs,
    (∀ v, f running cs = .older v → (∃ c ∈ cs, c.toolchain = v ∧ c.state ≠ .revoked) ∧ v ≠ running ∧ v.le running = true ∧
      ∀ c ∈ cs, c.state ≠ .revoked → c.toolchain.le running = true → c.toolchain.le v = true) ∧
    (∀ v, f running cs = .newer v → (∃ c ∈ cs, c.toolchain = v ∧ c.state ≠ .revoked) ∧
      ∀ c ∈ cs, c.state ≠ .revoked → c.toolchain.le running = false ∧ v.le c.toolchain = true)

/-- A release is said to have no check exactly where every toolchain that checked it was revoked. -/
@[lungo_spec "lungo.property"]
def KnowsWhereNoneCounts (f : Fitting) : Prop :=
  ∀ running cs, f running cs = .unchecked ↔ ∀ c ∈ cs, c.state = .revoked

theorem not_mem_of_not_contains {vs : List Version} {v : Version} (h : ¬vs.contains v = true) : v ∉ vs := by simpa using h

@[lungo_claim "lungo.law" subject fit spec CallsNothingElseChecked]
theorem fit_calls_nothing_else_checked : CallsNothingElseChecked fit := by
  intro running cs
  rw [← mem_counted]
  unfold fit
  split
  · rename_i h; simpa using h
  · rename_i h
    refine iff_of_false ?_ (not_mem_of_not_contains h)
    repeat' split
    all_goals simp

@[lungo_claim "lungo.law" subject fit spec NamesTheNearest]
theorem fit_names_the_nearest : NamesTheNearest fit := by
  intro running cs
  unfold fit
  split
  · simp
  · rename_i hc
    have hc := not_mem_of_not_contains hc
    split
    · rename_i w hw
      refine ⟨fun v h => ?_, by simp⟩
      injection h with h; subst h
      obtain ⟨hm, hle⟩ := List.mem_filter.mp (largest_mem hw)
      refine ⟨mem_counted.mp hm, fun he => hc (he ▸ hm), by simpa using hle, fun c hcs hr hl => ?_⟩
      exact largest_largest hw _ (List.mem_filter.mpr ⟨mem_counted.mpr ⟨c, hcs, rfl, hr⟩, by simpa using hl⟩)
    · rename_i hn
      split
      · rename_i w hw
        refine ⟨by simp, fun v h => ?_⟩
        injection h with h; subst h
        refine ⟨mem_counted.mp (smallest_mem hw), fun c hcs hr => ?_⟩
        have hm := mem_counted.mpr ⟨c, hcs, rfl, hr⟩
        refine ⟨?_, smallest_smallest hw _ hm⟩
        cases hl : c.toolchain.le running with
        | false => rfl
        | true =>
          have : c.toolchain ∈ (counted cs).filter (·.le running) := List.mem_filter.mpr ⟨hm, by simpa using hl⟩
          rw [largest_none hn] at this; cases this
      · simp

@[lungo_claim "lungo.law" subject fit spec KnowsWhereNoneCounts]
theorem fit_knows_where_none_counts : KnowsWhereNoneCounts fit := by
  intro running cs
  have key : (∀ c ∈ cs, c.state = .revoked) ↔ counted cs = [] := by
    constructor
    · intro h
      refine List.eq_nil_iff_forall_not_mem.mpr fun v hv => ?_
      obtain ⟨c, hcs, _, hr⟩ := mem_counted.mp hv
      exact hr (h c hcs)
    · intro h c hcs
      by_cases hr : c.state = .revoked
      · exact hr
      · have := mem_counted.mpr ⟨c, hcs, rfl, hr⟩
        rw [h] at this; cases this
  rw [key]
  unfold fit
  split
  · rename_i h
    refine iff_of_false (by simp) fun he => ?_
    simp [he] at h
  · split
    · rename_i w hw
      refine iff_of_false (by simp) fun he => ?_
      simp [he, largest] at hw
    · split
      · rename_i w hw
        refine iff_of_false (by simp) fun he => ?_
        simp [he, smallest] at hw
      · rename_i hw
        exact iff_of_true rfl (smallest_none hw)

/-- The registry takes a release only where it checked it with the very toolchain. A user's project takes one that was checked with any,
and none that no check speaks for. -/
@[lungo_spec "lungo.property"]
def RegistryStaysStrict (f : Asker → Fit → Bool) : Prop :=
  ∀ x, (f .registry x = true ↔ x = .same) ∧ (f .user x = false ↔ x = .unchecked)

@[lungo_claim "lungo.law" subject taken spec RegistryStaysStrict]
theorem taken_registry_stays_strict : RegistryStaysStrict taken := by
  intro x
  cases x <;> simp [taken]

/-- The type of the choice of the version that is proposed. -/
abbrev Proposing := Version → List Release → Option Version

/-- What is proposed is a version that a user may take, and there is one wherever any is. -/
@[lungo_spec "lungo.property"]
def ProposesWhatMayBeTaken (f : Proposing) : Prop :=
  ∀ running rs,
    (∀ v, f running rs = some v → ∃ r ∈ rs, r.version = v ∧ taken .user (fit running r.checks) = true) ∧
    (f running rs = none → ∀ r ∈ rs, taken .user (fit running r.checks) = false)

/-- No pre-release is proposed while there is a release that may be taken. -/
@[lungo_spec "lungo.property"]
def ProposesReleasesFirst (f : Proposing) : Prop :=
  ∀ running rs v, f running rs = some v → v.isRelease = false →
    ∀ r ∈ rs, taken .user (fit running r.checks) = true → r.version.isRelease = false

/-- Of those that it may be, it is the newest that was checked with the toolchain that runs or an older one, and only where there is none
the newest of them all. -/
@[lungo_spec "lungo.property"]
def ProposesTheLikely (f : Proposing) : Prop :=
  ∀ running rs v, f running rs = some v →
    (∃ r ∈ eligible running rs, r.version = v ∧ likely running r = true ∧
      ∀ o ∈ eligible running rs, likely running o = true → o.version.le v = true) ∨
    ((∀ o ∈ eligible running rs, likely running o = false) ∧ ∀ o ∈ eligible running rs, o.version.le v = true)

theorem mem_eligible {running : Version} {rs : List Release} {r : Release} (h : r ∈ eligible running rs) :
    r ∈ rs ∧ taken .user (fit running r.checks) = true := by
  simp only [eligible] at h
  split at h
  · exact List.mem_filter.mp (List.mem_filter.mp h).1
  · exact List.mem_filter.mp h

theorem eligible_nil {running : Version} {rs : List Release} (h : eligible running rs = []) :
    ∀ r ∈ rs, taken .user (fit running r.checks) = false := by
  intro r hr
  cases ht : taken .user (fit running r.checks) with
  | false => rfl
  | true =>
    have hm : r ∈ rs.filter (fun r => taken .user (fit running r.checks)) := List.mem_filter.mpr ⟨hr, ht⟩
    simp only [eligible] at h
    split at h
    · rename_i ha
      obtain ⟨x, hx, hx'⟩ := List.any_eq_true.mp ha
      have : x ∈ (rs.filter (fun r => taken .user (fit running r.checks))).filter (·.version.isRelease) := List.mem_filter.mpr ⟨hx, hx'⟩
      rw [h] at this; cases this
    · rw [h] at hm; cases hm

theorem proposed_mem {running : Version} {rs : List Release} {v : Version} (h : proposed running rs = some v) :
    ∃ r ∈ eligible running rs, r.version = v := by
  unfold proposed at h
  split at h
  · rename_i w hw
    injection h with h; subst h
    obtain ⟨r, hr, he⟩ := List.mem_map.mp (largest_mem hw)
    exact ⟨r, (List.mem_filter.mp hr).1, he⟩
  · exact List.mem_map.mp (largest_mem h)

@[lungo_claim "lungo.law" subject proposed spec ProposesWhatMayBeTaken]
theorem proposed_what_may_be_taken : ProposesWhatMayBeTaken proposed := by
  intro running rs
  constructor
  · intro v h
    obtain ⟨r, hr, he⟩ := proposed_mem h
    exact ⟨r, (mem_eligible hr).1, he, (mem_eligible hr).2⟩
  · intro h
    unfold proposed at h
    split at h
    · cases h
    · exact eligible_nil (List.map_eq_nil_iff.mp (largest_none h))

@[lungo_claim "lungo.law" subject proposed spec ProposesReleasesFirst]
theorem proposed_releases_first : ProposesReleasesFirst proposed := by
  intro running rs v h hv r hr ht
  obtain ⟨x, hx, he⟩ := proposed_mem h
  have hm : r ∈ rs.filter (fun r => taken .user (fit running r.checks)) := List.mem_filter.mpr ⟨hr, ht⟩
  simp only [eligible] at hx
  split at hx
  · have := (List.mem_filter.mp hx).2
    simp [he, hv] at this
  · rename_i ha
    cases hrel : r.version.isRelease with
    | false => rfl
    | true => exact absurd (List.any_eq_true.mpr ⟨r, hm, hrel⟩) ha

@[lungo_claim "lungo.law" subject proposed spec ProposesTheLikely]
theorem proposed_the_likely : ProposesTheLikely proposed := by
  intro running rs v h
  unfold proposed at h
  split at h
  · rename_i w hw
    injection h with h; subst h
    obtain ⟨r, hr, he⟩ := List.mem_map.mp (largest_mem hw)
    obtain ⟨hr, hl⟩ := List.mem_filter.mp hr
    refine .inl ⟨r, hr, he, hl, fun o ho hlo => ?_⟩
    exact largest_largest hw _ (List.mem_map.mpr ⟨o, List.mem_filter.mpr ⟨ho, hlo⟩, rfl⟩)
  · rename_i hn
    refine .inr ⟨fun o ho => ?_, fun o ho => largest_largest h _ (List.mem_map.mpr ⟨o, ho, rfl⟩)⟩
    cases hl : likely running o with
    | false => rfl
    | true =>
      have hm : o ∈ (eligible running rs).filter (likely running) := List.mem_filter.mpr ⟨ho, hl⟩
      rw [List.map_eq_nil_iff.mp (largest_none hn)] at hm; cases hm

/-- An update never goes back, nor to another major version; it takes a pre-release only from one of the same three numbers, and only
while no release that may be taken gives what is there. -/
@[lungo_spec "lungo.state"]
def UpdatesForward (f : Version → Version → List Release → Option Version) : Prop :=
  ∀ current running rs v, f current running rs = some v →
    (∃ r ∈ rs, r.version = v ∧ taken .user (fit running r.checks) = true) ∧ v.gives current = true ∧
      (v.isRelease = false → current.isRelease = false ∧
        ∀ r ∈ rs, r.version.gives current = true → taken .user (fit running r.checks) = true → r.version.isRelease = false)

@[lungo_claim "lungo.law" subject update spec UpdatesForward]
theorem update_goes_forward : UpdatesForward update := by
  intro current running rs v h
  obtain ⟨r, hr, he, ht⟩ := (proposed_what_may_be_taken running _).1 v h
  obtain ⟨hr, hg⟩ := List.mem_filter.mp hr
  have given : v.gives current = true := by simpa [he] using hg
  refine ⟨⟨r, hr, he, ht⟩, given, fun p => ⟨?_, fun o ho hog hot => ?_⟩⟩
  · have q : v.pre ≠ [] := by intro e; simp [Version.isRelease, e] at p
    have := (((gives_what_is_asked v current).mp given).2.2 q).1
    simpa [Version.isRelease] using this
  · exact proposed_releases_first running _ v h p o (List.mem_filter.mpr ⟨ho, by simpa using hog⟩) hot

end Rack.Fits
