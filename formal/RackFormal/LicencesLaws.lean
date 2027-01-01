/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of a can's licence, proved, and registered with lungo as claims: an expression is taken
exactly when every licence and exception in it is known and open, and it is said to ask nothing only when
whoever uses the can may choose licences that ask nothing.
-/
import Lungo
import RackFormal.Licences

namespace Rack.Licences

/-- A licence that an expression names. -/
inductive Names : Expr → Term → Prop where
  | term {t : Term} : Names (.term t) t
  | bothLeft {a b : Expr} {t : Term} : Names a t → Names (.both a b) t
  | bothRight {a b : Expr} {t : Term} : Names b t → Names (.both a b) t
  | eitherLeft {a b : Expr} {t : Term} : Names a t → Names (.either a b) t
  | eitherRight {a b : Expr} {t : Term} : Names b t → Names (.either a b) t

/-- The licences that whoever uses a can under an expression may keep to. -/
inductive Keeps : Expr → List Term → Prop where
  | term {t : Term} : Keeps (.term t) [t]
  | both {a b : Expr} {x y : List Term} : Keeps a x → Keeps b y → Keeps (.both a b) (x ++ y)
  | left {a b : Expr} {x : List Term} : Keeps a x → Keeps (.either a b) x
  | right {a b : Expr} {x : List Term} : Keeps b x → Keeps (.either a b) x

/-- Whether a licence of an expression is taken: its identifier is an open licence's, and its exception, if
it has one, is known. -/
def Open (t : Table) (x : Term) : Prop :=
  (∃ a, standing t x.licence = some (.taken a)) ∧ ∀ e, x.exception = some e → e ∈ t.exceptions

/-- A licence that is known to ask nothing. -/
def AsksNothing (t : Table) (x : Term) : Prop := standing t x.licence = some (.taken false)

/-! ## The laws -/

/-- An expression is taken exactly when every licence that it names is, also one that is only a choice. -/
@[lungo_spec "lungo.property"]
def TakenWhenAllAreOpen (f : Table → Expr → Option Refusal) : Prop :=
  ∀ t e, f t e = none ↔ ∀ x, Names e x → Open t x

/-- A refusal says what is so of a licence or an exception that the expression names. -/
@[lungo_spec "lungo.property"]
def RefusalIsSo (f : Table → Expr → Option Refusal) : Prop :=
  ∀ t e r, f t e = some r → ∃ x, Names e x ∧ match r with
    | .unknownLicence id => x.licence = id ∧ standing t id = none
    | .unclearLicence id cs => x.licence = id ∧ standing t id = some (.unclear cs)
    | .notOpen id => x.licence = id ∧ standing t id = some .notOpen
    | .unknownException id => x.exception = some id ∧ id ∉ t.exceptions

/-- An expression is said to ask nothing exactly when its user may keep to licences that are all known to ask
nothing. -/
@[lungo_spec "lungo.property"]
def AsksNothingWhenOneMay (f : Table → Expr → Asks) : Prop :=
  ∀ t e, f t e = nothing ↔ ∃ xs, Keeps e xs ∧ ∀ x ∈ xs, AsksNothing t x

/-- What is said to ask something, or to be unknown, is a licence of the expression of which that is so. -/
@[lungo_spec "lungo.property"]
def AsksWhatIsSo (f : Table → Expr → Asks) : Prop :=
  ∀ t e, (∀ id ∈ (f t e).asking, ∃ x, Names e x ∧ x.licence = id ∧ standing t id = some (.taken true)) ∧
    (∀ id ∈ (f t e).unknown, ∃ x, Names e x ∧ x.licence = id ∧ ∀ a, standing t id ≠ some (.taken a))

/-! ## Proofs -/

theorem refuseTerm_none {t : Table} {x : Term} : refuseTerm t x = none ↔ Open t x := by
  unfold refuseTerm Open
  cases hs : standing t x.licence with
  | none => simp
  | some s =>
    cases s with
    | unclear c => simp
    | notOpen => simp
    | taken a =>
      cases he : x.exception with
      | none => simp
      | some e => simp

