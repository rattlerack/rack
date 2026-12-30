/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of a crate's build file, proved, and registered with lungo as
claims. Of the libraries: the asking ends, after at most one run more than there are
libraries for the crate and one for its tests; a crate is given what the compiler
missed, and what its build file gave before only where the compiler is not content or
nothing may go; what is given is what the compiler was content with; and no library is
given twice. Of an author's own file: rack goes on only where everything that it says is
taken, told, named by the author or nobody's concern, a refusal names exactly what is
not settled, and a name that the file does not say is refused.
-/
import Lungo
import RackFormal.BuildFile

namespace Rack.BuildFile

/-- The type of `ask`. -/
abbrev Asker := List String → List String × List String → Bool → Compiler → Asked

/-- The compiler missed `l` in one of `runs`, in which the crate was not given it. -/
def Missed (say : Compiler) (runs : List Run) (tests : Bool) (l : String) : Prop :=
  ∃ r ∈ runs, r.tests = tests ∧ l ∉ r.libs ∧ ∃ missing, say r.libs tests = .asks missing ∧ l ∈ missing

/-- It ends, whatever the compiler says: after at most one run more than there are
libraries for the crate, and as many with its tests. As the tests start with what the
crate got, both together are at most two more than there are libraries. -/
@[lungo_spec "lungo.state"]
def EndsInTime (d : Asker) : Prop :=
  ∀ all had mayDrop say,
    ((d all had mayDrop say).runs.filter (fun r => !r.tests)).length ≤ all.length + 1 ∧
    ((d all had mayDrop say).runs.filter (fun r => r.tests)).length ≤ all.length + 1 ∧
    (d all had mayDrop say).runs.length ≤ all.length + 2

/-- Whatever is given is a library of the toolchain that the compiler missed, or was in
the build file. What the crate itself is given was missed without its tests, and what
the tests are given with them. -/
@[lungo_spec "lungo.state"]
def NothingUnasked (d : Asker) : Prop :=
  ∀ all had mayDrop say,
    (∀ l ∈ (d all had mayDrop say).own,
      (l ∈ all ∧ Missed say (d all had mayDrop say).runs false l) ∨ l ∈ had.1) ∧
    (∀ l ∈ (d all had mayDrop say).tests,
      (l ∈ all ∧ Missed say (d all had mayDrop say).runs true l) ∨ l ∈ had.2)

/-- Where the compiler is content and what is not needed may go, everything that is given
was missed, and the compiler is content with exactly that: the crate alone with its own,
and the crate with its tests with both. -/
@[lungo_spec "lungo.state"]
def ExactlyWhatIsNeeded (d : Asker) : Prop :=
  ∀ all had say, (d all had true say).compiles = true →
    (∀ l ∈ (d all had true say).own, Missed say (d all had true say).runs false l) ∧
    (∀ l ∈ (d all had true say).tests, Missed say (d all had true say).runs true l) ∧
    say (d all had true say).own false = .compiles ∧
    say ((d all had true say).own ++ (d all had true say).tests) true = .compiles

/-- No library is given both to the crate and to its tests. -/
@[lungo_spec "lungo.state"]
def NoneInBoth (d : Asker) : Prop :=
  ∀ all had mayDrop say, ∀ l ∈ (d all had mayDrop say).own, l ∉ (d all had mayDrop say).tests

/-- Where the compiler is not content, or nothing may go, everything that the build file
gave is still given: to the crate what was the crate's, and to one of the two what was
the tests'. -/
@[lungo_spec "lungo.state"]
def NothingLost (d : Asker) : Prop :=
  ∀ all had mayDrop say, (d all had mayDrop say).compiles = false ∨ mayDrop = false →
    (∀ l ∈ had.1, l ∈ (d all had mayDrop say).own) ∧
    (∀ l ∈ had.2, l ∈ (d all had mayDrop say).own ∨ l ∈ (d all had mayDrop say).tests)

/-- What a crate was given in a run, it keeps. -/
@[lungo_spec "lungo.state"]
def WhatWasGivenStays (d : Asker) : Prop :=
  ∀ all had mayDrop say, ∀ r ∈ (d all had mayDrop say).runs, ∀ l ∈ r.libs,
    l ∈ (d all had mayDrop say).own ∨ (r.tests = true ∧ l ∈ (d all had mayDrop say).tests)

/-- The compiler is said to be content exactly where it was, with the tests. -/
@[lungo_spec "lungo.state"]
def ContentAsItWas (d : Asker) : Prop :=
  ∀ all had mayDrop say, (d all had mayDrop say).compiles = true ↔
    ∃ r ∈ (d all had mayDrop say).runs, r.tests = true ∧ say r.libs true = .compiles

