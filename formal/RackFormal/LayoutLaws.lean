/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of a program of several programs and files, proved, and
registered with lungo as claims about `decide` and `stands`.
-/
import Lungo
import RackFormal.Layout

namespace Rack.Layout

open Rack.Project (Version)

/-- Neither of two paths is the other or lies inside it. -/
def Apart (a b : Path) : Prop := ¬ a <+: b ∧ ¬ b <+: a

/-- Where an entry is from is known. -/
def Known (p : Project) (e : Entry) : Prop :=
  match e.source with
  | .program n => n = p.name ∨ n ∈ p.programs
  | .download n => n ∈ p.downloads
  | .script | .own => True

/-- A file is the executable of the program `n`. -/
def Placed (p : Project) (n : String) : Prop := ∃ e ∈ p.files, e.source = .program n

/-- What makes a folder that can be installed. -/
structure Sound (p : Project) : Prop where
  command : ∃ e ∈ p.files, e.path = [p.name]
  apart : p.files.Pairwise (fun e f => Apart e.path f.path)
  known : ∀ e ∈ p.files, Known p e
  whole : ∀ n, n = p.name ∨ n ∈ p.programs → Placed p n

/-- What a reason says of the project. -/
def Why.Says (p : Project) : Why → Prop
  | .noCommand => ∀ e ∈ p.files, e.path ≠ [p.name]
  | .inside outer inner => outer <+: inner ∧ (∃ e ∈ p.files, e.path = outer) ∧ ∃ e ∈ p.files, e.path = inner
  | .unknownProgram n => n ≠ p.name ∧ n ∉ p.programs ∧ Placed p n
  | .unknownDownload n => n ∉ p.downloads ∧ ∃ e ∈ p.files, e.source = .download n
  | .unplaced n => (n = p.name ∨ n ∈ p.programs) ∧ ¬ Placed p n

theorem meets_none {e : Entry} {es : List Entry} : meets e es = none ↔ ∀ f ∈ es, Apart e.path f.path := by
  induction es with
  | nil => simp [meets]
  | cons f rest ih =>
    simp only [meets, List.isPrefixOf_iff_prefix, List.mem_cons, forall_eq_or_imp]
    split
    · simp_all [Apart]
    · split
      · simp_all [Apart]
      · rename_i h k
        rw [ih]
        simp [Apart, h, k]

theorem meets_some {e : Entry} {es : List Entry} {a b : Path} (h : meets e es = some (a, b)) :
    a <+: b ∧ ∃ f ∈ es, (a = e.path ∧ b = f.path) ∨ (a = f.path ∧ b = e.path) := by
  induction es with
  | nil => simp [meets] at h
  | cons f rest ih =>
    simp only [meets, List.isPrefixOf_iff_prefix] at h
    split at h
    · rename_i k
      cases h
      exact ⟨k, f, by simp, .inl ⟨rfl, rfl⟩⟩
    · split at h
      · rename_i k
        cases h
        exact ⟨k, f, by simp, .inr ⟨rfl, rfl⟩⟩
      · obtain ⟨p, g, m, q⟩ := ih h
        exact ⟨p, g, List.mem_cons_of_mem _ m, q⟩

theorem clash_none {es : List Entry} : clash es = none ↔ es.Pairwise (fun e f => Apart e.path f.path) := by
  induction es with
  | nil => simp [clash]
  | cons e rest ih =>
    rw [List.pairwise_cons, ← ih, ← meets_none]
    simp only [clash]
    split <;> simp_all

theorem clash_some {es : List Entry} {a b : Path} (h : clash es = some (a, b)) :
    a <+: b ∧ (∃ e ∈ es, e.path = a) ∧ ∃ e ∈ es, e.path = b := by
  induction es with
  | nil => simp [clash] at h
  | cons e rest ih =>
    simp only [clash] at h
    split at h
    · rename_i c hc
      cases h
      obtain ⟨p, f, m, q⟩ := meets_some hc
      refine ⟨p, ?_⟩
      rcases q with ⟨rfl, rfl⟩ | ⟨rfl, rfl⟩
      · exact ⟨⟨e, by simp, rfl⟩, f, List.mem_cons_of_mem _ m, rfl⟩
      · exact ⟨⟨f, List.mem_cons_of_mem _ m, rfl⟩, e, by simp, rfl⟩
    · obtain ⟨p, ⟨f, m, q⟩, g, n, r⟩ := ih h
      exact ⟨p, ⟨f, List.mem_cons_of_mem _ m, q⟩, g, List.mem_cons_of_mem _ n, r⟩

theorem unknown_none {p : Project} {e : Entry} : unknown p e = none ↔ Known p e := by
  unfold unknown Known all
  split <;> simp_all [Decidable.or_iff_not_imp_left]

