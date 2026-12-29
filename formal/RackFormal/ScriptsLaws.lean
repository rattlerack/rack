/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of when a build script runs again, proved, and registered with
lungo as claims: what the last run left is taken exactly when it is on record and
unharmed, and all that the run rests on is as it was; a command that checks
everything itself takes nothing; the reason given for a run is true; and a run
starts from files that an earlier one left only if those are unharmed.
-/
import Lungo
import RackFormal.Scripts

namespace Rack.Scripts

/-- The type of `decide`. -/
abbrev Decider := Bool → Facts → Action

/-- What the last run rests on is as it was: the script, what rack tells it, and
what it named, or every file of the crate if it named nothing. -/
def Rests (f : Facts) : Prop :=
  f.program = true ∧ f.environment = true ∧ f.files = true ∧ f.variables = true ∧ (f.named = true ∨ f.crate = true)

/-- The last run is on record by this rack, and what it left is unharmed. -/
def Whole (f : Facts) : Prop :=
  f.recorded = true ∧ f.rack = true ∧ f.intact = true

/-- What a reason says of the facts. -/
def Why.Says (anew : Bool) (f : Facts) : Why → Prop
  | .asked => anew = true
  | .noRecord => f.recorded = false
  | .otherRack => f.rack = false
  | .changed => f.intact = false
  | .otherProgram => f.program = false
  | .otherEnvironment => f.environment = false
  | .otherFiles => f.files = false
  | .otherVariables => f.variables = false
  | .otherCrate => f.named = false ∧ f.crate = false

/-- What the last run left is taken exactly when the command allows it, it is
whole, and all that it rests on is as it was. -/
@[lungo_spec "lungo.state"]
def TakesOnlyWhatStillHolds (d : Decider) : Prop :=
  ∀ anew f, d anew f = .take ↔ anew = false ∧ Whole f ∧ Rests f

/-- The reason that is given for a run is so. -/
@[lungo_spec "lungo.state"]
def TheReasonIsTrue (d : Decider) : Prop :=
  ∀ anew f why, d anew f = .run why → why.Says anew f

/-- A script that named what it rests on does not run for another file of the
crate. -/
@[lungo_spec "lungo.state"]
def OthersFilesAreNothingToIt (d : Decider) : Prop :=
  ∀ anew f crate, f.named = true → d anew { f with crate } = d anew f

/-- The type of `empties`. -/
abbrev Emptier := Why → Bool

/-- A run that rack starts for a reason starts from what an earlier one left only
if that is whole, and never when everything is to be done anew. -/
@[lungo_spec "lungo.state"]
def StartsFromWhatIsWhole (e : Emptier) : Prop :=
  ∀ anew f why, decide anew f = .run why → (e why = false ↔ anew = false ∧ Whole f)

@[lungo_claim "lungo.law" subject decide spec TakesOnlyWhatStillHolds]
theorem takes_only_what_still_holds : TakesOnlyWhatStillHolds decide := by
  intro anew f
  unfold Rack.Scripts.decide Whole Rests
  repeat' split
  all_goals simp_all
  cases hn : f.named <;> simp_all

@[lungo_claim "lungo.law" subject decide spec TheReasonIsTrue]
theorem the_reason_is_true : TheReasonIsTrue decide := by
  intro anew f why h
  unfold Rack.Scripts.decide at h
  repeat' split at h
  all_goals simp_all
  all_goals subst h; simp_all [Why.Says]

@[lungo_claim "lungo.law" subject decide spec OthersFilesAreNothingToIt]
theorem others_files_are_nothing_to_it : OthersFilesAreNothingToIt decide := by
  intro anew f crate h
  simp [Rack.Scripts.decide, h]

@[lungo_claim "lungo.law" subject empties spec StartsFromWhatIsWhole]
theorem starts_from_what_is_whole : StartsFromWhatIsWhole empties := by
  intro anew f why h
  unfold Rack.Scripts.decide at h
  repeat' split at h
  all_goals simp_all
  all_goals subst h; simp_all [empties, Whole]

end Rack.Scripts
