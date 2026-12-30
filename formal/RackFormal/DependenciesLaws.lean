/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of the cans that are locked, fetched and proved, proved, and
registered with lungo as claims: a project gets what its crates and their tests
ask for and what those cans use, all of it and nothing else; what a build script
uses is asked for wherever its crate is built, and what another crate's tests need
is nothing to a project; and a can is said to be for the scripts or for the tests
alone exactly where nothing else needs it.
-/
import Lungo
import RackFormal.Dependencies

namespace Rack.Dependencies

open Rack.Project (Request Version)

/-- A request that a resolution has to meet: one of the crates at hand, for
themselves or for their tests, or one that a can so reached has for itself. A
crate at hand is no can. -/
inductive Reached (cs own : List Crate) : Request → Prop where
  | asked {c : Crate} {r : Request} : c ∈ own → r ∈ always c ∨ r ∈ c.testDependencies →
      (∀ o ∈ own, o.name ≠ r.name) → Reached cs own r
  | used {q r : Request} {c : Crate} : Reached cs own q → release cs q = some c → r ∈ always c →
      (∀ o ∈ own, o.name ≠ r.name) → Reached cs own r

/-! ## Lemmas -/

theorem mem_forCans {own : List Crate} {rs : List Request} {r : Request} :
    r ∈ forCans own rs ↔ r ∈ rs ∧ ∀ o ∈ own, o.name ≠ r.name := by
  simp [forCans]

theorem mem_uses {cs : List Crate} {q r : Request} :
    r ∈ uses cs q ↔ ∃ c, release cs q = some c ∧ r ∈ always c := by
  unfold uses
  split <;> simp_all [asks, withTests]

theorem mem_further {cs own : List Crate} {met : List Request} {r : Request} :
    r ∈ further cs own met ↔
      (∃ q ∈ met, ∃ c, release cs q = some c ∧ r ∈ always c) ∧ (∀ o ∈ own, o.name ≠ r.name) ∧ r ∉ met := by
  simp only [further, List.mem_filter, mem_forCans, List.mem_flatMap, mem_uses, Bool.not_eq_true', List.contains_eq_mem,
    decide_eq_false_iff_not, and_assoc]

theorem follow_keeps {cs own : List Crate} {r : Request} : ∀ fuel met, r ∈ met → r ∈ follow cs own fuel met
  | 0, _, h => h
  | fuel + 1, met, h => by
    unfold follow
    split
    · exact h
    · exact follow_keeps fuel _ (List.mem_append_left _ h)

theorem follow_reached {cs own : List Crate} : ∀ fuel met, (∀ r ∈ met, Reached cs own r) →
    ∀ r ∈ follow cs own fuel met, Reached cs own r
  | 0, _, h => h
  | fuel + 1, met, h => by
    unfold follow
    split
    · exact h
    · refine follow_reached fuel _ (fun r hr => ?_)
      rcases List.mem_append.mp hr with hr | hr
      · exact h r hr
      · obtain ⟨⟨q, hq, c, hc, hd⟩, ho, _⟩ := mem_further.mp hr
        exact .used (h q hq) hc hd ho

/-- How many of the releases' requests were not met. -/
def left (cs : List Crate) (met : List Request) : Nat :=
  ((cs.flatMap always).filter (fun r => !met.contains r)).length

theorem filter_no_longer {p q : Request → Bool} (h : ∀ x, q x = true → p x = true) :
    ∀ l : List Request, (l.filter q).length ≤ (l.filter p).length
  | [] => Nat.le_refl _
  | x :: l => by
    have ih := filter_no_longer h l
    have hx := h x
    cases hq : q x <;> cases hp : p x <;> simp [hq, hp] at hx ⊢ <;> omega

theorem filter_shorter {p q : Request → Bool} (h : ∀ x, q x = true → p x = true) {a : Request} (hp : p a = true) (hq : q a = false) :
    ∀ l : List Request, a ∈ l → (l.filter q).length < (l.filter p).length
  | [], ha => by cases ha
  | x :: l, ha => by
    have hx := h x
    rcases List.mem_cons.mp ha with rfl | ha
    · have := filter_no_longer h l
      simp [hq, hp]; omega
    · have ih := filter_shorter h hp hq l ha
      cases hq' : q x <;> cases hp' : p x <;> simp [hq', hp'] at hx ⊢ <;> omega

theorem dependency_of_release {cs : List Crate} {q r : Request} {c : Crate} (hc : release cs q = some c)
    (hr : r ∈ always c) : r ∈ cs.flatMap always :=
  List.mem_flatMap.mpr ⟨c, List.mem_of_find?_eq_some hc, hr⟩

