/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack fmt's decisions guarantee, proved, and registered with lungo as claims
about `decide` and `passes`.
-/
import Lungo
import RackFormal.Layout

namespace Rack.Layout

/-- The type of the decision about a file. -/
abbrev Decision := Facts → Action

/-- A file is written exactly when that was asked, the formatter gave another
text, and the file still holds what that text was made from: `--check` writes
nothing, and nobody's later edit is lost. -/
@[lungo_spec "lungo.state"]
def WrittenOnlyFromWhatItHolds (d : Decision) : Prop :=
  ∀ f, d f = .write ↔ (f.given = .other ∧ f.check = false ∧ f.asRead = true)

/-- A file that a formatter refused is always named as such. -/
@[lungo_spec "lungo.state"]
def RefusalsAreNamed (d : Decision) : Prop :=
  ∀ f, d f = .refuse ↔ f.given = .nothing

@[lungo_claim "lungo.law" subject decide spec WrittenOnlyFromWhatItHolds]
theorem written_only_from_what_it_holds : WrittenOnlyFromWhatItHolds decide := by
  intro ⟨given, check, asRead⟩
  cases given <;> cases check <;> cases asRead <;> simp [decide]

@[lungo_claim "lungo.law" subject decide spec RefusalsAreNamed]
theorem refusals_are_named : RefusalsAreNamed decide := by
  intro ⟨given, check, asRead⟩
  cases given <;> cases check <;> cases asRead <;> simp [decide]

/-- The command passes exactly when every file was laid out already or was
written: one that is named, for whatever reason, fails it. -/
@[lungo_spec "lungo.state"]
def PassesOnlyWhenAllAreLaidOut (p : List Action → Bool) : Prop :=
  ∀ actions, p actions = true ↔ ∀ a ∈ actions, a = .leave ∨ a = .write

@[lungo_claim "lungo.law" subject passes spec PassesOnlyWhenAllAreLaidOut]
theorem passes_only_when_all_are_laid_out : PassesOnlyWhenAllAreLaidOut passes := by
  intro actions
  simp only [passes, List.all_eq_true]
  constructor
  · intro h a m
    have := h a m
    cases a <;> simp_all [settled]
  · intro h a m
    rcases h a m with h | h <;> simp [h, settled]

end Rack.Layout
