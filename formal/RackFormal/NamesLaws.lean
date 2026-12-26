/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about names guarantee, proved, and registered with lungo as
claims about `nearer`, `beside` and `told`.
-/
import Lungo
import RackFormal.Names

namespace Rack.Names

/-- Whether a place that has just this for a name, once the compiler has expanded
and decided everything, fits what is known of it. -/
def Fits : Finds → Option Nat → Prop
  | .nothing, x => x = none
  | .sure a, x => x = some a
  | .maybe a, x => x = none ∨ x = some a
  | .unclear, _ => True

abbrev Joining := Finds → Finds → Finds

/-- Whatever the two places turn out to have, what the compiler takes, the
nearest, fits what is said. -/
@[lungo_spec "lungo.state"]
def TakesTheNearest (j : Joining) : Prop :=
  ∀ a b x y, Fits a x → Fits b y → Fits (j a b) (x.or y)

/-- Whatever the two places turn out to have, the one item that they have
together fits what is said. -/
@[lungo_spec "lungo.state"]
def TakesTheOnlyOne (j : Joining) : Prop :=
  ∀ a b x y, Fits a x → Fits b y →
    (∀ t u, x = some t → y = some u → t = u) → Fits (j a b) (x.or y)

/-- Nothing is left unsaid for no reason: then the places may have two different
items. -/
@[lungo_spec "lungo.state"]
def UnclearOnlyOfTwo (j : Joining) : Prop :=
  ∀ a b, j a b = .unclear → ∃ t u, t ≠ u ∧
    (Fits a (some t) ∨ Fits b (some t)) ∧ (Fits a (some u) ∨ Fits b (some u))

theorem two_of_unclear (f : Finds) (h : f = .unclear) :
    ∃ t u : Nat, t ≠ u ∧ Fits f (some t) ∧ Fits f (some u) :=
  ⟨0, 1, by decide, by simp [h, Fits], by simp [h, Fits]⟩

@[lungo_claim "lungo.law" subject nearer spec TakesTheNearest]
theorem nearer_takes_the_nearest : TakesTheNearest nearer := by
  intro a b x y ha hb
  cases a <;> cases b <;> simp only [Fits] at ha hb <;>
    (try rcases ha with ha | ha) <;> (try rcases hb with hb | hb) <;>
    (try subst ha) <;> (try subst hb) <;>
    simp only [nearer, either, beq_iff_eq] <;> (repeat' split) <;>
    simp_all [Fits]

@[lungo_claim "lungo.law" subject beside spec TakesTheOnlyOne]
theorem beside_takes_the_only_one : TakesTheOnlyOne beside := by
  intro a b x y ha hb same
  cases a <;> cases b <;> simp only [Fits] at ha hb <;>
    (try rcases ha with ha | ha) <;> (try rcases hb with hb | hb) <;>
    (try subst ha) <;> (try subst hb) <;>
    simp only [beside, either, beq_iff_eq] <;> (repeat' split) <;>
    simp_all [Fits]

@[lungo_claim "lungo.law" subject nearer spec UnclearOnlyOfTwo]
theorem nearer_unclear_only_of_two : UnclearOnlyOfTwo nearer := by
  intro a b h
  by_cases ha : a = .unclear
  · obtain ⟨t, u, d, ht, hu⟩ := two_of_unclear a ha
    exact ⟨t, u, d, .inl ht, .inl hu⟩
  by_cases hb : b = .unclear
  · obtain ⟨t, u, d, ht, hu⟩ := two_of_unclear b hb
    exact ⟨t, u, d, .inr ht, .inr hu⟩
  cases a <;> cases b <;> simp_all [nearer, either] <;>
    (try split at h) <;> simp_all [Fits]
  all_goals exact ⟨_, _, ‹_›, .inl rfl, .inr rfl⟩

@[lungo_claim "lungo.law" subject beside spec UnclearOnlyOfTwo]
theorem beside_unclear_only_of_two : UnclearOnlyOfTwo beside := by
  intro a b h
  by_cases ha : a = .unclear
  · obtain ⟨t, u, d, ht, hu⟩ := two_of_unclear a ha
    exact ⟨t, u, d, .inl ht, .inl hu⟩
  by_cases hb : b = .unclear
  · obtain ⟨t, u, d, ht, hu⟩ := two_of_unclear b hb
    exact ⟨t, u, d, .inr ht, .inr hu⟩
  cases a <;> cases b <;> simp_all [beside, either] <;>
    (try split at h) <;> simp_all [Fits]
  all_goals exact ⟨_, _, ‹_›, .inl rfl, .inr rfl⟩

/-- An item is told only when no other may be meant, and whenever that is so. -/
@[lungo_spec "lungo.state"]
def NeverAGuess (say : Finds → Option Nat) : Prop :=
  ∀ f t, say f = some t ↔ Fits f (some t) ∧ ∀ u, Fits f (some u) → u = t

@[lungo_claim "lungo.law" subject told spec NeverAGuess]
theorem told_never_a_guess : NeverAGuess told := by
  intro f t
  cases f with
  | nothing => simp [told, Fits]
  | sure a => simp [told, Fits]; intro h; exact h.symm
  | maybe a => simp [told, Fits]; intro h; exact h.symm
  | unclear =>
    simp only [told, Fits, true_and, forall_const, reduceCtorEq, false_iff]
    intro h
    have := h (t + 1)
    omega

end Rack.Names