/-- The tests are asked for only once the crate compiles alone. -/
@[lungo_spec "lungo.state"]
def TestsAfterTheCrate (d : Asker) : Prop :=
  ∀ all had mayDrop say, (∃ r ∈ (d all had mayDrop say).runs, r.tests = true) ↔
    ∃ r ∈ (d all had mayDrop say).runs, r.tests = false ∧ say r.libs false = .compiles

/-- rack gives up only where the compiler has another reason, or misses nothing of the
toolchain's that it was not given. -/
@[lungo_spec "lungo.state"]
def GivesUpOnlyAtTheEnd (d : Asker) : Prop :=
  ∀ all had mayDrop say, (d all had mayDrop say).compiles = false →
    ∃ r ∈ (d all had mayDrop say).runs, say r.libs r.tests = .fails ∨
      ∃ missing, say r.libs r.tests = .asks missing ∧ ∀ l ∈ missing, l ∈ all → l ∈ r.libs

/-- A crate that compiles with `std` alone is given nothing, but what its build file gave
where that stays; and its tests are given nothing where they compile so too. -/
@[lungo_spec "lungo.state"]
def StdAloneIsEnough (d : Asker) : Prop :=
  ∀ all had mayDrop say, say [] false = .compiles →
    (∀ l ∈ (d all had mayDrop say).own, l ∈ had.1) ∧
    ((d all had mayDrop say).compiles = true → mayDrop = true → (d all had mayDrop say).own = []) ∧
    (say [] true = .compiles → (d all had mayDrop say).compiles = true ∧
      (∀ l ∈ (d all had mayDrop say).tests, l ∈ had.2) ∧
      (mayDrop = true → (d all had mayDrop say).tests = []))

theorem mem_lacking {all libs missing : List String} {l : String} :
    l ∈ lacking all libs missing ↔ l ∈ all ∧ l ∈ missing ∧ l ∉ libs := by
  simp [lacking]

theorem mem_without {ls others : List String} {l : String} :
    l ∈ without ls others ↔ l ∈ ls ∧ l ∉ others := by
  simp [without]

/-- Everything that one climb guarantees. -/
structure Climbed (all : List String) (say : Compiler) (tests : Bool) (libs : List String) (e : End) : Prop where
  grown : ∃ more, e.libs = libs ++ more ∧ ∀ l ∈ more, l ∉ libs ∧ l ∈ all ∧ Missed say e.runs tests l
  counted : e.runs.length + (left all e.libs).length ≤ (left all libs).length + 1
  flagged : ∀ r ∈ e.runs, r.tests = tests
  within : ∀ r ∈ e.runs, ∀ l ∈ r.libs, l ∈ e.libs
  content : e.content = true → say e.libs tests = .compiles
  last : ∃ r ∈ e.runs, r.libs = e.libs
  only : (∃ r ∈ e.runs, say r.libs tests = .compiles) → e.content = true
  ended : e.content = false → ∃ r ∈ e.runs, say r.libs tests = .fails ∨
    ∃ missing, say r.libs tests = .asks missing ∧ ∀ l ∈ missing, l ∈ all → l ∈ r.libs

