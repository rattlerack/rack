/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decision to use the last build, or the last pass of the tests,
guarantees, and what becomes of the records, proved, and registered with
lungo as claims about `decide` and `after`.
-/
import Lungo
import RackFormal.Built

namespace Rack.Built

/-- The type of the decision. -/
abbrev Decision := Need → Facts → Action

/-- What is there is used only when there is a record of it, every input is the
one it was made from, no proof that it left out is there by now, what it took on another's word is still taken, the record
is of what is needed, and what was made is as it was made. -/
@[lungo_spec "lungo.state"]
def UsesOnlyWhatIsTheSame (d : Decision) : Prop :=
  ∀ need f, d need f = .use →
    f.recorded = true ∧ f.rack = true ∧ f.toolchain = true ∧ f.options = true ∧
    f.lock = true ∧ f.files = true ∧ f.proofs = true ∧ f.imported = true ∧ f.kind.meets need = true ∧
    f.intact = true

/-- And then it always is, but where the command is to do the work: nothing is
built or tested twice from the same. -/
@[lungo_spec "lungo.state"]
def UsesWhatIsTheSame (d : Decision) : Prop :=
  ∀ need kind, need.always = false → kind.meets need = true →
    d need ⟨true, true, true, true, true, true, true, true, kind, true⟩ = .use

/-- rack verify, the checks of a release and rack test --again use no record. -/
@[lungo_spec "lungo.state"]
def WorksWhenAsked (d : Decision) : Prop :=
  ∀ f which, d .fromScratch f = .work .asked ∧ d (.testsAgain which) f = .work .asked

/-- What a build made is only ever a build's, never what rack test built; and
tests are said to have passed only where all of them did, or those of that name. -/
@[lungo_spec "lungo.state"]
def UsesEachForItself (d : Decision) : Prop :=
  ∀ f, (d .artifact f = .use → f.kind = .build) ∧
    ∀ which, d (.tests which) f = .use → f.kind = .passed .all ∨ f.kind = .passed which

/-- What a reason says is so. -/
def Why.holds (need : Need) (f : Facts) : Why → Prop
  | .asked => need.always = true
  | .noRecord => f.recorded = false
  | .otherRack => f.rack = false
  | .otherToolchain => f.toolchain = false
  | .otherOptions => f.options = false
  | .otherLock => f.lock = false
  | .otherFiles => f.files = false
  | .moreProofs => f.proofs = false
  | .importedGone => f.imported = false
  | .otherKind => f.kind.meets need = false
  | .changed => f.intact = false

/-- The reason that rack gives for the work is true. -/
@[lungo_spec "lungo.state"]
def SaysWhy (d : Decision) : Prop :=
  ∀ need f why, d need f = .work why → why.holds need f

/-- Where there is no record nothing else is said, since nothing else is known. -/
@[lungo_spec "lungo.state"]
def NoRecordFirst (d : Decision) : Prop :=
  ∀ need f, need.always = false → f.recorded = false → d need f = .work .noRecord

@[lungo_claim "lungo.law" subject decide spec UsesOnlyWhatIsTheSame]
theorem decide_uses_only_what_is_the_same : UsesOnlyWhatIsTheSame decide := by
  intro need f h
  simp only [decide] at h
  repeat' split at h
  all_goals simp_all

@[lungo_claim "lungo.law" subject decide spec UsesWhatIsTheSame]
theorem decide_uses_what_is_the_same : UsesWhatIsTheSame decide := by
  intro need kind h m
  simp [decide, h, m]

@[lungo_claim "lungo.law" subject decide spec WorksWhenAsked]
theorem decide_works_when_asked : WorksWhenAsked decide := by
  intro f which
  simp [decide, Need.always]

@[lungo_claim "lungo.law" subject decide spec UsesEachForItself]
theorem decide_uses_each_for_itself : UsesEachForItself decide := by
  intro f
  constructor
  · intro h
    have m := (decide_uses_only_what_is_the_same _ _ h).2.2.2.2.2.2.2.2.1
    cases k : f.kind with
    | build => rfl
    | passed ran => simp [k, Kind.meets] at m
  · intro which h
    have m := (decide_uses_only_what_is_the_same _ _ h).2.2.2.2.2.2.2.2.1
    cases k : f.kind with
    | build => simp [k, Kind.meets] at m
    | passed ran =>
      cases ran with
      | all => exact .inl rfl
      | named n =>
        simp [k, Kind.meets, Tests.speakFor] at m
        exact .inr (by rw [m])

@[lungo_claim "lungo.law" subject decide spec SaysWhy]
theorem decide_says_why : SaysWhy decide := by
  intro need f why h
  simp only [decide] at h
  repeat' split at h
  all_goals simp_all
  all_goals subst h; simp_all [Why.holds]

@[lungo_claim "lungo.law" subject decide spec NoRecordFirst]
theorem decide_no_record_first : NoRecordFirst decide := by
  intro need f h r
  simp [decide, h, r]

/-- The type of what becomes of a record. -/
abbrev Recording := Place → Bool → Work → Outcome → Step

