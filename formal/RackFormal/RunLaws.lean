/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decision to start a program that is built already guarantees, proved,
and registered with lungo as claims about `decide`.
-/
import Lungo
import RackFormal.Run

namespace Rack.Run

/-- The type of the decision. -/
abbrev Decision := Facts → Action

/-- A program is started as built only when there is a record of its build,
every input is the one it was built from, what it took on another's word is
still taken, and it is as it was built. -/
@[lungo_spec "lungo.state"]
def StartsOnlyWhatIsTheSame (d : Decision) : Prop :=
  ∀ f, d f = .start →
    f.recorded = true ∧ f.rack = true ∧ f.toolchain = true ∧ f.options = true ∧
    f.lock = true ∧ f.files = true ∧ f.imported = true ∧ f.intact = true

/-- And then it always is: nothing is built twice from the same. -/
@[lungo_spec "lungo.state"]
def StartsWhatIsTheSame (d : Decision) : Prop :=
  d ⟨true, true, true, true, true, true, true, true⟩ = .start

/-- What a reason says is so. -/
def Why.holds (f : Facts) : Why → Prop
  | .noBuild => f.recorded = false
  | .otherRack => f.rack = false
  | .otherToolchain => f.toolchain = false
  | .otherOptions => f.options = false
  | .otherLock => f.lock = false
  | .otherFiles => f.files = false
  | .importedGone => f.imported = false
  | .changed => f.intact = false

/-- The reason that rack gives for a build is true. -/
@[lungo_spec "lungo.state"]
def SaysWhy (d : Decision) : Prop :=
  ∀ f why, d f = .build why → why.holds f

/-- Of a build with no record nothing else is said, since nothing else is known. -/
@[lungo_spec "lungo.state"]
def NoRecordFirst (d : Decision) : Prop :=
  ∀ f, f.recorded = false → d f = .build .noBuild

@[lungo_claim "lungo.law" subject decide spec StartsOnlyWhatIsTheSame]
theorem decide_starts_only_what_is_the_same : StartsOnlyWhatIsTheSame decide := by
  intro ⟨a, b, c, d, e, f, g, i⟩ h
  cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> cases f <;> cases g <;> cases i <;>
    first | (exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩) | cases h

@[lungo_claim "lungo.law" subject decide spec StartsWhatIsTheSame]
theorem decide_starts_what_is_the_same : StartsWhatIsTheSame decide := rfl

@[lungo_claim "lungo.law" subject decide spec SaysWhy]
theorem decide_says_why : SaysWhy decide := by
  intro ⟨a, b, c, d, e, f, g, i⟩ why h
  cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> cases f <;> cases g <;> cases i <;>
    cases h <;> rfl

@[lungo_claim "lungo.law" subject decide spec NoRecordFirst]
theorem decide_no_record_first : NoRecordFirst decide := by
  intro f h
  simp [decide, h]

end Rack.Run