theorem climbed (all : List String) (say : Compiler) (tests : Bool) (libs : List String) :
    Climbed all say tests libs (climb all say tests libs) := by
  fun_induction climb all say tests libs with
  | case1 libs h => exact ⟨⟨[], by simp⟩, by simp; omega, by simp, by simp, by simp [h], by simp, by simp, by simp⟩
  | case2 libs h => exact ⟨⟨[], by simp⟩, by simp; omega, by simp, by simp, by simp, by simp, by simp [h], by simp [h]⟩
  | case3 libs missing h none =>
    refine ⟨⟨[], by simp⟩, by simp; omega, by simp, by simp, by simp, by simp, by simp [h], fun _ => ?_⟩
    refine ⟨_, List.mem_singleton.mpr rfl, .inr ⟨missing, h, fun l hm ha => ?_⟩⟩
    refine Classical.byContradiction fun hn => ?_
    have := mem_lacking.mpr ⟨ha, hm, hn⟩
    rw [none] at this
    cases this
  | case4 libs missing h some e ih =>
    change Climbed all say tests (libs ++ lacking all libs missing) e at ih
    obtain ⟨more, he, hm⟩ := ih.grown
    refine ⟨⟨lacking all libs missing ++ more, by simp [he], fun l hl => ?_⟩, ?_, ?_, ?_, ih.content, ?_, ?_, ?_⟩
    · rcases List.mem_append.mp hl with hl | hl
      · have hl' := mem_lacking.mp hl
        exact ⟨hl'.2.2, hl'.1, _, List.mem_cons_self, rfl, hl'.2.2, missing, h, hl'.2.1⟩
      · obtain ⟨hn, ha, r, hr, hs⟩ := hm l hl
        exact ⟨fun hc => hn (List.mem_append_left _ hc), ha, r, List.mem_cons_of_mem _ hr, hs⟩
    · have := ih.counted
      have := left_lt some
      simp only [List.length_cons]
      omega
    · intro r hr
      rcases List.mem_cons.mp hr with rfl | hr
      · rfl
      · exact ih.flagged r hr
    · intro r hr l hl
      rcases List.mem_cons.mp hr with rfl | hr
      · show l ∈ e.libs
        rw [he]
        exact List.mem_append_left _ (List.mem_append_left _ hl)
      · exact ih.within r hr l hl
    · obtain ⟨r, hr, hs⟩ := ih.last
      exact ⟨r, List.mem_cons_of_mem _ hr, hs⟩
    · rintro ⟨r, hr, hs⟩
      rcases List.mem_cons.mp hr with rfl | hr
      · simp [h] at hs
      · exact ih.only ⟨r, hr, hs⟩
    · intro hf
      obtain ⟨r, hr, hs⟩ := ih.ended hf
      exact ⟨r, List.mem_cons_of_mem _ hr, hs⟩

/-- The two climbs that `ask` makes, and what it makes of them. -/
theorem asked (all : List String) (had : List String × List String) (mayDrop : Bool) (say : Compiler) :
    ∃ alone, Climbed all say false [] alone ∧
      ((alone.content = false ∧ ask all had mayDrop say =
          { own := alone.libs ++ without had.1 alone.libs
            tests := without had.2 (alone.libs ++ without had.1 alone.libs)
            compiles := false, runs := alone.runs }) ∨
       (alone.content = true ∧ ∃ both, Climbed all say true alone.libs both ∧
          ((both.content = true ∧ mayDrop = true ∧ ask all had mayDrop say =
              { own := alone.libs, tests := without both.libs alone.libs
                compiles := true, runs := alone.runs ++ both.runs }) ∨
           ((both.content = false ∨ mayDrop = false) ∧ ask all had mayDrop say =
              { own := alone.libs ++ without had.1 alone.libs
                tests := without (without both.libs alone.libs ++ without had.2 (without both.libs alone.libs))
                  (alone.libs ++ without had.1 alone.libs)
                compiles := both.content, runs := alone.runs ++ both.runs })))) := by
  refine ⟨climb all say false [], climbed .., ?_⟩
  cases hc : (climb all say false []).content
  · refine .inl ⟨rfl, ?_⟩
    have self : ∀ ls : List String, without ls ls = [] := by simp [without]
    have none : ∀ ls : List String, without ls [] = ls := by simp [without]
    simp [ask, hc, self, none]
  · refine .inr ⟨rfl, climb all say true (climb all say false []).libs, climbed .., ?_⟩
    cases hb : (climb all say true (climb all say false []).libs).content <;> cases mayDrop <;> simp [ask, hc, hb]

theorem Missed.more {say : Compiler} {runs rest : List Run} {tests : Bool} {l : String}
    (h : Missed say runs tests l) (hs : ∀ r ∈ runs, r ∈ rest) : Missed say rest tests l :=
  let ⟨r, hr, h⟩ := h
  ⟨r, hs r hr, h⟩

/-- What the crate got was missed by a run of it. -/
theorem Climbed.own {all : List String} {say : Compiler} {e : End} (h : Climbed all say false [] e) :
    ∀ l ∈ e.libs, l ∈ all ∧ Missed say e.runs false l := by
  obtain ⟨more, he, hm⟩ := h.grown
  intro l hl
  rw [he, List.nil_append] at hl
  exact (hm l hl).2

/-- What the tests got beside the crate was missed by a run with them. -/
theorem Climbed.beside {all libs : List String} {say : Compiler} {e : End} (h : Climbed all say true libs e) :
    ∀ l ∈ without e.libs libs, l ∈ all ∧ Missed say e.runs true l := by
  obtain ⟨more, he, hm⟩ := h.grown
  intro l hl
  have hl := mem_without.mp hl
  rw [he] at hl
  rcases List.mem_append.mp hl.1 with hc | hc
  · exact absurd hc hl.2
  · exact (hm l hc).2