/-- A failure is never recorded. -/
@[lungo_spec "lungo.state"]
def NoFailureIsRecorded (a : Recording) : Prop :=
  ∀ place same work, a place same work .failed ≠ .write ∧ a place same work .testsFailed ≠ .write

/-- Whatever finds that the project does not build or prove, on what a record was
made from, takes the record back, whichever it is: rack does not go on saying
that nothing has changed since a build that it has seen fail. To a check from
scratch, tests that fail are the same. -/
@[lungo_spec "lungo.state"]
def AFailureTakesBackBoth (a : Recording) : Prop :=
  ∀ place, (∀ work, a place true work .failed = .forget) ∧
    a place true .fromScratch .testsFailed = .forget

/-- Tests that fail now and then do not go on passing from the record once they
were seen to fail. The build is made without them, and stays. -/
@[lungo_spec "lungo.state"]
def TestsThatFailTakeBackTheirPass (a : Recording) : Prop :=
  ∀ was same ran, a (.tests was) true (.tests ran) .testsFailed = .forget ∧
    a .build same (.tests ran) .testsFailed = .keep

/-- A failure on something else takes nothing back. -/
@[lungo_spec "lungo.state"]
def AFailureOfOthersTakesNothing (a : Recording) : Prop :=
  ∀ place work, a place false work .failed = .keep ∧ a place false work .testsFailed = .keep

/-- A record is written only by a pass of what it is of: a check from scratch
writes none, and a build and tests none of each other's. -/
@[lungo_spec "lungo.state"]
def EachWritesItsOwn (a : Recording) : Prop :=
  ∀ place same work outcome, a place same work outcome = .write →
    outcome = .passed ∧
      ((place = .build ∧ work = .build) ∨ ∃ was ran, place = .tests was ∧ work = .tests ran)

/-- After a pass the record speaks for what was done. -/
@[lungo_spec "lungo.state"]
def APassIsOnRecord (a : Recording) : Prop :=
  ∀ same, a .build same .build .passed = .write ∧
    ∀ was ran, a (.tests was) same (.tests ran) .passed = .write ∨
      (a (.tests was) same (.tests ran) .passed = .keep ∧ same = true ∧
        ∃ w, was = some w ∧ w.speakFor ran = true)

/-- A pass of all the tests is not lost to a pass of some of the same. -/
@[lungo_spec "lungo.state"]
def SomeDoNotReplaceAll (a : Recording) : Prop :=
  ∀ name, a (.tests (some .all)) true (.tests (.named name)) .passed = .keep

/-- Work that says nothing of the project changes nothing. -/
@[lungo_spec "lungo.state"]
def UnfinishedChangesNothing (a : Recording) : Prop :=
  ∀ place same work, a place same work .unfinished = .keep

@[lungo_claim "lungo.law" subject after spec NoFailureIsRecorded]
theorem after_no_failure_is_recorded : NoFailureIsRecorded after := by
  intro place same work
  constructor <;> (simp only [after]; split <;> simp)

@[lungo_claim "lungo.law" subject after spec AFailureTakesBackBoth]
theorem after_a_failure_takes_back_both : AFailureTakesBackBoth after := by
  intro place
  simp [after, Work.doubts]

@[lungo_claim "lungo.law" subject after spec TestsThatFailTakeBackTheirPass]
theorem after_tests_that_fail_take_back_their_pass : TestsThatFailTakeBackTheirPass after := by
  intro was same ran
  simp [after, Work.doubts]

@[lungo_claim "lungo.law" subject after spec AFailureOfOthersTakesNothing]
theorem after_a_failure_of_others_takes_nothing : AFailureOfOthersTakesNothing after := by
  intro place work
  simp [after]

@[lungo_claim "lungo.law" subject after spec EachWritesItsOwn]
theorem after_each_writes_its_own : EachWritesItsOwn after := by
  intro place same work outcome h
  cases outcome with
  | unfinished => simp [after] at h
  | failed => exact absurd h (after_no_failure_is_recorded place same work).1
  | testsFailed => exact absurd h (after_no_failure_is_recorded place same work).2
  | passed => cases place <;> cases work <;> simp_all [after]

@[lungo_claim "lungo.law" subject after spec APassIsOnRecord]
theorem after_a_pass_is_on_record : APassIsOnRecord after := by
  intro same
  refine ⟨rfl, fun was ran => ?_⟩
  by_cases h : (same && ran != .all && was == some .all) = true
  · refine .inr ⟨by simp only [after, h, ite_true], ?_⟩
    simp only [Bool.and_eq_true, beq_iff_eq] at h
    exact ⟨h.1.1, .all, h.2, rfl⟩
  · exact .inl (by simp only [after, h]; rfl)

@[lungo_claim "lungo.law" subject after spec SomeDoNotReplaceAll]
theorem after_some_do_not_replace_all : SomeDoNotReplaceAll after := by
  intro name
  simp [after]

@[lungo_claim "lungo.law" subject after spec UnfinishedChangesNothing]
theorem after_unfinished_changes_nothing : UnfinishedChangesNothing after := by
  intro place same work
  rfl

end Rack.Built
