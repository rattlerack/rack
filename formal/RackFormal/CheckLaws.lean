/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack check's decision guarantees, proved, and registered with lungo as
claims about `decidePart` and `decide`.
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

/-- The type of the decision about the three parts. -/
abbrev Decision := Facts → Plan

/-- A check's trial reads no part but a whole one that fits, or one it made. -/
@[lungo_spec "lungo.state"]
def ReadsOnlyWholeParts (d : Decision) : Prop :=
  ∀ f, ((d f).shared = .use → UsableFacts f.shared) ∧
    ((d f).project = .use → UsableFacts f.project) ∧
    ((d f).cache = .use → UsableFacts f.cache)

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
    (decidePart_used_exactly_when_whole f.cache).mp⟩

@[lungo_claim "lungo.law" subject decide spec ProjectsLeaveTheSharedPart]
theorem decide_projects_leave_the_shared_part : ProjectsLeaveTheSharedPart decide := by
  intro f g h
  simp [decide, h]

end Rack.Check