/-- What the crate and its tests got is what the last run was given. -/
theorem Climbed.together {all libs : List String} {say : Compiler} {tests : Bool} {e : End}
    (h : Climbed all say tests libs e) : libs ++ without e.libs libs = e.libs := by
  obtain ⟨more, he, hm⟩ := h.grown
  rw [he, without, List.filter_append]
  have none : libs.filter (fun l => !libs.contains l) = [] := by simp
  have whole : more.filter (fun l => !libs.contains l) = more := by
    rw [List.filter_eq_self]
    intro l hl
    simpa using (hm l hl).1
  rw [none, whole, List.nil_append]

theorem left_le (all libs : List String) : (left all libs).length ≤ all.length := List.length_filter_le ..

@[lungo_claim "lungo.law" subject ask spec EndsInTime]
theorem ends_in_time : EndsInTime ask := by
  intro all had mayDrop say
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  have start := left_le all []
  have ca := ha.counted
  have noneA : alone.runs.filter (fun r => r.tests) = [] := by
    simpa using ha.flagged
  have allA := List.length_filter_le (fun r : Run => !r.tests) alone.runs
  rcases h with ⟨_, e⟩ | ⟨_, both, hb, ⟨_, _, e⟩ | ⟨_, e⟩⟩
  · rw [e]
    simp only [noneA, List.length_nil]
    omega
  all_goals
    have cb := hb.counted
    have noneB : both.runs.filter (fun r => !r.tests) = [] := by
      simpa using hb.flagged
    have allB := List.length_filter_le (fun r : Run => r.tests) both.runs
    have middle := left_le all alone.libs
    rw [e]
    simp only [List.filter_append, noneA, noneB, List.length_append, List.length_nil]
    omega

@[lungo_claim "lungo.law" subject ask spec NothingUnasked]
theorem nothing_unasked : NothingUnasked ask := by
  intro all had mayDrop say
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  rcases h with ⟨_, e⟩ | ⟨_, both, hb, ⟨_, _, e⟩ | ⟨_, e⟩⟩ <;> rw [e] <;> constructor <;> intro l hl <;>
    simp only at hl ⊢
  · rcases List.mem_append.mp hl with hl | hl
    · exact .inl (ha.own l hl)
    · exact .inr (mem_without.mp hl).1
  · exact .inr (mem_without.mp hl).1
  · obtain ⟨h1, h2⟩ := ha.own l hl
    exact .inl ⟨h1, h2.more fun r hr => List.mem_append_left _ hr⟩
  · obtain ⟨h1, h2⟩ := hb.beside l hl
    exact .inl ⟨h1, h2.more fun r hr => List.mem_append_right _ hr⟩
  · rcases List.mem_append.mp hl with hl | hl
    · obtain ⟨h1, h2⟩ := ha.own l hl
      exact .inl ⟨h1, h2.more fun r hr => List.mem_append_left _ hr⟩
    · exact .inr (mem_without.mp hl).1
  · rcases List.mem_append.mp (mem_without.mp hl).1 with hl | hl
    · obtain ⟨h1, h2⟩ := hb.beside l hl
      exact .inl ⟨h1, h2.more fun r hr => List.mem_append_right _ hr⟩
    · exact .inr (mem_without.mp hl).1

@[lungo_claim "lungo.law" subject ask spec ExactlyWhatIsNeeded]
theorem exactly_what_is_needed : ExactlyWhatIsNeeded ask := by
  intro all had say hc
  obtain ⟨alone, ha, h⟩ := asked all had true say
  rcases h with ⟨_, e⟩ | ⟨hac, both, hb, ⟨hbc, _, e⟩ | ⟨hn, e⟩⟩
  · rw [e] at hc; cases hc
  · rw [e]
    refine ⟨fun l hl => ?_, fun l hl => ?_, ha.content hac, ?_⟩
    · exact (ha.own l hl).2.more fun r hr => List.mem_append_left _ hr
    · exact (hb.beside l hl).2.more fun r hr => List.mem_append_right _ hr
    · show say (alone.libs ++ without both.libs alone.libs) true = .compiles
      rw [hb.together]
      exact hb.content hbc
  · rw [e] at hc
    simp only at hc
    simp [hc] at hn

@[lungo_claim "lungo.law" subject ask spec NoneInBoth]
theorem none_in_both : NoneInBoth ask := by
  intro all had mayDrop say l hl ht
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  rcases h with ⟨_, e⟩ | ⟨_, both, hb, ⟨_, _, e⟩ | ⟨_, e⟩⟩ <;> rw [e] at hl ht <;>
    exact (mem_without.mp ht).2 hl

