/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack check's decision guarantees, proved, and registered with lungo as
claims about `decidePart`, `decide`, `goesOn` and `say`.
-/
import Lungo
import RackFormal.Check

namespace Rack.Check

/-- The type of the decision about one part. -/
abbrev PartDecision := PartFacts → PartAction

/-- A part is used exactly when it is there, finished, for this check and
undamaged: one that a killed check left unfinished is never used, and a good
one is never made again. -/
@[lungo_spec "lungo.state"]
def UsedExactlyWhenWhole (d : PartDecision) : Prop :=
  ∀ f, d f = .use ↔ (f.present = true ∧ f.sealed = true ∧ f.fits = true ∧ f.intact = true)

/-- What is there and cannot be used is replaced with a reason to say, and
only then: a first check has nothing to explain. -/
@[lungo_spec "lungo.state"]
def ReplacedWithAReason (d : PartDecision) : Prop :=
  ∀ f, (∃ why, d f = .remake why) ↔
    (f.present = true ∧ ¬(f.sealed = true ∧ f.fits = true ∧ f.intact = true))

@[lungo_claim "lungo.law" subject decidePart spec UsedExactlyWhenWhole]
theorem decidePart_used_exactly_when_whole : UsedExactlyWhenWhole decidePart := by
  intro f
  obtain ⟨p, s, m, i⟩ := f
  cases p <;> cases s <;> cases m <;> cases i <;> simp [decidePart]

@[lungo_claim "lungo.law" subject decidePart spec ReplacedWithAReason]
theorem decidePart_replaced_with_a_reason : ReplacedWithAReason decidePart := by
  intro f
  obtain ⟨p, s, m, i⟩ := f
  cases p <;> cases s <;> cases m <;> cases i <;> simp [decidePart]

/-- A part is there, finished, for this check and undamaged. -/
def UsableFacts (f : PartFacts) : Prop :=
  f.present = true ∧ f.sealed = true ∧ f.fits = true ∧ f.intact = true

/-- The type of the decision about the four parts. -/
abbrev Decision := Facts → Plan

/-- A check's trial reads no part but a whole one that fits, or one it made. -/
@[lungo_spec "lungo.state"]
def ReadsOnlyWholeParts (d : Decision) : Prop :=
  ∀ f, ((d f).shared = .use → UsableFacts f.shared) ∧
    ((d f).project = .use → UsableFacts f.project) ∧
    ((d f).tests = .use → UsableFacts f.tests) ∧
    ((d f).shipped = .use → UsableFacts f.shipped)

/-- What is wrong with a project's own parts never remakes the part that
every project shares. -/
@[lungo_spec "lungo.state"]
def ProjectsLeaveTheSharedPart (d : Decision) : Prop :=
  ∀ f g, f.shared = g.shared → (d f).shared = (d g).shared

@[lungo_claim "lungo.law" subject decide spec ReadsOnlyWholeParts]
theorem decide_reads_only_whole_parts : ReadsOnlyWholeParts decide := by
  intro f
  exact ⟨(decidePart_used_exactly_when_whole f.shared).mp,
    (decidePart_used_exactly_when_whole f.project).mp,
    (decidePart_used_exactly_when_whole f.tests).mp,
    (decidePart_used_exactly_when_whole f.shipped).mp⟩

@[lungo_claim "lungo.law" subject decide spec ProjectsLeaveTheSharedPart]
theorem decide_projects_leave_the_shared_part : ProjectsLeaveTheSharedPart decide := by
  intro f g h
  simp [decide, h]

/-- The type of what a check says of its trials' answers. -/
abbrev Saying := Answer → Answer → Said

/-- A check says that no goal is open only when the crate as it ships passed
its trial and its tests passed theirs or have nothing to prove; or, of a name
that only the tests have, when the tests passed. -/
@[lungo_spec "lungo.state"]
def NoOpenGoalsOnlyWhenBothWereChecked (s : Saying) : Prop :=
  ∀ tests shipped, s tests shipped = .noOpenGoals ↔
    (shipped = .passed ∧ (tests = .passed ∨ tests = .noTests ∨ tests = .noName)) ∨
    (shipped = .noName ∧ tests = .passed)

/-- An answer that rack does not know, or a trial of the shipped crate that is
missing where one should have followed, is never taken for a pass or for a
fault of the crate. -/
@[lungo_spec "lungo.state"]
def UnknownAnswersAreNotTaken (s : Saying) : Prop :=
  (∀ shipped, s .unclear shipped = .cannotTell) ∧
    ∀ tests, goesOn tests = true →
      s tests .unclear = .cannotTell ∧ s tests .notRun = .cannotTell ∧ s tests .noTests = .cannotTell

/-- Where no trial follows the one with the tests, the shipped crate's answer
changes nothing, and what is said is no pass. -/
@[lungo_spec "lungo.state"]
def StoppingLosesNothing (g : Answer → Bool) : Prop :=
  ∀ tests, g tests = false → ∀ a b, say tests a = say tests b ∧ say tests a ≠ .noOpenGoals

@[lungo_claim "lungo.law" subject say spec NoOpenGoalsOnlyWhenBothWereChecked]
theorem say_no_open_goals_only_when_both_were_checked : NoOpenGoalsOnlyWhenBothWereChecked say := by
  intro t s
  cases t <;> cases s <;> simp [say]

@[lungo_claim "lungo.law" subject say spec UnknownAnswersAreNotTaken]
theorem say_unknown_answers_are_not_taken : UnknownAnswersAreNotTaken say := by
  refine ⟨fun s => by cases s <;> simp [say], fun t h => ?_⟩
  cases t <;> simp [say, goesOn] at h ⊢

@[lungo_claim "lungo.law" subject goesOn spec StoppingLosesNothing]
theorem goesOn_stopping_loses_nothing : StoppingLosesNothing goesOn := by
  intro t h a b
  cases t <;> simp [say, goesOn] at h ⊢

end Rack.Check