theorem follow_closed {cs own : List Crate} : ∀ fuel met, left cs met ≤ fuel → further cs own (follow cs own fuel met) = []
  | 0, met, h => by
    unfold follow
    rw [List.eq_nil_iff_forall_not_mem]
    intro r hr
    obtain ⟨⟨q, _, c, hc, hd⟩, _, hn⟩ := mem_further.mp hr
    have : r ∈ (cs.flatMap always).filter (fun r => !met.contains r) :=
      List.mem_filter.mpr ⟨dependency_of_release hc hd, by simpa using hn⟩
    have h0 : left cs met = 0 := by omega
    rw [left, List.length_eq_zero_iff] at h0
    rw [h0] at this
    cases this
  | fuel + 1, met, h => by
    unfold follow
    split
    next he => exact List.isEmpty_iff.mp he
    next he =>
      apply follow_closed fuel
      obtain ⟨r, hr⟩ : ∃ r, r ∈ further cs own met := by
        cases hf : further cs own met with
        | nil => simp [hf] at he
        | cons r _ => exact ⟨r, List.mem_cons_self ..⟩
      obtain ⟨⟨q, _, c, hc, hd⟩, _, hn⟩ := mem_further.mp hr
      have : left cs (met ++ further cs own met) < left cs met :=
        filter_shorter (a := r) (fun x hx => by simp at hx ⊢; exact hx.1) (by simpa using hn) (by simp [hr]) _
          (dependency_of_release hc hd)
      omega

theorem mem_reads {cs own : List Crate} {r : Request} : r ∈ reads cs own ↔ Reached cs own r := by
  constructor
  · refine follow_reached _ _ (fun r hr => ?_) r
    obtain ⟨hr, ho⟩ := mem_forCans.mp hr
    obtain ⟨c, hc, ha⟩ := List.mem_flatMap.mp hr
    exact .asked hc (by simpa [asks, withTests] using ha) ho
  · intro h
    induction h with
    | asked hc ha ho =>
      refine follow_keeps _ _ (mem_forCans.mpr ⟨List.mem_flatMap.mpr ⟨_, hc, ?_⟩, ho⟩)
      simpa [asks, withTests] using ha
    | used _ hc hd ho ih =>
      rename_i q r c _
      apply Classical.byContradiction
      intro hn
      have hm : r ∈ further cs own (reads cs own) := mem_further.mpr ⟨⟨q, ih, c, hc, hd⟩, ho, hn⟩
      have hl : left cs (forCans own (own.flatMap (asks .folder))) ≤ (cs.flatMap always).length := List.length_filter_le _ _
      rw [reads, follow_closed _ _ hl] at hm
      cases hm

theorem release_bare (cs : List Crate) (r : Request) : release (cs.map bare) r = (release cs r).map bare := by
  unfold release
  rw [List.find?_map]
  rfl

theorem reached_bare {cs own : List Crate} {r : Request} : Reached (cs.map bare) own r ↔ Reached cs own r := by
  constructor
  · intro h
    induction h with
    | asked hc ha ho => exact .asked hc ha ho
    | used _ hc hd ho ih =>
      rw [release_bare, Option.map_eq_some_iff] at hc
      obtain ⟨c, hc, rfl⟩ := hc
      exact .used ih hc hd ho
  · intro h
    induction h with
    | asked hc ha ho => exact .asked hc ha ho
    | used _ hc hd ho ih => exact .used (c := bare _) ih (by rw [release_bare, hc]; rfl) hd ho

/-! ## The laws -/

/-- The type of `reads`. -/
abbrev Reader := List Crate → List Crate → List Request

/-- A resolution meets every request that it has to, and no other. -/
@[lungo_spec "lungo.state"]
def ReadsAllThatIsReached (d : Reader) : Prop :=
  ∀ cs own r, r ∈ d cs own ↔ Reached cs own r

/-- Releases that differ in their test tables alone give the same requests: no
project locks, fetches or proves a can for the tests of another's crate. -/
@[lungo_spec "lungo.state"]
def AnothersTestsAskForNothing (d : Reader) : Prop :=
  ∀ cs cs' own, cs.map bare = cs'.map bare → ∀ r, r ∈ d cs own ↔ r ∈ d cs' own

/-- What a crate at hand names for its tests is met, as what it uses itself is,
but for the crates at hand. -/
@[lungo_spec "lungo.state"]
def OwnTestsAreServed (d : Reader) : Prop :=
  ∀ cs own, ∀ c ∈ own, ∀ r, r ∈ always c ∨ r ∈ c.testDependencies → (∀ o ∈ own, o.name ≠ r.name) → r ∈ d cs own

/-- The type of `asks`. -/
abbrev Asker := Place → Crate → List Request

/-- A crate asks for its test-only cans exactly where it is built with its
tests, and everywhere for those that it uses itself and those of its build script. -/
@[lungo_spec "lungo.state"]
def AsksForTestsWhereTheyAreBuilt (d : Asker) : Prop :=
  ∀ place c r, r ∈ d place c ↔
    r ∈ c.dependencies ∨ r ∈ c.buildDependencies ∨ (withTests place = true ∧ r ∈ c.testDependencies)