@[lungo_claim "lungo.law" subject ask spec NothingLost]
theorem nothing_lost : NothingLost ask := by
  intro all had mayDrop say hn
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  have own : ∀ l ∈ had.1, l ∈ alone.libs ++ without had.1 alone.libs := fun l hl => by
    by_cases hc : l ∈ alone.libs
    · exact List.mem_append_left _ hc
    · exact List.mem_append_right _ (mem_without.mpr ⟨hl, hc⟩)
  rcases h with ⟨_, e⟩ | ⟨_, both, hb, ⟨_, hd, e⟩ | ⟨_, e⟩⟩ <;> rw [e] at hn ⊢
  · refine ⟨own, fun l hl => ?_⟩
    by_cases hc : l ∈ alone.libs ++ without had.1 alone.libs
    · exact .inl hc
    · exact .inr (mem_without.mpr ⟨hl, hc⟩)
  · simp [hd] at hn
  · refine ⟨own, fun l hl => ?_⟩
    by_cases hc : l ∈ alone.libs ++ without had.1 alone.libs
    · exact .inl hc
    · refine .inr (mem_without.mpr ⟨?_, hc⟩)
      by_cases ht : l ∈ without both.libs alone.libs
      · exact List.mem_append_left _ ht
      · exact List.mem_append_right _ (mem_without.mpr ⟨hl, ht⟩)

@[lungo_claim "lungo.law" subject ask spec WhatWasGivenStays]
theorem what_was_given_stays : WhatWasGivenStays ask := by
  intro all had mayDrop say r hr l hl
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  rcases h with ⟨_, e⟩ | ⟨_, both, hb, ⟨_, _, e⟩ | ⟨_, e⟩⟩ <;> rw [e] at hr ⊢ <;> simp only at hr ⊢
  · exact .inl (List.mem_append_left _ (ha.within r hr l hl))
  · rcases List.mem_append.mp hr with hr | hr
    · exact .inl (ha.within r hr l hl)
    · by_cases hc : l ∈ alone.libs
      · exact .inl hc
      · exact .inr ⟨hb.flagged r hr, mem_without.mpr ⟨hb.within r hr l hl, hc⟩⟩
  · rcases List.mem_append.mp hr with hr | hr
    · exact .inl (List.mem_append_left _ (ha.within r hr l hl))
    · by_cases hc : l ∈ alone.libs ++ without had.1 alone.libs
      · exact .inl hc
      · refine .inr ⟨hb.flagged r hr, mem_without.mpr ⟨List.mem_append_left _ ?_, hc⟩⟩
        exact mem_without.mpr ⟨hb.within r hr l hl, fun ho => hc (List.mem_append_left _ ho)⟩

/-- A climb was content exactly where one of its runs was. -/
theorem Climbed.content_iff {all libs : List String} {say : Compiler} {tests : Bool} {e : End}
    (h : Climbed all say tests libs e) : e.content = true ↔ ∃ r ∈ e.runs, say r.libs tests = .compiles := by
  refine ⟨fun hc => ?_, h.only⟩
  obtain ⟨r, hr, hs⟩ := h.last
  exact ⟨r, hr, by rw [hs]; exact h.content hc⟩

@[lungo_claim "lungo.law" subject ask spec ContentAsItWas]
theorem content_as_it_was : ContentAsItWas ask := by
  intro all had mayDrop say
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  have apart : ∀ r ∈ alone.runs, r.tests ≠ true := fun r hr => by simp [ha.flagged r hr]
  rcases h with ⟨_, e⟩ | ⟨_, both, hb, ⟨hbc, _, e⟩ | ⟨_, e⟩⟩ <;> rw [e] <;> simp only
  · constructor
    · intro hc; cases hc
    · rintro ⟨r, hr, ht, _⟩
      exact absurd ht (apart r hr)
  all_goals
    constructor
    · intro hc
      obtain ⟨r, hr, hs⟩ := hb.content_iff.mp (by first | exact hbc | exact hc)
      exact ⟨r, List.mem_append_right _ hr, hb.flagged r hr, hs⟩
    · rintro ⟨r, hr, ht, hs⟩
      rcases List.mem_append.mp hr with hr | hr
      · exact absurd ht (apart r hr)
      · first | exact hb.content_iff.mpr ⟨r, hr, hs⟩ | trivial

