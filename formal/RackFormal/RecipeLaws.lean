/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a recipe's can is guaranteed to hold, proved, and registered with lungo as
claims about `take`: the packaging is never the author's, a repository's root
gives only a LICENSE or NOTICE that the library's folder lacks, all that is the
library's own is there, each file once, and a recipe is refused exactly where
the author packages the library himself or no licence is found.
-/
import Lungo
import RackFormal.Recipe

namespace Rack.Recipe

/-! ## Lemmas -/

theorem pick_some {folder top : List Name} {n : Name} {o : Origin} (h : pick folder top n = some o) :
    (o = .folder ∧ n ∈ folder) ∨ (o = .top ∧ n ∉ folder ∧ n ∈ top) := by
  unfold pick at h
  split at h
  next hf => injection h with h; exact Or.inl ⟨h.symm, by simpa using hf⟩
  next hf =>
    split at h
    next ht => injection h with h; exact Or.inr ⟨h.symm, by simpa using hf, by simpa using ht⟩
    · cases h

theorem pick_none {folder top : List Name} {n : Name} : pick folder top n = none ↔ n ∉ folder ∧ n ∉ top := by
  unfold pick
  split
  next hf => simp at hf; simp [hf]
  next hf => split <;> simp_all

/-- What a can that is taken is made of. -/
theorem take_taken {folder top : List Name} {fs : List (Name × Origin)} (h : take folder top = .taken fs) :
    Name.manifest ∉ folder ∧ ∃ l, pick folder top .license = some l ∧
      ∀ n o, (n, o) ∈ fs ↔ (n = .manifest ∧ o = .recipe) ∨ (n = .module ∧ o = .generated) ∨ (n = .build ∧ o = .generated) ∨
        (n = .license ∧ o = l) ∨ (n = .notice ∧ pick folder top .notice = some o) ∨ (own n = true ∧ n ∈ folder ∧ o = .folder) := by
  unfold take at h
  split at h
  · cases h
  next hm =>
  split at h
  · cases h
  next l hl =>
  injection h with h
  subst h
  refine ⟨by simpa using hm, l, hl, fun n o => ?_⟩
  simp only [List.mem_append, List.mem_cons, List.not_mem_nil, or_false, List.mem_map, List.mem_filter, Option.mem_toList,
    Prod.mk.injEq]
  constructor
  · rintro ((h | h | h | h) | ⟨a, ha, rfl, rfl⟩ | ⟨a, ⟨ha, ho⟩, rfl, rfl⟩)
    · exact Or.inl h
    · exact Or.inr (Or.inl h)
    · exact Or.inr (Or.inr (Or.inl h))
    · exact Or.inr (Or.inr (Or.inr (Or.inl h)))
    · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, ha⟩))))
    · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr ⟨ho, ha, rfl⟩))))
  · rintro (h | h | h | h | ⟨rfl, h⟩ | ⟨ho, hn, rfl⟩)
    · exact Or.inl (Or.inl h)
    · exact Or.inl (Or.inr (Or.inl h))
    · exact Or.inl (Or.inr (Or.inr (Or.inl h)))
    · exact Or.inl (Or.inr (Or.inr (Or.inr h)))
    · exact Or.inr (Or.inl ⟨o, h, rfl, rfl⟩)
    · exact Or.inr (Or.inr ⟨n, ⟨hn, ho⟩, rfl, rfl⟩)

/-! ## The laws -/

/-- The type of the decision. -/
abbrev Taker := List Name → List Name → Verdict

/-- A can has its rack.toml from the recipe and both Bazel files from rack, and
none of the three from its author's repository. -/
@[lungo_spec "lungo.state"]
def PackagingIsTheRegistrys (d : Taker) : Prop :=
  ∀ folder top fs, d folder top = .taken fs → ∀ o,
    ((.manifest, o) ∈ fs ↔ o = .recipe) ∧ ((.module, o) ∈ fs ↔ o = .generated) ∧ ((.build, o) ∈ fs ↔ o = .generated)

/-- The repository's root gives a LICENSE or a NOTICE and nothing else, and only
one that it has and the library's folder has not. -/
@[lungo_spec "lungo.state"]
def RootGivesOnlyWhatIsLacking (d : Taker) : Prop :=
  ∀ folder top fs, d folder top = .taken fs → ∀ n, (n, .top) ∈ fs →
    (n = .license ∨ n = .notice) ∧ n ∉ folder ∧ n ∈ top

