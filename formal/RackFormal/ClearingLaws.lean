/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What clearing guarantees, proved, and registered with lungo as claims about
`decide` and `checksKept`.
-/
import Lungo
import RackFormal.Clearing
import RackFormal.ProofsLaws

namespace Rack.Clearing

abbrev Decision := Asker → Nat → Folder → Action

/-- What a command is using is never cleared, whoever asks. -/
@[lungo_spec "lungo.state"]
def NeverWhatIsInUse (d : Decision) : Prop :=
  ∀ asker now f how, d asker now f = .clear how → f.held = false

/-- The folder of a project that is there, or that rack cannot tell the project
of, is cleared only for somebody who named it. -/
@[lungo_spec "lungo.state"]
def UnaskedOnlyWhatIsGone (d : Decision) : Prop :=
  ∀ asker now f how, d asker now f = .clear how →
    asker = .named ∨ (f.known = true ∧ f.there = false)

/-- By itself rack waits until such a project has been out of use for 7 days. -/
@[lungo_spec "lungo.state"]
def ByItselfOnlyAfterTheGrace (d : Decision) : Prop :=
  ∀ now f how, d .tidy now f = .clear how → f.used + grace ≤ now

/-- A change that was cut short is finished or stays: it is never dropped. -/
@[lungo_spec "lungo.state"]
def NeverDropsAChange (d : Decision) : Prop :=
  ∀ asker now f how, d asker now f = .clear how → f.change ≠ .none →
    how.finish = true ∨ how.leaveChange = true

/-- Clearing writes to a project only to finish such a change, where none of its
files was edited since, and never to one that is gone or may be another. -/
@[lungo_spec "lungo.state"]
def WritesOnlyToFinish (d : Decision) : Prop :=
  ∀ asker now f how, d asker now f = .clear how → how.finish = true →
    f.known = true ∧ f.there = true ∧ f.change = .canFinish

/-- The files that an editor has open stay. -/
@[lungo_spec "lungo.state"]
def LeavesWhatAnEditorHasOpen (d : Decision) : Prop :=
  ∀ asker now f how, d asker now f = .clear how → f.editor = true → how.leaveEditor = true

/-- Nothing stays for good. A folder that no command is using, with something in
it that may go or nothing that has to stay, goes when somebody names it, when its project is gone and rack cache prune runs,
and by itself once the 7 days are over. -/
@[lungo_spec "lungo.state"]
def ClearsWhatItShould (d : Decision) : Prop :=
  ∀ asker now f, f.held = false →
    (f.more = true ∨ (f.leaves = false ∧ f.editor = false)) →
    (asker = .named ∨ (f.known = true ∧ f.there = false ∧ (asker = .prune ∨ f.used + grace ≤ now))) →
    ∃ how, d asker now f = .clear how

/-- What a reason says is so. -/
def Why.holds (now : Nat) (f : Folder) : Why → Prop
  | .unknown => f.known = false
  | .there => f.there = true
  | .recent => f.there = false ∧ now < f.used + grace
  | .inUse => f.held = true
  | .nothingMore => f.more = false

/-- The reason that rack gives for leaving a folder is true. -/
@[lungo_spec "lungo.state"]
def SaysWhy (d : Decision) : Prop :=
  ∀ asker now f why, d asker now f = .leave why → why.holds now f

theorem not_blt {a b : Nat} : Nat.blt a b = false ↔ b ≤ a := by
  rw [← Bool.not_eq_true, Nat.blt_eq]
  omega

/-- When a folder is cleared, and how. -/
theorem decide_clear {asker now f how} (h : decide asker now f = .clear how) :
    f.held = false ∧ (asker = .named ∨ (f.known = true ∧ f.there = false)) ∧
    (asker = .tidy → f.used + grace ≤ now) ∧
    how = { finish := f.finishes, leaveChange := f.leaves, leaveEditor := f.editor } := by
  simp only [decide] at h
  repeat' split at h
  all_goals first | (cases h; done) | skip
  rename_i known there recent held _
  injection h with h
  refine ⟨by simpa using held, ?_, ?_, h.symm⟩
  · cases asker <;> simp_all
  · intro t
    subst t
    simpa using recent

@[lungo_claim "lungo.law" subject decide spec NeverWhatIsInUse]
theorem decide_never_what_is_in_use : NeverWhatIsInUse decide :=
  fun _ _ _ _ h => (decide_clear h).1