@[lungo_claim "lungo.law" subject ask spec TestsAfterTheCrate]
theorem tests_after_the_crate : TestsAfterTheCrate ask := by
  intro all had mayDrop say
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  rcases h with ⟨hac, e⟩ | ⟨hac, both, hb, ⟨_, _, e⟩ | ⟨_, e⟩⟩ <;> rw [e] <;> simp only
  · constructor
    · rintro ⟨r, hr, ht⟩
      simp [ha.flagged r hr] at ht
    · rintro ⟨r, hr, _, hs⟩
      rw [ha.only ⟨r, hr, hs⟩] at hac
      cases hac
  all_goals
    constructor
    · intro _
      obtain ⟨r, hr, hs⟩ := ha.content_iff.mp hac
      exact ⟨r, List.mem_append_left _ hr, ha.flagged r hr, hs⟩
    · intro _
      obtain ⟨r, hr, _⟩ := hb.last
      exact ⟨r, List.mem_append_right _ hr, hb.flagged r hr⟩

@[lungo_claim "lungo.law" subject ask spec GivesUpOnlyAtTheEnd]
theorem gives_up_only_at_the_end : GivesUpOnlyAtTheEnd ask := by
  intro all had mayDrop say hc
  obtain ⟨alone, ha, h⟩ := asked all had mayDrop say
  rcases h with ⟨hac, e⟩ | ⟨_, both, hb, ⟨_, _, e⟩ | ⟨_, e⟩⟩ <;> rw [e] at hc ⊢ <;> simp only at hc ⊢
  · obtain ⟨r, hr, hs⟩ := ha.ended hac
    exact ⟨r, hr, by rw [ha.flagged r hr]; exact hs⟩
  · cases hc
  · obtain ⟨r, hr, hs⟩ := hb.ended hc
    exact ⟨r, List.mem_append_right _ hr, by rw [hb.flagged r hr]; exact hs⟩

@[lungo_claim "lungo.law" subject ask spec StdAloneIsEnough]
theorem std_alone_is_enough : StdAloneIsEnough ask := by
  intro all had mayDrop say h
  have alone : climb all say false [] = { libs := [], content := true, runs := [{ libs := [], tests := false }] } := by
    unfold climb; rw [h]
  have none : ∀ ls : List String, without ls [] = ls := by simp [without]
  have empty : ∀ ls : List String, without [] ls = [] := by simp [without]
  refine ⟨?_, ?_, fun ht => ?_⟩
  · cases hc : (climb all say true []).content <;> cases mayDrop <;> simp [ask, alone, hc, none]
  · intro hc hd
    subst hd
    cases hb : (climb all say true []).content
    · simp [ask, alone, hb] at hc
    · simp [ask, alone, hb]
  · have both : climb all say true [] = { libs := [], content := true, runs := [{ libs := [], tests := true }] } := by
      unfold climb; rw [ht]
    cases mayDrop
    · refine ⟨by simp [ask, alone, both], fun l hl => ?_, by simp⟩
      simp only [ask, alone, both, none] at hl
      simpa [none] using (mem_without.mp hl).1
    · simp [ask, alone, both, empty]

/-- The type of `verdict`. -/
abbrev Settler := List Said → List String → Verdict

/-- What keeps rack from writing its own file, once the author named `leftOut`. -/
def Unsettled (leftOut : List String) (s : Said) : Prop :=
  s.fate = .key ∨ s.fate = .refused ∨ (s.fate = .named ∧ s.name ∉ leftOut)

/-- Where rack goes on, everything that is said is taken over, told, named by the author,
or nobody's concern. -/
@[lungo_spec "lungo.state"]
def NothingDroppedWithoutAWord (d : Settler) : Prop :=
  ∀ said leftOut notes, d said leftOut = .go notes → ∀ s ∈ said,
    s.fate = .taken ∨ s.fate = .silent ∨ (s.fate = .note ∧ s.name ∈ notes) ∨
      (s.fate = .named ∧ s.name ∈ leftOut)

/-- What is told is exactly what is to be told, each once, in the file's order. -/
@[lungo_spec "lungo.state"]
def TellsTheNotes (d : Settler) : Prop :=
  ∀ said leftOut notes, d said leftOut = .go notes →
    notes.Nodup ∧ notes.Sublist (said.map Said.name) ∧
    ∀ n, n ∈ notes ↔ ∃ s ∈ said, s.name = n ∧ s.fate = .note

/-- A refusal names exactly what is not settled, in the file's order, and exactly what the
author named and the file does not say, in the author's, each once. -/
@[lungo_spec "lungo.state"]
def RefusalNamesWhatIsUnsettled (d : Settler) : Prop :=
  ∀ said leftOut unsettled unknown, d said leftOut = .refuse unsettled unknown →
    (unsettled ≠ [] ∨ unknown ≠ []) ∧
    unsettled.Nodup ∧ unsettled.Sublist (said.map Said.name) ∧
    (∀ n, n ∈ unsettled ↔ ∃ s ∈ said, s.name = n ∧ Unsettled leftOut s) ∧
    unknown.Nodup ∧ unknown.Sublist leftOut ∧
    (∀ n, n ∈ unknown ↔ n ∈ leftOut ∧ n ∉ said.map Said.name)