/-- The can has all that is the library's own, and the LICENSE and NOTICE that
the folder or the root has; what is said to be from the folder is there. -/
@[lungo_spec "lungo.state"]
def NothingIsLost (d : Taker) : Prop :=
  ∀ folder top fs, d folder top = .taken fs →
    (∀ n ∈ folder, own n = true ∨ n = .license ∨ n = .notice → (n, .folder) ∈ fs) ∧
    (∀ n ∈ top, n ∉ folder → n = .license ∨ n = .notice → (n, .top) ∈ fs) ∧
    (∀ n, (n, .folder) ∈ fs → n ∈ folder) ∧
    (∃ o, (.license, o) ∈ fs)

/-- No file is taken from two places. -/
@[lungo_spec "lungo.state"]
def EachFromOnePlace (d : Taker) : Prop :=
  ∀ folder top fs, d folder top = .taken fs → ∀ n a b, (n, a) ∈ fs → (n, b) ∈ fs → a = b

/-- A recipe is refused for the author's own packaging exactly when the folder
has his rack.toml, and for want of a licence exactly when neither place has one. -/
@[lungo_spec "lungo.state"]
def RefusedOnlyWithCause (d : Taker) : Prop :=
  ∀ folder top,
    (d folder top = .refused .packagedByAuthor ↔ .manifest ∈ folder) ∧
    (d folder top = .refused .noLicense ↔ .manifest ∉ folder ∧ .license ∉ folder ∧ .license ∉ top)

@[lungo_claim "lungo.law" subject take spec PackagingIsTheRegistrys]
theorem take_packaging_is_the_registrys : PackagingIsTheRegistrys take := by
  intro folder top fs h o
  obtain ⟨_, l, _, hm⟩ := take_taken h
  simp [hm, own]

@[lungo_claim "lungo.law" subject take spec RootGivesOnlyWhatIsLacking]
theorem take_root_gives_only_what_is_lacking : RootGivesOnlyWhatIsLacking take := by
  intro folder top fs h n hn
  obtain ⟨_, l, hl, hm⟩ := take_taken h
  rcases (hm n .top).mp hn with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩ | ⟨rfl, rfl⟩ | ⟨rfl, hp⟩ | ⟨_, _, e⟩
  · cases e
  · cases e
  · cases e
  · rcases pick_some hl with ⟨e, _⟩ | ⟨_, a, b⟩
    · cases e
    · exact ⟨Or.inl rfl, a, b⟩
  · rcases pick_some hp with ⟨e, _⟩ | ⟨_, a, b⟩
    · cases e
    · exact ⟨Or.inr rfl, a, b⟩
  · cases e

@[lungo_claim "lungo.law" subject take spec NothingIsLost]
theorem take_nothing_is_lost : NothingIsLost take := by
  intro folder top fs h
  obtain ⟨_, l, hl, hm⟩ := take_taken h
  refine ⟨fun n hn hk => ?_, fun n ht hf hk => ?_, fun n hn => ?_, l, by simp [hm]⟩
  · rcases hk with hk | rfl | rfl
    · simp [hm, hk, hn]
    · have : l = .folder := by simp [pick, hn] at hl; exact hl.symm
      simp [hm, this]
    · simp [hm, pick, hn]
  · rcases hk with rfl | rfl
    · have : l = .top := by simp [pick, hf, ht] at hl; exact hl.symm
      simp [hm, this]
    · simp [hm, pick, hf, ht]
  · rcases (hm n .folder).mp hn with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩ | ⟨rfl, rfl⟩ | ⟨rfl, hp⟩ | ⟨_, hf, _⟩
    · cases e
    · cases e
    · cases e
    · rcases pick_some hl with ⟨_, a⟩ | ⟨e, _⟩
      · exact a
      · cases e
    · rcases pick_some hp with ⟨_, a⟩ | ⟨e, _⟩
      · exact a
      · cases e
    · exact hf

@[lungo_claim "lungo.law" subject take spec EachFromOnePlace]
theorem take_each_from_one_place : EachFromOnePlace take := by
  intro folder top fs h n a b ha hb
  obtain ⟨_, l, _, hm⟩ := take_taken h
  have ha := (hm n a).mp ha
  have hb := (hm n b).mp hb
  cases n <;> simp_all [own]

@[lungo_claim "lungo.law" subject take spec RefusedOnlyWithCause]
theorem take_refused_only_with_cause : RefusedOnlyWithCause take := by
  intro folder top
  unfold take
  split
  next hm => simp at hm; simp [hm]
  next hm =>
    simp at hm
    split
    next hl => have := pick_none.mp hl; simp [hm, this]
    next l hl =>
      have : ¬(Name.license ∉ folder ∧ Name.license ∉ top) := fun e => by
        rw [pick_none.mpr e] at hl; cases hl
      refine ⟨by simp [hm], ?_⟩
      constructor
      · intro e; cases e
      · intro e; exact absurd e.2 this

end Rack.Recipe
