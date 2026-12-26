/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about names guarantee, proved, and registered with lungo as
claims about `nearer`, `beside`, `ifThere`, `imported`, `brought`, `told`,
`there` and `eitherThere`.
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

/-- Under a condition, a place has what it says or nothing. -/
@[lungo_spec "lungo.state"]
def HasItOrNothing (c : Finds → Finds) : Prop :=
  ∀ f, Fits (c f) none ∧ ∀ x, Fits f x → Fits (c f) x

@[lungo_claim "lungo.law" subject ifThere spec HasItOrNothing]
theorem if_there_has_it_or_nothing : HasItOrNothing ifThere := by
  intro f
  cases f <;> simp [ifThere, Fits]

/-- An import is said to bring nothing only when what it brings is known to be
of another kind, or is the answer to a question that is still open: never when
its path leads nowhere. What it does lead to, it brings. -/
@[lungo_spec "lungo.state"]
def BringsSomething (i : Finds → Bool → Bool → Finds) : Prop :=
  (∀ f e w, i f e w = .nothing ↔ f = .nothing ∧ (e = true ∨ w = true)) ∧
    ∀ f e w x, Fits f x → Fits (i f e w) x

@[lungo_claim "lungo.law" subject imported spec BringsSomething]
theorem imported_brings_something : BringsSomething imported := by
  constructor
  · intro f e w
    cases f <;> cases e <;> cases w <;> simp [imported]
  · intro f e w x h
    cases f <;> cases e <;> cases w <;> simp_all [imported, Fits]

/-- A `use …::*` whose path leads nowhere may bring any item, so that no name is
looked for beyond it; and one whose path leads somewhere brings what is there,
or nothing where the path is under a condition. -/
@[lungo_spec "lungo.state"]
def NothingPastTheUnknown (g : Finds → Bool → Finds → Finds) : Prop :=
  (∀ i x, Fits (g .nothing false i) x) ∧ (∀ w i x, Fits (g .unclear w i) x) ∧
    (∀ s w i x, (∃ a, s = .sure a ∨ s = .maybe a) → Fits i x → Fits (g s w i) x) ∧
    ∀ a w i, Fits (g (.maybe a) w i) none

@[lungo_claim "lungo.law" subject brought spec NothingPastTheUnknown]
theorem brought_nothing_past_the_unknown : NothingPastTheUnknown brought := by
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro i x; simp [brought, Fits]
  · intro w i x; simp [brought, Fits]
  · intro s w i x ⟨a, h⟩ hx
    rcases h with rfl | rfl
    · exact hx
    · exact (if_there_has_it_or_nothing i).2 x hx
  · intro a w i; exact (if_there_has_it_or_nothing i).1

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

/-- Whether a place that has just this for a name fits what is known of whether
it has something. -/
def Stands : There → Option Nat → Prop
  | .no, x => x = none
  | .perhaps, _ => True
  | .surely, x => x ≠ none

/-- Whatever the place turns out to have fits what is said; and it is left open
only where the place may have something, or nothing. -/
@[lungo_spec "lungo.state"]
def SaysWhatIsThere (t : Finds → There) : Prop :=
  (∀ f x, Fits f x → Stands (t f) x) ∧
  ∀ f, t f = .perhaps → Fits f none ∧ ∃ a, Fits f (some a)

/-- Whatever the two places turn out to have, what they have together fits what
is said; and it is left open only if neither surely has something. -/
@[lungo_spec "lungo.state"]
def OneIsEnough (j : There → There → There) : Prop :=
  (∀ a b x y, Stands a x → Stands b y → Stands (j a b) (x.or y)) ∧
  ∀ a b, j a b = .perhaps → a ≠ .surely ∧ b ≠ .surely

@[lungo_claim "lungo.law" subject there spec SaysWhatIsThere]
theorem there_says_what_is_there : SaysWhatIsThere there := by
  constructor
  · intro f x h
    cases f <;> simp_all [there, Fits, Stands]
  · intro f h
    cases f <;> simp_all [there, Fits]

@[lungo_claim "lungo.law" subject eitherThere spec OneIsEnough]
theorem either_there_one_is_enough : OneIsEnough eitherThere := by
  constructor
  · intro a b x y ha hb
    cases a <;> cases b <;> cases x <;> cases y <;> simp_all [eitherThere, Stands]
  · intro a b h
    cases a <;> cases b <;> simp_all [eitherThere]

end Rack.Names