@[lungo_claim "lungo.law" subject decide spec UnaskedOnlyWhatIsGone]
theorem decide_unasked_only_what_is_gone : UnaskedOnlyWhatIsGone decide :=
  fun _ _ _ _ h => (decide_clear h).2.1

@[lungo_claim "lungo.law" subject decide spec ByItselfOnlyAfterTheGrace]
theorem decide_by_itself_only_after_the_grace : ByItselfOnlyAfterTheGrace decide :=
  fun _ _ _ h => (decide_clear h).2.2.1 rfl

@[lungo_claim "lungo.law" subject decide spec NeverDropsAChange]
theorem decide_never_drops_a_change : NeverDropsAChange decide := by
  intro asker now f how h c
  rw [(decide_clear h).2.2.2]
  cases e : f.finishes <;> simp [Folder.leaves, e, c]

@[lungo_claim "lungo.law" subject decide spec WritesOnlyToFinish]
theorem decide_writes_only_to_finish : WritesOnlyToFinish decide := by
  intro asker now f how h w
  rw [(decide_clear h).2.2.2] at w
  simpa [Folder.finishes, and_assoc] using w

@[lungo_claim "lungo.law" subject decide spec LeavesWhatAnEditorHasOpen]
theorem decide_leaves_what_an_editor_has_open : LeavesWhatAnEditorHasOpen decide := by
  intro asker now f how h e
  rw [(decide_clear h).2.2.2]
  exact e

@[lungo_claim "lungo.law" subject decide spec ClearsWhatItShould]
theorem decide_clears_what_it_should : ClearsWhatItShould decide := by
  intro asker now f held more may
  refine ⟨{ finish := f.finishes, leaveChange := f.leaves, leaveEditor := f.editor }, ?_⟩
  have stays : ((f.leaves || f.editor) && !f.more && !f.finishes) = false := by
    rcases more with more | ⟨change, editor⟩
    · simp [more]
    · simp [change, editor]
  rcases may with rfl | ⟨known, there, late⟩
  · simp [decide, held, stays]
  · have : (asker == .tidy && Nat.blt now (f.used + grace)) = false := by
      rcases late with rfl | late
      · rfl
      · rw [not_blt.mpr late, Bool.and_false]
    simp [decide, held, stays, known, there, this]

@[lungo_claim "lungo.law" subject decide spec SaysWhy]
theorem decide_says_why : SaysWhy decide := by
  intro asker now f why h
  simp only [decide] at h
  split at h
  · cases h; simp_all [Why.holds]
  split at h
  · cases h; simp_all [Why.holds]
  split at h
  · rename_i known there recent
    cases h
    simp only [Bool.and_eq_true, beq_iff_eq] at recent
    obtain ⟨rfl, late⟩ := recent
    exact ⟨by simpa using there, by simpa [Nat.blt_eq] using late⟩
  split at h
  · cases h; simp_all [Why.holds]
  split at h
  · cases h; simp_all [Why.holds]
  · cases h

abbrev KeepDecision := Nat → List Checks → Nat

/-- What stays fits the budget, unless what is in use is more by itself. -/
@[lungo_spec "lungo.state"]
def KeptFits (d : KeepDecision) : Prop :=
  ∀ budget all, inUse all + ((idle all).take (d budget all)).sum ≤ max budget (inUse all)

/-- Nothing goes that had room: with the next one, all of it would pass the
budget. -/
@[lungo_spec "lungo.state"]
def NothingGoesNeedlessly (d : KeepDecision) : Prop :=
  ∀ budget all, d budget all < (idle all).length →
    budget < inUse all + ((idle all).take (d budget all + 1)).sum

@[lungo_claim "lungo.law" subject checksKept spec KeptFits]
theorem checksKept_fits : KeptFits checksKept := by
  intro budget all
  have := Proofs.kept_fits (budget - inUse all) (idle all)
  simp only [checksKept]
  omega

@[lungo_claim "lungo.law" subject checksKept spec NothingGoesNeedlessly]
theorem checksKept_nothing_goes_needlessly : NothingGoesNeedlessly checksKept := by
  intro budget all h
  have := Proofs.kept_nothing_goes_needlessly (budget - inUse all) (idle all) h
  simp only [checksKept]
  omega

end Rack.Clearing