/-- rack goes on exactly where everything is settled and everything named is said. -/
@[lungo_spec "lungo.state"]
def GoesOnWhereAllIsSettled (d : Settler) : Prop :=
  ∀ said leftOut, (∃ notes, d said leftOut = .go notes) ↔
    (∀ s ∈ said, ¬Unsettled leftOut s) ∧ ∀ n ∈ leftOut, n ∈ said.map Said.name

/-- Once everything is named that may be, only what needs a key and what is refused is
left. -/
@[lungo_spec "lungo.state"]
def NamingLeavesKeysAndRefused (d : Settler) : Prop :=
  ∀ said leftOut unsettled unknown, (∀ s ∈ said, s.fate = .named → s.name ∈ leftOut) →
    d said leftOut = .refuse unsettled unknown →
    ∀ n ∈ unsettled, ∃ s ∈ said, s.name = n ∧ (s.fate = .key ∨ s.fate = .refused)

/-- A name that the file does not say is refused, whatever else is so. -/
@[lungo_spec "lungo.state"]
def MisspeltIsRefused (d : Settler) : Prop :=
  ∀ said leftOut, ∀ n ∈ leftOut, n ∉ said.map Said.name →
    ∃ unsettled unknown, d said leftOut = .refuse unsettled unknown ∧ n ∈ unknown

theorem mem_once {ns : List String} {n : String} : n ∈ once ns ↔ n ∈ ns := by
  induction ns with
  | nil => simp [once]
  | cons m ns ih =>
    simp only [once, List.mem_cons, List.mem_filter, ih, decide_eq_true_eq]
    constructor
    · rintro (h | h)
      · exact .inl h
      · exact .inr h.1
    · intro h
      by_cases e : n = m
      · exact .inl e
      · exact .inr ⟨h.resolve_left e, e⟩

theorem once_nodup (ns : List String) : (once ns).Nodup := by
  induction ns with
  | nil => simp [once]
  | cons m ns ih =>
    rw [once, List.nodup_cons]
    exact ⟨by simp, ih.filter _⟩

theorem once_sublist (ns : List String) : (once ns).Sublist ns := by
  induction ns with
  | nil => simp [once]
  | cons m ns ih => exact (List.filter_sublist.trans ih).cons_cons m

theorem once_nil {ns : List String} : once ns = [] ↔ ns = [] := by
  cases ns <;> simp [once]

theorem open_iff {s : Said} {leftOut : List String} : s.open leftOut = true ↔ Unsettled leftOut s := by
  cases s with
  | mk name fate => cases fate <;> simp [Said.open, Unsettled]

/-- The names of some of what is said, each once. -/
theorem mem_named {said : List Said} {p : Said → Bool} {n : String} :
    n ∈ once ((said.filter p).map Said.name) ↔ ∃ s ∈ said, s.name = n ∧ p s = true := by
  simp only [mem_once, List.mem_map, List.mem_filter]
  constructor
  · rintro ⟨s, ⟨hs, hp⟩, rfl⟩; exact ⟨s, hs, rfl, hp⟩
  · rintro ⟨s, hs, rfl, hp⟩; exact ⟨s, ⟨hs, hp⟩, rfl⟩

theorem named_sublist (said : List Said) (p : Said → Bool) :
    (once ((said.filter p).map Said.name)).Sublist (said.map Said.name) :=
  (once_sublist _).trans (List.filter_sublist.map _)

/-- Everything is settled, and everything named is said. -/
def Settled (said : List Said) (leftOut : List String) : Prop :=
  (∀ s ∈ said, ¬Unsettled leftOut s) ∧ ∀ n ∈ leftOut, n ∈ said.map Said.name

theorem settled_iff {said : List Said} {leftOut : List String} :
    (once ((said.filter (fun s => s.open leftOut)).map Said.name) = [] ∧
      once (leftOut.filter (fun n => !(said.map Said.name).contains n)) = []) ↔ Settled said leftOut := by
  simp only [once_nil, List.map_eq_nil_iff, List.filter_eq_nil_iff, open_iff, Settled]
  refine and_congr Iff.rfl (forall_congr' fun n => forall_congr' fun _ => ?_)
  simp

