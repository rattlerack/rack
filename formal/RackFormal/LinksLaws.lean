/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of the owners of C libraries and of what build scripts are told,
proved, and registered with lungo as claims: no two crates are said to clash exactly
where each library has one crate that brings it, and the two that are named do bring
the same; and a script is told each word of the crates that its own uses, under
their library, and no other.
-/
import Lungo
import RackFormal.Links

namespace Rack.Links

/-- The type of `clash`. -/
abbrev Finder := List Owner → Option (Owner × Owner)

/-- Nothing is found exactly where no two crates bring the same library. One crate
may bring a library more than once. -/
@[lungo_spec "lungo.state"]
def NothingFoundMeansOneOwnerEach (d : Finder) : Prop :=
  ∀ os, d os = none ↔ ∀ o ∈ os, ∀ p ∈ os, o.library = p.library → o.crate = p.crate

/-- The two crates that are named are there, are two, and bring the same library. -/
@[lungo_spec "lungo.state"]
def TheTwoBringTheSame (d : Finder) : Prop :=
  ∀ os o p, d os = some (o, p) → o ∈ os ∧ p ∈ os ∧ o.library = p.library ∧ o.crate ≠ p.crate

/-- The type of `told`. -/
abbrev Teller := List Crate → List String → List Told

/-- A script is told exactly the words of the crates that its own crate uses, of those
that say which library is theirs, each under that library. -/
@[lungo_spec "lungo.state"]
def TellsWhatThoseBelowSaid (d : Teller) : Prop :=
  ∀ cs uses t, t ∈ d cs uses ↔ ∃ c ∈ cs, c.links = some t.library ∧ c.name ∈ uses ∧ t.word ∈ c.words

theorem clash_cons_none {o : Owner} {os : List Owner} :
    clash (o :: os) = none ↔ (∀ p ∈ os, p.library = o.library → p.crate = o.crate) ∧ clash os = none := by
  rw [clash]
  split
  next p h =>
    have hp := List.find?_some h
    have hm := List.mem_of_find?_eq_some h
    simp at hp
    simp only [reduceCtorEq, false_iff, not_and]
    intro ha
    exact absurd (ha p hm hp.1) hp.2
  next h =>
    rw [List.find?_eq_none] at h
    constructor
    · intro hc
      refine ⟨fun p hp hl => ?_, hc⟩
      have := h p hp
      simp at this
      exact this hl
    · exact fun hc => hc.2

@[lungo_claim "lungo.law" subject clash spec NothingFoundMeansOneOwnerEach]
theorem nothing_found_means_one_owner_each : NothingFoundMeansOneOwnerEach clash := by
  intro os
  induction os with
  | nil => simp [clash]
  | cons o os ih =>
    rw [clash_cons_none, ih]
    constructor
    · rintro ⟨h, hs⟩ a ha b hb hl
      rcases List.mem_cons.mp ha with ea | ha <;> rcases List.mem_cons.mp hb with eb | hb
      · rw [ea, eb]
      · rw [ea] at hl ⊢; exact (h b hb hl.symm).symm
      · rw [eb] at hl ⊢; exact h a ha hl
      · exact hs a ha b hb hl
    · intro h
      exact ⟨fun p hp hl => h p (List.mem_cons_of_mem _ hp) o List.mem_cons_self hl,
        fun a ha b hb => h a (List.mem_cons_of_mem _ ha) b (List.mem_cons_of_mem _ hb)⟩

@[lungo_claim "lungo.law" subject clash spec TheTwoBringTheSame]
theorem the_two_bring_the_same : TheTwoBringTheSame clash := by
  intro os o p h
  induction os with
  | nil => simp [clash] at h
  | cons a os ih =>
    rw [clash] at h
    split at h
    next q hq =>
      have hs := List.find?_some hq
      have hm := List.mem_of_find?_eq_some hq
      simp at hs
      simp only [Option.some.injEq, Prod.mk.injEq] at h
      obtain ⟨rfl, rfl⟩ := h
      exact ⟨List.mem_cons_self, List.mem_cons_of_mem _ hm, hs.1.symm, fun he => hs.2 he.symm⟩
    next =>
      obtain ⟨ho, hp, hl, hc⟩ := ih h
      exact ⟨List.mem_cons_of_mem _ ho, List.mem_cons_of_mem _ hp, hl, hc⟩

@[lungo_claim "lungo.law" subject told spec TellsWhatThoseBelowSaid]
theorem tells_what_those_below_said : TellsWhatThoseBelowSaid told := by
  intro cs uses t
  simp only [told, List.mem_flatMap]
  constructor
  · rintro ⟨c, hc, ht⟩
    refine ⟨c, hc, ?_⟩
    split at ht
    · cases ht
    next library hl =>
      split at ht
      next hu =>
        obtain ⟨w, hw, rfl⟩ := List.mem_map.mp ht
        exact ⟨hl, by simpa using hu, hw⟩
      · cases ht
  · rintro ⟨c, hc, hl, hu, hw⟩
    refine ⟨c, hc, ?_⟩
    simp only [hl]
    rw [ite_eq_left (by simpa using hu)]
    exact List.mem_map.mpr ⟨t.word, hw, rfl⟩

end Rack.Links
