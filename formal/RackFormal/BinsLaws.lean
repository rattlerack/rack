/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

Laws of the programs of a package.
-/
import Lungo
import RackFormal.Bins

namespace Rack.Bins

private theorem fine {p : Package} {others : List String} {e : Entry} (h : wrong p others e = none) :
    (e.roots = 1 ∧ e.rootless = false) ∧ e.name ≠ p.name ∧ e.name ∉ others := by
  unfold wrong at h
  split at h
  · cases h
  · split at h
    · cases h
    · split at h
      · cases h
      · split at h
        · cases h
        · rename_i none two own taken
          exact ⟨⟨Classical.not_not.mp two, by simpa using (not_or.mp none).2⟩, own, by simpa using taken⟩

/-- What `programs` gives, spelled out. -/
private theorem given {p : Package} {others names : List String} (h : programs p others = .ok names) :
    (∀ e ∈ p.bins, wrong p others e = none) ∧
      ((p.main = true ∧ names = p.name :: p.bins.map Entry.name) ∨
        (p.main = false ∧ p.bins ≠ [] ∧ p.proves = false ∧ names = p.bins.map Entry.name)) := by
  unfold programs at h
  split at h
  · cases h
  · rename_i all
    refine ⟨fun e he => ?_, ?_⟩
    · simpa using (List.findSome?_eq_none_iff.mp all) e he
    · split at h
      · rename_i m
        exact .inl ⟨m, by cases h; rfl⟩
      · rename_i m
        split at h
        · cases h
        · rename_i some
          split at h
          · cases h
          · rename_i proves
            exact .inr ⟨by simpa using m, by simpa using some, by simpa using proves, by cases h; rfl⟩

/-- A package that is taken has a program. -/
@[lungo_spec "lungo.state"]
def HasOne (f : Package → List String → Except Refusal (List String)) : Prop :=
  ∀ (p : Package) (others names : List String), f p others = .ok names → names ≠ []

@[lungo_claim "lungo.law" subject programs spec HasOne]
theorem has_one : HasOne programs := by
  intro p others names h
  rcases (given h).2 with ⟨_, rfl⟩ | ⟨_, some, _, rfl⟩
  · simp
  · simpa using some

/-- Nothing in `src/bin` is passed over: each entry is a program. -/
@[lungo_spec "lungo.state"]
def NonePassedOver (f : Package → List String → Except Refusal (List String)) : Prop :=
  ∀ (p : Package) (others names : List String), f p others = .ok names → ∀ e ∈ p.bins, e.name ∈ names

@[lungo_claim "lungo.law" subject programs spec NonePassedOver]
theorem none_passed_over : NonePassedOver programs := by
  intro p others names h e he
  have there : e.name ∈ p.bins.map Entry.name := List.mem_map_of_mem he
  rcases (given h).2 with ⟨_, rfl⟩ | ⟨_, _, _, rfl⟩
  · exact List.mem_cons_of_mem _ there
  · exact there

/-- No program has two roots, or a folder beside it whose files are not its own. -/
@[lungo_spec "lungo.state"]
def NothingIsStray (f : Package → List String → Except Refusal (List String)) : Prop :=
  ∀ (p : Package) (others names : List String), f p others = .ok names → ∀ e ∈ p.bins, e.roots = 1 ∧ e.rootless = false

@[lungo_claim "lungo.law" subject programs spec NothingIsStray]
theorem nothing_is_stray : NothingIsStray programs := by
  intro p others names h e he
  exact (fine ((given h).1 e he)).1

/-- `src/main.rt` is a program, by the package's name, and there is none of that name without it. -/
@[lungo_spec "lungo.state"]
def OwnIffMain (f : Package → List String → Except Refusal (List String)) : Prop :=
  ∀ (p : Package) (others names : List String), f p others = .ok names → (p.name ∈ names ↔ p.main = true)