/-- The type of `label`. -/
abbrev Labeller := List Crate → List Crate → String → Label

/-- That something in the locked graph leads to this name, from those tables of
the crates at hand that `part` leaves them. -/
def Leads (part : Crate → Crate) (cs own : List Crate) (n : String) : Prop :=
  ∃ r, Reached (cs.map (settle cs)) (own.map (fun c => part (settle cs c))) r ∧ r.name = n

/-- That a crate at hand uses it itself. -/
def Used (own : List Crate) (n : String) : Prop :=
  ∃ c ∈ own, ∃ r ∈ c.dependencies, r.name = n

/-- A can that is said to be for the tests alone is in no crate's own table, and
nothing that those tables and those of the scripts lead to in the locked graph
needs it; and each that is so is said to be. -/
@[lungo_spec "lungo.state"]
def TestMeansForTestsAlone (d : Labeller) : Prop :=
  ∀ cs own n, d cs own n = .test ↔ ¬ Used own n ∧ ¬ Leads core cs own n ∧ ¬ Leads bare cs own n

/-- A can is said to be for the build scripts exactly where one of them needs it
and no crate at hand does for itself. -/
@[lungo_spec "lungo.state"]
def BuildMeansForScriptsAlone (d : Labeller) : Prop :=
  ∀ cs own n, d cs own n = .build ↔ ¬ Used own n ∧ ¬ Leads core cs own n ∧ Leads bare cs own n

/-- A can is direct exactly where a crate at hand uses it itself. -/
@[lungo_spec "lungo.state"]
def DirectMeansUsed (d : Labeller) : Prop :=
  ∀ cs own n, d cs own n = .direct ↔ Used own n

@[lungo_claim "lungo.law" subject reads spec ReadsAllThatIsReached]
theorem reads_all_that_is_reached : ReadsAllThatIsReached reads :=
  fun _ _ _ => mem_reads

@[lungo_claim "lungo.law" subject reads spec AnothersTestsAskForNothing]
theorem anothers_tests_ask_for_nothing : AnothersTestsAskForNothing reads := by
  intro cs cs' own h r
  rw [mem_reads, mem_reads, ← reached_bare, h, reached_bare]

@[lungo_claim "lungo.law" subject reads spec OwnTestsAreServed]
theorem own_tests_are_served : OwnTestsAreServed reads :=
  fun _ _ _ hc _ hr ho => mem_reads.mpr (.asked hc hr ho)

@[lungo_claim "lungo.law" subject asks spec AsksForTestsWhereTheyAreBuilt]
theorem asks_for_tests_where_they_are_built : AsksForTestsWhereTheyAreBuilt asks := by
  intro place c r
  cases place <;> simp [asks, withTests, always]

theorem used_iff {own : List Crate} {n : String} :
    (own.any (fun c => c.dependencies.any (fun r => r.name = n))) = true ↔ Used own n := by
  simp [Used]

theorem leads_iff {part : Crate → Crate} {cs own : List Crate} {n : String} :
    ((needed part cs own).any (fun r => r.name = n)) = true ↔ Leads part cs own n := by
  simp only [Leads, needed, List.any_eq_true, decide_eq_true_eq, mem_reads]

theorem label_eq (cs own : List Crate) (n : String) [Decidable (Used own n)] [Decidable (Leads core cs own n)]
    [Decidable (Leads bare cs own n)] :
    label cs own n =
      if Used own n then .direct else if Leads core cs own n then .transitive else if Leads bare cs own n then .build else .test := by
  simp only [label, used_iff, leads_iff]

@[lungo_claim "lungo.law" subject label spec TestMeansForTestsAlone]
theorem test_means_for_tests_alone : TestMeansForTestsAlone label := by
  classical
  intro cs own n
  rw [label_eq]
  by_cases hu : Used own n <;> by_cases hc : Leads core cs own n <;> by_cases hb : Leads bare cs own n <;> simp [hu, hc, hb]

@[lungo_claim "lungo.law" subject label spec BuildMeansForScriptsAlone]
theorem build_means_for_scripts_alone : BuildMeansForScriptsAlone label := by
  classical
  intro cs own n
  rw [label_eq]
  by_cases hu : Used own n <;> by_cases hc : Leads core cs own n <;> by_cases hb : Leads bare cs own n <;> simp [hu, hc, hb]

@[lungo_claim "lungo.law" subject label spec DirectMeansUsed]
theorem direct_means_used : DirectMeansUsed label := by
  classical
  intro cs own n
  rw [label_eq]
  by_cases hu : Used own n <;> by_cases hc : Leads core cs own n <;> by_cases hb : Leads bare cs own n <;> simp [hu, hc, hb]

end Rack.Dependencies
