/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about what is proved of a can guarantee, proved, and
registered with lungo as claims about `total`, `neverPanics` and `decide`.
-/
import Lungo
import RackFormal.Proved

namespace Rack.Proved

/-- The type of the decision about a function's marks. -/
abbrev TotalDecision := Bool → Bool → Bool → Bool → Bool

/-- The type of the decision about a function's marks and panics. -/
abbrev PanicDecision := Bool → Bool → Bool → Bool → Bool → Bool → Bool

/-- The type of the decision about a statement. -/
abbrev Decision := Facts → Statement → Option Refusal

/-- A function is said to end only by a mark that holds for it: never one that is
marked `#[partial]`, and by the crate's mark only where no clause of its own
takes that mark's place. -/
@[lungo_spec "lungo.state"]
def OnlyByAMark (t : TotalDecision) : Prop :=
  ∀ isPartial own crate replaced, t isPartial own crate replaced = true →
    isPartial = false ∧ (own = true ∨ (crate = true ∧ replaced = false))

/-- One that such a mark holds for is said to. -/
@[lungo_spec "lungo.state"]
def ByEveryMark (t : TotalDecision) : Prop :=
  (∀ crate replaced, t false true crate replaced = true) ∧ ∀ own, t false own true false = true

/-- A function is said never to panic only by a mark that holds for it: its own, or
one of the crate's where no clause of its own takes that mark's place, and
`#![total]` never for one that is marked `#[partial]`. -/
@[lungo_spec "lungo.state"]
def CalmOnlyByAMark (d : PanicDecision) : Prop :=
  ∀ isPartial own ownNever crate crateNever replaced,
    d isPartial own ownNever crate crateNever replaced = true →
      ownNever = true ∨ (isPartial = false ∧ own = true) ∨
        (replaced = false ∧ (crateNever = true ∨ (isPartial = false ∧ crate = true)))

/-- One that is proved to end and never to panic is said never to panic. A clause
that takes the place of what the crate says of panics counts for `total` too. -/
@[lungo_spec "lungo.state"]
def CalmWhereTotal (d : PanicDecision) : Prop :=
  ∀ isPartial own ownNever crate crateNever replaced replacedPanics,
    (replacedPanics = true → replaced = true) → total isPartial own crate replaced = true →
      d isPartial own ownNever crate crateNever replacedPanics = true

/-- `#[partial]`, and a clause about ending alone, leave what `#![never_panics]`
says. -/
@[lungo_spec "lungo.state"]
def CalmByTheCratesMark (d : PanicDecision) : Prop :=
  ∀ isPartial own ownNever crate, d isPartial own ownNever crate true false = true

/-- A statement is shown exactly when it is of this very archive, the source
settles everything, and the functions that it names are those with a contract on
their result: all of them, and no other. -/
@[lungo_spec "lungo.state"]
def ShownExactly (d : Decision) : Prop :=
  ∀ f s, d f s = none ↔
    f.archive = s.archive ∧ f.unsettled = [] ∧ ∀ n, n ∈ s.named ↔ n ∈ contracted f

/-- What a refusal says is so. -/
def IsSo (f : Facts) (s : Statement) : Refusal → Prop
  | .otherArchive => f.archive ≠ s.archive
  | .unsettled what => what = f.unsettled ∧ what ≠ []
  | .unknown n => n ∈ s.named ∧ ∀ g ∈ f.functions, g.name ≠ n
  | .noContract n => n ∈ s.named ∧ n ∉ contracted f ∧ ∃ g ∈ f.functions, g.name = n
  | .unnamed names => names ≠ [] ∧ ∀ n, n ∈ names ↔ n ∈ contracted f ∧ n ∉ s.named

@[lungo_spec "lungo.state"]
def RefusesTruly (d : Decision) : Prop :=
  ∀ f s r, d f s = some r → IsSo f s r

@[lungo_claim "lungo.law" subject total spec OnlyByAMark]
theorem total_only_by_a_mark : OnlyByAMark total := by
  intro p o c r h
  cases p <;> cases o <;> cases c <;> cases r <;> simp_all [total]

@[lungo_claim "lungo.law" subject total spec ByEveryMark]
theorem total_by_every_mark : ByEveryMark total := by
  constructor
  · intro c r; cases c <;> cases r <;> rfl
  · intro o; cases o <;> rfl

@[lungo_claim "lungo.law" subject neverPanics spec CalmOnlyByAMark]
theorem never_panics_only_by_a_mark : CalmOnlyByAMark neverPanics := by
  intro p o n c cn r h
  cases p <;> cases o <;> cases n <;> cases c <;> cases cn <;> cases r <;> simp_all [neverPanics]

@[lungo_claim "lungo.law" subject neverPanics spec CalmWhereTotal]
theorem never_panics_where_total : CalmWhereTotal neverPanics := by
  intro p o n c cn r rp hr h
  cases p <;> cases o <;> cases n <;> cases c <;> cases cn <;> cases r <;> cases rp <;> simp_all [neverPanics, total]

@[lungo_claim "lungo.law" subject neverPanics spec CalmByTheCratesMark]
theorem never_panics_by_the_crates_mark : CalmByTheCratesMark neverPanics := by
  intro p o n c
  cases p <;> cases o <;> cases n <;> cases c <;> rfl

@[lungo_claim "lungo.law" subject decide spec RefusesTruly]
theorem decide_refuses_truly : RefusesTruly decide := by
  intro f s r h
  unfold decide at h
  split at h
  · next hne => cases h; exact hne
  split at h
  · next hne => cases h; exact ⟨rfl, hne⟩
  split at h
  · next n rest hf =>
    have hm : n ∈ s.named.filter (fun n => !(contracted f).contains n) := by rw [hf]; exact List.mem_cons_self
    simp only [List.mem_filter, Bool.not_eq_true', List.contains_eq_mem, decide_eq_false_iff_not] at hm
    split at h
    · next hc =>
      cases h
      simp only [List.contains_eq_mem, decide_eq_true_eq, List.mem_map] at hc
      exact ⟨hm.1, hm.2, hc⟩
    · next hc =>
      cases h
      simp only [List.contains_eq_mem, decide_eq_true_eq, List.mem_map, not_exists, not_and] at hc
      exact ⟨hm.1, hc⟩
  · split at h
    · cases h
    · next hne =>
      cases h
      exact ⟨by simpa using hne, fun n => by simp⟩

@[lungo_claim "lungo.law" subject decide spec ShownExactly]
theorem decide_shown_exactly : ShownExactly decide := by
  intro f s
  constructor
  · intro h
    unfold decide at h
    split at h
    · cases h
    next ha =>
    split at h
    · cases h
    next hu =>
    split at h
    · split at h <;> cases h
    next hn =>
    split at h
    · next hm =>
      refine ⟨by simpa using ha, by simpa using hu, fun n => ⟨fun hs => ?_, fun hc => ?_⟩⟩
      · have := List.filter_eq_nil_iff.mp hn n hs
        simpa using this
      · have := List.filter_eq_nil_iff.mp hm n hc
        simpa using this
    · cases h
  · intro ⟨ha, hu, hn⟩
    have h1 : s.named.filter (fun n => !(contracted f).contains n) = [] := by
      rw [List.filter_eq_nil_iff]; intro n h; simpa using (hn n).mp h
    have h2 : (contracted f).filter (fun n => !s.named.contains n) = [] := by
      rw [List.filter_eq_nil_iff]; intro n h; simpa using (hn n).mpr h
    unfold decide
    rw [ite_eq_right (by simpa using ha), ite_eq_right (by simpa using hu), h1]
    simp only
    rw [h2]

end Rack.Proved