@[lungo_claim "lungo.law" subject refuse spec TakenWhenAllAreOpen]
theorem refuse_taken_when_all_are_open : TakenWhenAllAreOpen refuse := by
  intro t e
  induction e with
  | term x =>
    simp only [refuse, refuseTerm_none]
    exact ⟨fun h y hy => by cases hy; exact h, fun h => h x .term⟩
  | both a b iha ihb =>
    simp only [refuse, Option.or_eq_none_iff, iha, ihb]
    constructor
    · rintro ⟨ha, hb⟩ x hx
      cases hx with
      | bothLeft h => exact ha x h
      | bothRight h => exact hb x h
    · exact fun h => ⟨fun x hx => h x (.bothLeft hx), fun x hx => h x (.bothRight hx)⟩
  | either a b iha ihb =>
    simp only [refuse, Option.or_eq_none_iff, iha, ihb]
    constructor
    · rintro ⟨ha, hb⟩ x hx
      cases hx with
      | eitherLeft h => exact ha x h
      | eitherRight h => exact hb x h
    · exact fun h => ⟨fun x hx => h x (.eitherLeft hx), fun x hx => h x (.eitherRight hx)⟩

@[lungo_claim "lungo.law" subject refuse spec RefusalIsSo]
theorem refuse_refusal_is_so : RefusalIsSo refuse := by
  intro t e r h
  induction e with
  | term x =>
    refine ⟨x, .term, ?_⟩
    simp only [refuse, refuseTerm] at h
    split at h
    next hs => injection h with h; subst h; exact ⟨rfl, hs⟩
    next hs => injection h with h; subst h; exact ⟨rfl, hs⟩
    next hs => injection h with h; subst h; exact ⟨rfl, hs⟩
    next =>
      split at h
      · cases h
      next e he =>
        split at h
        · cases h
        next hx => injection h with h; subst h; exact ⟨he, by simpa using hx⟩
  | both a b iha ihb =>
    simp only [refuse, Option.or_eq_some_iff] at h
    rcases h with h | ⟨_, h⟩
    · obtain ⟨x, hx, hr⟩ := iha h; exact ⟨x, .bothLeft hx, hr⟩
    · obtain ⟨x, hx, hr⟩ := ihb h; exact ⟨x, .bothRight hx, hr⟩
  | either a b iha ihb =>
    simp only [refuse, Option.or_eq_some_iff] at h
    rcases h with h | ⟨_, h⟩
    · obtain ⟨x, hx, hr⟩ := iha h; exact ⟨x, .eitherLeft hx, hr⟩
    · obtain ⟨x, hx, hr⟩ := ihb h; exact ⟨x, .eitherRight hx, hr⟩

theorem joined_nothing {a b : Asks} : (⟨a.asking ++ b.asking, a.unknown ++ b.unknown⟩ : Asks) = nothing ↔ a = nothing ∧ b = nothing := by
  obtain ⟨p, q⟩ := a
  obtain ⟨r, s⟩ := b
  simp only [nothing, Asks.mk.injEq, List.append_eq_nil_iff]
  constructor
  · rintro ⟨⟨a, b⟩, c, d⟩; exact ⟨⟨a, c⟩, b, d⟩
  · rintro ⟨⟨a, c⟩, b, d⟩; exact ⟨⟨a, b⟩, c, d⟩