@[lungo_claim "lungo.law" subject programs spec OwnIffMain]
theorem own_iff_main : OwnIffMain programs := by
  intro p others names h
  have ⟨all, how⟩ := given h
  have other : p.name ∉ p.bins.map Entry.name := by
    intro there
    obtain ⟨e, he, same⟩ := List.mem_map.mp there
    exact (fine (all e he)).2.1 same
  rcases how with ⟨m, rfl⟩ | ⟨m, _, _, rfl⟩
  · simp [m]
  · simp [m, other]

/-- Specifications and proofs at the top are those of a program that is built. -/
@[lungo_spec "lungo.state"]
def ProofsHaveTheirProgram (f : Package → List String → Except Refusal (List String)) : Prop :=
  ∀ (p : Package) (others names : List String), f p others = .ok names → p.proves = true → p.name ∈ names

@[lungo_claim "lungo.law" subject programs spec ProofsHaveTheirProgram]
theorem proofs_have_their_program : ProofsHaveTheirProgram programs := by
  intro p others names h proves
  rcases (given h).2 with ⟨_, rfl⟩ | ⟨_, _, no, _⟩
  · simp
  · simp [proves] at no

/-- No two programs have one name, and none has that of another crate. -/
@[lungo_spec "lungo.state"]
def NamesApart (f : Package → List String → Except Refusal (List String)) : Prop :=
  ∀ (p : Package) (others names : List String), f p others = .ok names → (p.bins.map Entry.name).Nodup → p.name ∉ others →
    names.Nodup ∧ ∀ n ∈ names, n ∉ others

@[lungo_claim "lungo.law" subject programs spec NamesApart]
theorem names_apart : NamesApart programs := by
  intro p others names h once own
  have ⟨all, how⟩ := given h
  have apart : ∀ n ∈ p.bins.map Entry.name, n ≠ p.name ∧ n ∉ others := by
    intro n there
    obtain ⟨e, he, rfl⟩ := List.mem_map.mp there
    exact (fine (all e he)).2
  rcases how with ⟨_, rfl⟩ | ⟨_, _, _, rfl⟩
  · refine ⟨List.nodup_cons.mpr ⟨fun there => (apart _ there).1 rfl, once⟩, fun n hn => ?_⟩
    rcases List.mem_cons.mp hn with rfl | there
    · exact own
    · exact (apart n there).2
  · exact ⟨once, fun n hn => (apart n hn).2⟩

/-- A command is for programs of the package alone, and for each where it names none. -/
@[lungo_spec "lungo.state"]
def ChosenArePrograms (f : List String → Option String → Option (List String)) : Prop :=
  ∀ (names picked : List String) (asked : Option String), f names asked = some picked → (∀ n ∈ picked, n ∈ names) ∧ (asked = none → picked = names)

@[lungo_claim "lungo.law" subject chosen spec ChosenArePrograms]
theorem chosen_are_programs : ChosenArePrograms chosen := by
  intro names picked asked h
  unfold chosen at h
  split at h
  · cases h
    exact ⟨fun _ hn => hn, fun _ => rfl⟩
  · split at h
    · rename_i there
      cases h
      refine ⟨fun n hn => ?_, fun no => by cases no⟩
      have same : n = _ := List.mem_singleton.mp hn
      subst same
      simpa using there
    · cases h

/-- What is run is a program, and where none is named it is the only one. -/
@[lungo_spec "lungo.state"]
def StartedIsMeant (f : List String → Option String → Option String) : Prop :=
  ∀ (names : List String) (asked : Option String) (n : String), f names asked = some n →
    n ∈ names ∧ (asked = none → names = [n]) ∧ (∀ a, asked = some a → n = a)

@[lungo_claim "lungo.law" subject started spec StartedIsMeant]
theorem started_is_meant : StartedIsMeant started := by
  intro names asked n h
  unfold started at h
  split at h
  · rename_i name one
    cases h
    have ⟨there, all⟩ := chosen_are_programs _ _ _ one
    refine ⟨there _ (by simp), fun no => (all no).symm, fun a ha => ?_⟩
    subst ha
    unfold chosen at one
    split at one
    · rename_i no
      cases no
    · rename_i asked' is
      cases is
      split at one
      · cases one
        rfl
      · cases one
  · cases h

end Rack.Bins