theorem placed_iff {p : Project} {n : String} : placed p n = true ↔ Placed p n := by
  simp [placed, Placed]

theorem unknown_some {p : Project} {e : Entry} {why : Why} (m : e ∈ p.files) (h : unknown p e = some why) : why.Says p := by
  unfold unknown all at h
  split at h
  · rename_i n hn
    split at h
    · cases h
    · rename_i k
      cases h
      simp only [List.contains_eq_mem, List.mem_cons, decide_eq_true_eq, not_or] at k
      exact ⟨k.1, k.2, e, m, hn⟩
  · rename_i n hn
    split at h
    · cases h
    · rename_i k
      cases h
      simp only [List.contains_eq_mem, decide_eq_true_eq] at k
      exact ⟨k, e, m, hn⟩
  · cases h
  · cases h

/-- The type of `decide`. -/
abbrev Decider := Project → Verdict

/-- A folder is laid out exactly when it has the command, no path of it lies in
another, each file is from somewhere that is known, and each program is there. -/
@[lungo_spec "lungo.state"]
def LaysOutJustWhatIsSound (d : Decider) : Prop := ∀ p, d p = .laid ↔ Sound p

/-- What a refusal says is so. -/
@[lungo_spec "lungo.state"]
def TheRefusalIsTrue (d : Decider) : Prop := ∀ p why, d p = .refused why → why.Says p

@[lungo_claim "lungo.law" subject decide spec TheRefusalIsTrue]
theorem the_refusal_is_true : TheRefusalIsTrue decide := by
  intro p why h
  unfold Rack.Layout.decide at h
  split at h
  · rename_i outer inner c
    cases h
    exact clash_some c
  · split at h
    · rename_i w hw
      cases h
      obtain ⟨e, m, u⟩ := List.exists_of_findSome?_eq_some hw
      exact unknown_some m u
    · split at h
      · rename_i k
        cases h
        simpa [Why.Says] using k
      · split at h
        · rename_i n hn
          cases h
          have m := List.mem_of_find?_eq_some hn
          have k := List.find?_some hn
          refine ⟨by simpa [all] using m, ?_⟩
          rw [← placed_iff]
          simpa using k
        · cases h

@[lungo_claim "lungo.law" subject decide spec LaysOutJustWhatIsSound]
theorem lays_out_just_what_is_sound : LaysOutJustWhatIsSound decide := by
  intro p
  constructor
  · intro h
    unfold Rack.Layout.decide at h
    split at h
    · cases h
    · rename_i c
      split at h
      · cases h
      · rename_i u
        split at h
        · cases h
        · rename_i k
          split at h
          · cases h
          · rename_i w
            refine ⟨by simpa using k, clash_none.mp c, ?_, ?_⟩
            · intro e m
              exact unknown_none.mp (List.findSome?_eq_none_iff.mp u e m)
            · intro n m
              have := List.find?_eq_none.mp w n (by simpa [all] using m)
              rw [← placed_iff]
              simpa using this
  · intro s
    cases h : Rack.Layout.decide p with
    | laid => rfl
    | refused why =>
      exfalso
      have t := the_refusal_is_true p why h
      cases why with
      | noCommand => obtain ⟨e, m, q⟩ := s.command; exact t e m q
      | inside outer inner =>
        have c : clash p.files = none := clash_none.mpr s.apart
        unfold Rack.Layout.decide at h
        rw [c] at h
        have u : p.files.findSome? (unknown p) = none :=
          List.findSome?_eq_none_iff.mpr (fun e m => unknown_none.mpr (s.known e m))
        simp only [u] at h
        split at h
        · cases h
        · split at h <;> cases h
      | unknownProgram n =>
        obtain ⟨a, b, e, m, q⟩ := t
        have := s.known e m
        simp only [Known, q] at this
        exact this.elim a b
      | unknownDownload n =>
        obtain ⟨a, e, m, q⟩ := t
        have := s.known e m
        simp only [Known, q] at this
        exact a this
      | unplaced n => exact t.2 (s.whole n t.1)

/-- The type of `stands`. -/
abbrev Stander := Version → Option Beside → Stands

/-- A program is taken exactly when it is one, at the very version, and runs by
itself. -/
@[lungo_spec "lungo.state"]
def TakesTheVeryProgram (s : Stander) : Prop :=
  ∀ asked b, s asked b = .fits ↔ b = some { isProgram := true, version := asked, several := false }

@[lungo_claim "lungo.law" subject stands spec TakesTheVeryProgram]
theorem takes_the_very_program : TakesTheVeryProgram stands := by
  intro asked b
  cases b with
  | none => simp [stands]
  | some b =>
    obtain ⟨i, v, s⟩ := b
    simp only [stands]
    cases i <;> cases s <;> by_cases h : v = asked <;> simp [h]

end Rack.Layout