/-- What `verdict` gives, spelled out. -/
theorem verdict_cases (said : List Said) (leftOut : List String) :
    (Settled said leftOut ∧ verdict said leftOut = .go (once ((said.filter (fun s => s.fate = .note)).map Said.name))) ∨
    (¬Settled said leftOut ∧ verdict said leftOut =
      .refuse (once ((said.filter (fun s => s.open leftOut)).map Said.name))
        (once (leftOut.filter (fun n => !(said.map Said.name).contains n)))) := by
  by_cases h : Settled said leftOut
  · exact .inl ⟨h, ite_eq_left (settled_iff.mpr h)⟩
  · exact .inr ⟨h, ite_eq_right (fun c => h (settled_iff.mp c))⟩

@[lungo_claim "lungo.law" subject verdict spec TellsTheNotes]
theorem tells_the_notes : TellsTheNotes verdict := by
  intro said leftOut notes h
  rcases verdict_cases said leftOut with ⟨_, e⟩ | ⟨_, e⟩ <;> rw [e] at h
  · cases h
    exact ⟨once_nodup _, named_sublist .., fun n => by simp only [mem_named, decide_eq_true_eq]⟩
  · cases h

@[lungo_claim "lungo.law" subject verdict spec NothingDroppedWithoutAWord]
theorem nothing_dropped_without_a_word : NothingDroppedWithoutAWord verdict := by
  intro said leftOut notes h s hs
  have told := (tells_the_notes said leftOut notes h).2.2 s.name
  rcases verdict_cases said leftOut with ⟨settled, _⟩ | ⟨_, e⟩
  · have hu := settled.1 s hs
    cases hf : s.fate with
    | taken => exact .inl rfl
    | silent => exact .inr (.inl rfl)
    | note => exact .inr (.inr (.inl ⟨rfl, told.mpr ⟨s, hs, rfl, hf⟩⟩))
    | named => exact .inr (.inr (.inr ⟨rfl, Classical.byContradiction fun hn => hu (.inr (.inr ⟨hf, hn⟩))⟩))
    | key => exact absurd (.inl hf) hu
    | refused => exact absurd (.inr (.inl hf)) hu
  · rw [e] at h; cases h

@[lungo_claim "lungo.law" subject verdict spec RefusalNamesWhatIsUnsettled]
theorem refusal_names_what_is_unsettled : RefusalNamesWhatIsUnsettled verdict := by
  intro said leftOut unsettled unknown h
  rcases verdict_cases said leftOut with ⟨_, e⟩ | ⟨ns, e⟩ <;> rw [e] at h
  · cases h
  · cases h
    refine ⟨?_, once_nodup _, named_sublist .., fun n => by simp only [mem_named, open_iff],
      once_nodup _, (once_sublist _).trans List.filter_sublist, fun n => by simp [mem_once]⟩
    exact Classical.or_iff_not_imp_left.mpr fun hu hk => ns (settled_iff.mp ⟨Classical.not_not.mp hu, hk⟩)

@[lungo_claim "lungo.law" subject verdict spec GoesOnWhereAllIsSettled]
theorem goes_on_where_all_is_settled : GoesOnWhereAllIsSettled verdict := by
  intro said leftOut
  rcases verdict_cases said leftOut with ⟨h, e⟩ | ⟨h, e⟩ <;> rw [e]
  · exact ⟨fun _ => h, fun _ => ⟨_, rfl⟩⟩
  · exact ⟨fun ⟨_, he⟩ => (by cases he), fun hs => absurd hs h⟩

@[lungo_claim "lungo.law" subject verdict spec NamingLeavesKeysAndRefused]
theorem naming_leaves_keys_and_refused : NamingLeavesKeysAndRefused verdict := by
  intro said leftOut unsettled unknown named h n hn
  obtain ⟨s, hs, he, hu⟩ := ((refusal_names_what_is_unsettled said leftOut unsettled unknown h).2.2.2.1 n).mp hn
  rcases hu with hu | hu | ⟨hf, hl⟩
  · exact ⟨s, hs, he, .inl hu⟩
  · exact ⟨s, hs, he, .inr hu⟩
  · exact absurd (named s hs hf) hl

@[lungo_claim "lungo.law" subject verdict spec MisspeltIsRefused]
theorem misspelt_is_refused : MisspeltIsRefused verdict := by
  intro said leftOut n hn hs
  rcases verdict_cases said leftOut with ⟨h, _⟩ | ⟨_, e⟩
  · exact absurd (h.2 n hn) hs
  · exact ⟨_, _, e, ((refusal_names_what_is_unsettled said leftOut _ _ e).2.2.2.2.2.2 n).mpr ⟨hn, hs⟩⟩

end Rack.BuildFile