@[lungo_claim "lungo.law" subject asks spec AsksNothingWhenOneMay]
theorem asks_nothing_when_one_may : AsksNothingWhenOneMay asks := by
  intro t e
  induction e with
  | term x =>
    have hk : (∃ xs, Keeps (.term x) xs ∧ ∀ y ∈ xs, AsksNothing t y) ↔ AsksNothing t x := by
      constructor
      · rintro ⟨xs, h, ha⟩; cases h; exact ha x (List.mem_singleton.mpr rfl)
      · intro h; exact ⟨[x], .term, by simpa using h⟩
    rw [hk]
    unfold asks AsksNothing
    split
    next hs => simp [hs, nothing]
    next hs => simp [hs]
    next h1 h2 =>
      simp only [nothing, Asks.mk.injEq, List.cons_ne_nil, and_false, false_iff]
      exact h2
  | both a b iha ihb =>
    simp only [asks, joined_nothing, iha, ihb]
    constructor
    · rintro ⟨⟨xs, hx, h⟩, ys, hy, k⟩
      refine ⟨xs ++ ys, .both hx hy, fun z hz => ?_⟩
      rcases List.mem_append.mp hz with hz | hz
      · exact h z hz
      · exact k z hz
    · rintro ⟨_, h, k⟩
      cases h with
      | both hx hy =>
        exact ⟨⟨_, hx, fun z hz => k z (List.mem_append_left _ hz)⟩, _, hy, fun z hz => k z (List.mem_append_right _ hz)⟩
  | either a b iha ihb =>
    have hk : (∃ xs, Keeps (.either a b) xs ∧ ∀ y ∈ xs, AsksNothing t y) ↔ asks t a = nothing ∨ asks t b = nothing := by
      rw [iha, ihb]
      constructor
      · rintro ⟨xs, h, k⟩
        cases h with
        | left h => exact .inl ⟨xs, h, k⟩
        | right h => exact .inr ⟨xs, h, k⟩
      · rintro (⟨xs, h, k⟩ | ⟨xs, h, k⟩)
        · exact ⟨xs, .left h, k⟩
        · exact ⟨xs, .right h, k⟩
    rw [hk]
    have hu : asks t (.either a b) = if asks t a = nothing ∨ asks t b = nothing then nothing
        else ⟨(asks t a).asking ++ (asks t b).asking, (asks t a).unknown ++ (asks t b).unknown⟩ := rfl
    rw [hu]
    by_cases h : asks t a = nothing ∨ asks t b = nothing
    · simp only [h, ite_true]
    · simp only [h, ite_false, joined_nothing, iff_false]
      exact fun x => h (.inl x.1)

@[lungo_claim "lungo.law" subject asks spec AsksWhatIsSo]
theorem asks_what_is_so : AsksWhatIsSo asks := by
  intro t e
  induction e with
  | term x =>
    unfold asks
    split
    next hs => simp only [List.mem_singleton, List.not_mem_nil, false_implies, implies_true, and_true]; rintro _ rfl; exact ⟨x, .term, rfl, hs⟩
    next hs => simp [nothing]
    next h1 h2 =>
      simp only [List.mem_singleton, List.not_mem_nil, false_implies, implies_true, true_and]
      rintro _ rfl
      refine ⟨x, .term, rfl, fun a h => ?_⟩
      cases a
      · exact h2 h
      · exact h1 h
  | both a b iha ihb =>
    simp only [asks, List.mem_append]
    constructor
    · rintro id (h | h)
      · obtain ⟨x, hx, k⟩ := iha.1 id h; exact ⟨x, .bothLeft hx, k⟩
      · obtain ⟨x, hx, k⟩ := ihb.1 id h; exact ⟨x, .bothRight hx, k⟩
    · rintro id (h | h)
      · obtain ⟨x, hx, k⟩ := iha.2 id h; exact ⟨x, .bothLeft hx, k⟩
      · obtain ⟨x, hx, k⟩ := ihb.2 id h; exact ⟨x, .bothRight hx, k⟩
  | either a b iha ihb =>
    unfold asks
    split
    · simp [nothing]
    · simp only [List.mem_append]
      constructor
      · rintro id (h | h)
        · obtain ⟨x, hx, k⟩ := iha.1 id h; exact ⟨x, .eitherLeft hx, k⟩
        · obtain ⟨x, hx, k⟩ := ihb.1 id h; exact ⟨x, .eitherRight hx, k⟩
      · rintro id (h | h)
        · obtain ⟨x, hx, k⟩ := iha.2 id h; exact ⟨x, .eitherLeft hx, k⟩
        · obtain ⟨x, hx, k⟩ := ihb.2 id h; exact ⟨x, .eitherRight hx, k⟩

end Rack.Licences
