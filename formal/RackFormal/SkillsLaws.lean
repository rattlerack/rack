/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about an agent's skills guarantee, proved, and registered
with lungo as claims about `file` and `plan`.
-/
import Lungo
import RackFormal.Skills

namespace Rack.Skills

/-- The type of the decision about one path. -/
abbrev FileDecision := Bool → Found → Action

/-- The type of the decision about them all. -/
abbrev PlanDecision := List At → Plan

/-- A file that rack did not write, or that somebody changed since, is neither
written over nor removed. -/
@[lungo_spec "lungo.state"]
def LeavesWhatIsNotRacks (f : FileDecision) : Prop :=
  ∀ has, f has .other = .refuse

/-- Only such a file holds rack back: what is missing, or is as rack wrote it,
never does. -/
@[lungo_spec "lungo.state"]
def HeldOnlyByWhatIsNotRacks (f : FileDecision) : Prop :=
  ∀ has found, f has found = .refuse → found = .other

/-- Where rack does what it decides, the path then holds this rack's file, or
none where this rack has none. -/
@[lungo_spec "lungo.state"]
def EndsAsThisRackHasIt (f : FileDecision) : Prop :=
  ∀ found, found ≠ .other →
    (f true found = .write ∨ (f true found = .leave ∧ found = .wanted)) ∧
    (f false found = .remove ∨ (f false found = .leave ∧ found = .missing))

/-- Nothing is done at any path unless it can be done at all of them. -/
@[lungo_spec "lungo.state"]
def AllOrNothing (p : PlanDecision) : Prop :=
  ∀ all, (∃ a ∈ all, a.found = .other) → ∃ paths, p all = .held paths

/-- The files that a refusal names are exactly those that are not rack's. -/
@[lungo_spec "lungo.state"]
def NamesWhatIsNotRacks (p : PlanDecision) : Prop :=
  ∀ all paths, p all = .held paths → paths ≠ [] ∧ paths = (all.filter (fun a => a.found = .other)).map (·.path)

/-- A plan that goes on has a step for each path, which is what `file` says of
it, and none of them touches a file that is not rack's. -/
@[lungo_spec "lungo.state"]
def StepsAreEachFiles (p : PlanDecision) : Prop :=
  ∀ all steps, p all = .go steps →
    steps = all.map (fun a => (a.path, file a.has a.found)) ∧ ∀ a ∈ all, a.found ≠ .other

theorem held_iff (a : At) : a.isHeld = decide (a.found = .other) := by
  obtain ⟨path, has, found⟩ := a
  cases has <;> cases found <;> rfl

theorem heldOnes (all : List At) : all.filter (·.isHeld) = all.filter (fun a => a.found = .other) := by
  congr 1
  funext a
  exact held_iff a

@[lungo_claim "lungo.law" subject file spec LeavesWhatIsNotRacks]
theorem file_leaves_what_is_not_racks : LeavesWhatIsNotRacks file := by
  intro has
  cases has <;> rfl

@[lungo_claim "lungo.law" subject file spec HeldOnlyByWhatIsNotRacks]
theorem file_held_only_by_what_is_not_racks : HeldOnlyByWhatIsNotRacks file := by
  intro has found h
  cases has <;> cases found <;> first | rfl | cases h

@[lungo_claim "lungo.law" subject file spec EndsAsThisRackHasIt]
theorem file_ends_as_this_rack_has_it : EndsAsThisRackHasIt file := by
  intro found h
  cases found <;> simp_all [file]

@[lungo_claim "lungo.law" subject plan spec AllOrNothing]
theorem plan_all_or_nothing : AllOrNothing plan := by
  intro all ⟨a, ha, ho⟩
  have hm : a ∈ all.filter (·.isHeld) := by simp [held_iff, ha, ho]
  unfold plan
  split
  · next h => rw [h] at hm; cases hm
  · exact ⟨_, rfl⟩

@[lungo_claim "lungo.law" subject plan spec NamesWhatIsNotRacks]
theorem plan_names_what_is_not_racks : NamesWhatIsNotRacks plan := by
  intro all paths h
  unfold plan at h
  split at h
  · cases h
  · next hne =>
    cases h
    exact ⟨by simpa using hne, by rw [heldOnes]⟩

@[lungo_claim "lungo.law" subject plan spec StepsAreEachFiles]
theorem plan_steps_are_each_files : StepsAreEachFiles plan := by
  intro all steps h
  unfold plan at h
  split at h
  · next hnil =>
    cases h
    refine ⟨rfl, fun a ha ho => ?_⟩
    have := List.filter_eq_nil_iff.mp hnil a ha
    simp [held_iff, ho] at this
  · cases h

end Rack.Skills
