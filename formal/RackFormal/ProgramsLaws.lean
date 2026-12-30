/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What installing programs guarantees, proved, and registered with lungo as claims
about `pick`, `act`, `used`, `goes`, `builder`, `profiled`, `revoked` and `tell`.
-/
import Lungo
import RackFormal.Programs
import RackFormal.ProjectLaws

namespace Rack.Programs

open Rack.Catalog (Status)
open Rack.Project (Version)

theorem newest_mem {vs : List Version} {v : Version} (h : newest vs = some v) : v ∈ vs := by
  induction vs generalizing v with
  | nil => cases h
  | cons a rest ih =>
    simp only [newest] at h
    split at h
    · cases h; simp
    · rename_i w hw
      injection h with h
      unfold Version.max at h
      split at h
      · subst h; exact List.mem_cons_of_mem _ (ih hw)
      · subst h; simp

theorem newest_largest {vs : List Version} {v : Version} (h : newest vs = some v) :
    ∀ w ∈ vs, w.le v = true := by
  induction vs generalizing v with
  | nil => cases h
  | cons a rest ih =>
    simp only [newest] at h
    split at h
    · rename_i hn
      cases h
      intro w hw
      rcases List.mem_cons.mp hw with rfl | hw
      · exact Version.le_refl _
      · cases rest with
        | nil => cases hw
        | cons b more => simp only [newest] at hn; split at hn <;> cases hn
    · rename_i x hx
      injection h with h
      subst h
      intro w hw
      rcases List.mem_cons.mp hw with rfl | hw
      · exact Version.le_max_left _ _
      · exact Version.le_trans (ih hx w hw) (Version.le_max_right _ _)

theorem newest_none {vs : List Version} (h : newest vs = none) : vs = [] := by
  cases vs with
  | nil => rfl
  | cons a rest => simp only [newest] at h; split at h <;> cases h

theorem exists_mem_cons {α : Type} {p : α → Prop} {a : α} {l : List α} :
    (∃ x, x ∈ a :: l ∧ p x) ↔ p a ∨ ∃ x, x ∈ l ∧ p x := by
  constructor
  · rintro ⟨x, hx, h⟩
    rcases List.mem_cons.mp hx with rfl | hx
    · exact Or.inl h
    · exact Or.inr ⟨x, hx, h⟩
  · rintro (h | ⟨x, hx, h⟩)
    · exact ⟨a, by simp, h⟩
    · exact ⟨x, List.mem_cons_of_mem _ hx, h⟩

theorem mem_activeVersions {rs : List Release} {v : Version} :
    v ∈ activeVersions rs ↔ ∃ r ∈ rs, r.version = v ∧ r.state = .active := by
  induction rs with
  | nil => simp [activeVersions]
  | cons a rest ih =>
    simp only [activeVersions]
    split <;> rename_i h
    · rw [List.mem_cons, ih, exists_mem_cons]
      exact or_congr ⟨fun e => ⟨e.symm, h⟩, fun e => e.1.symm⟩ Iff.rfl
    · rw [ih, exists_mem_cons]
      exact ⟨Or.inr, fun e => e.resolve_left fun active => h active.2⟩

theorem mem_usableToolchains {ts : List Toolchain} {v : Version} :
    v ∈ usableToolchains ts ↔ ∃ t ∈ ts, t.id = v ∧ t.state = .active ∧ t.here = true := by
  induction ts with
  | nil => simp [usableToolchains]
  | cons a rest ih =>
    simp only [usableToolchains]
    split <;> rename_i h
    · rw [List.mem_cons, ih, exists_mem_cons]
      exact or_congr ⟨fun e => ⟨e.symm, h⟩, fun e => e.1.symm⟩ Iff.rfl
    · rw [ih, exists_mem_cons]
      exact ⟨Or.inr, fun e => e.resolve_left fun usable => h usable.2⟩

theorem releaseOf_some {rs : List Release} {v : Version} {r : Release} (h : releaseOf rs v = some r) :
    r ∈ rs ∧ r.version = v := by
  induction rs with
  | nil => cases h
  | cons a rest ih =>
    simp only [releaseOf] at h
    split at h
    · rename_i e; cases h; exact ⟨by simp, e⟩
    · exact ⟨List.mem_cons_of_mem _ (ih h).1, (ih h).2⟩

theorem releaseOf_none {rs : List Release} {v : Version} (h : releaseOf rs v = none) :
    ∀ r ∈ rs, r.version ≠ v := by
  induction rs with
  | nil => simp
  | cons a rest ih =>
    simp only [releaseOf] at h
    split at h
    · cases h
    · rename_i e
      intro r hr
      rcases List.mem_cons.mp hr with rfl | hr
      · exact e
      · exact ih h r hr

abbrev Picking := Option Version → List Release → Choice

/-- What is installed is a release that the catalog lists and nobody withdrew,
built with a toolchain that it was checked with, that nobody withdrew either and
that is there for this computer. -/
@[lungo_spec "lungo.state"]
def TakesOnlyWhatStands (d : Picking) : Prop :=
  ∀ asked rs v t, d asked rs = .take v t →
    ∃ r ∈ rs, r.version = v ∧ r.state = .active ∧
      ∃ tc ∈ r.toolchains, tc.id = t ∧ tc.state = .active ∧ tc.here = true

/-- The version asked for, or none. -/
@[lungo_spec "lungo.state"]
def TakesWhatIsAsked (d : Picking) : Prop :=
  ∀ v rs w t, d (some v) rs = .take w t → w = v

/-- Where none is asked for, no active version is newer. -/
@[lungo_spec "lungo.state"]
def TakesTheNewest (d : Picking) : Prop :=
  ∀ rs v t, d none rs = .take v t → ∀ r ∈ rs, r.state = .active → r.version.le v = true

/-- No toolchain that could have built that release here is newer. -/
@[lungo_spec "lungo.state"]
def TakesTheNewestToolchain (d : Picking) : Prop :=
  ∀ asked rs v t, d asked rs = .take v t →
    ∃ r ∈ rs, r.version = v ∧
      ∀ tc ∈ r.toolchains, tc.state = .active → tc.here = true → tc.id.le t = true

/-- What a reason says is so. -/
def Why.holds (asked : Option Version) (rs : List Release) : Why → Prop
  | .unlisted => match asked with
    | some v => ∀ r ∈ rs, r.version ≠ v
    | none => rs = []
  | .yanked => ∃ r ∈ rs, asked = some r.version ∧ r.state = .yanked
  | .revoked => ∃ r ∈ rs, asked = some r.version ∧ r.state = .revoked
  | .noneActive => asked = none ∧ rs ≠ [] ∧ ∀ r ∈ rs, r.state ≠ .active
  | .noToolchain => ∃ r ∈ rs, r.state = .active ∧ (∀ v, asked = some v → r.version = v) ∧
      ∀ tc ∈ r.toolchains, ¬ (tc.state = .active ∧ tc.here = true)

/-- One release of each version, as a catalog has them. -/
def Single (rs : List Release) : Prop :=
  ∀ r ∈ rs, ∀ s ∈ rs, r.version = s.version → r = s

/-- The reason that rack gives for installing nothing is true. -/
@[lungo_spec "lungo.state"]
def SaysWhy (d : Picking) : Prop :=
  ∀ asked rs why, Single rs → d asked rs = .refuse why → why.holds asked rs

/-- What a choice to take a version rests on. -/
theorem pick_take {asked rs v t} (h : pick asked rs = .take v t) :
    (asked = some v ∨ (asked = none ∧ newest (activeVersions rs) = some v)) ∧
    ∃ r, releaseOf rs v = some r ∧ r.state = .active ∧ newest (usableToolchains r.toolchains) = some t := by
  unfold pick at h
  split at h
  · cases h
  rename_i w hw
  split at h
  · cases h
  rename_i r hr
  split at h
  · cases h
  · cases h
  rename_i active
  split at h
  · cases h
  rename_i u hu
  injection h with hv ht
  subst hv; subst ht
  refine ⟨?_, r, hr, active, hu⟩
  cases asked with
  | some x => exact Or.inl hw
  | none => exact Or.inr ⟨rfl, hw⟩

@[lungo_claim "lungo.law" subject pick spec TakesOnlyWhatStands]
theorem pick_takes_only_what_stands : TakesOnlyWhatStands pick := by
  intro asked rs v t h
  obtain ⟨_, r, hr, active, ht⟩ := pick_take h
  obtain ⟨mem, version⟩ := releaseOf_some hr
  exact ⟨r, mem, version, active, mem_usableToolchains.mp (newest_mem ht)⟩

@[lungo_claim "lungo.law" subject pick spec TakesWhatIsAsked]
theorem pick_takes_what_is_asked : TakesWhatIsAsked pick := by
  intro v rs w t h
  rcases (pick_take h).1 with e | ⟨e, _⟩
  · injection e with e; exact e.symm
  · cases e

@[lungo_claim "lungo.law" subject pick spec TakesTheNewest]
theorem pick_takes_the_newest : TakesTheNewest pick := by
  intro rs v t h r hr active
  rcases (pick_take h).1 with e | ⟨_, e⟩
  · cases e
  · exact newest_largest e _ (mem_activeVersions.mpr ⟨r, hr, rfl, active⟩)

@[lungo_claim "lungo.law" subject pick spec TakesTheNewestToolchain]
theorem pick_takes_the_newest_toolchain : TakesTheNewestToolchain pick := by
  intro asked rs v t h
  obtain ⟨_, r, hr, _, ht⟩ := pick_take h
  obtain ⟨mem, version⟩ := releaseOf_some hr
  exact ⟨r, mem, version, fun tc htc active here =>
    newest_largest ht _ (mem_usableToolchains.mpr ⟨tc, htc, rfl, active, here⟩)⟩

@[lungo_claim "lungo.law" subject pick spec SaysWhy]
theorem pick_says_why : SaysWhy pick := by
  intro asked rs why single h
  unfold pick at h
  split at h
  · rename_i hn
    cases asked with
    | some v => cases hn
    | none =>
      have none_active := newest_none hn
      injection h with h
      subst h
      cases rs with
      | nil => simp [Why.holds]
      | cons a rest =>
        refine ⟨rfl, by simp, fun r hr active => ?_⟩
        have : r.version ∈ activeVersions (a :: rest) := mem_activeVersions.mpr ⟨r, hr, rfl, active⟩
        rw [none_active] at this
        cases this
  rename_i v hv
  -- Where none was asked for, the version is one of an active release.
  have active_if_none : asked = none → ∃ r ∈ rs, r.version = v ∧ r.state = .active := by
    intro e; subst e; exact mem_activeVersions.mp (newest_mem hv)
  have asked_is : ∀ x, asked = some x → x = v := by
    intro x e; subst e; injection hv
  split at h
  · rename_i missing
    injection h with h
    subst h
    cases asked with
    | some x => rw [asked_is x rfl]; exact releaseOf_none missing
    | none =>
      obtain ⟨r, hr, e, _⟩ := active_if_none rfl
      exact absurd e (releaseOf_none missing r hr)
  rename_i r hr
  obtain ⟨mem, version⟩ := releaseOf_some hr
  have asked_unless_active : r.state ≠ .active → asked = some r.version := by
    intro inactive
    cases asked with
    | some x => rw [asked_is x rfl, version]
    | none =>
      obtain ⟨s, hs, e, active⟩ := active_if_none rfl
      rw [single r mem s hs (version.trans e.symm)] at inactive
      exact absurd active inactive
  split at h
  · rename_i state
    injection h with h; subst h
    exact ⟨r, mem, asked_unless_active (by simp [state]), state⟩
  · rename_i state
    injection h with h; subst h
    exact ⟨r, mem, asked_unless_active (by simp [state]), state⟩
  rename_i state
  split at h
  · rename_i hn
    injection h with h; subst h
    refine ⟨r, mem, state, fun x e => (asked_is x e) ▸ version, fun tc htc usable => ?_⟩
    have : tc.id ∈ usableToolchains r.toolchains := mem_usableToolchains.mpr ⟨tc, htc, rfl, usable⟩
    rw [newest_none hn] at this
    cases this
  · cases h

abbrev Acting := Option Standing → At → Asked → Act

/-- A file that rack did not put there is never replaced, and nothing else holds
an install back. -/
@[lungo_spec "lungo.state"]
def ReplacesOnlyItsOwn (d : Acting) : Prop :=
  ∀ standing place a, d standing place a = .refuse ↔ place = .other

/-- What is there stays only if it is what was asked for: that very version from
the registry, whole, with its command, with nothing in it revoked, and proved on this
computer where that is asked. A project's program, and one asked for anew, is
always built. -/
@[lungo_spec "lungo.state"]
def KeepsOnlyWhatIsAsked (d : Acting) : Prop :=
  ∀ standing place a, d standing place a = .keep →
    place = .ours ∧ a.anew = false ∧ a.project = false ∧
    ∃ s, standing = some s ∧ s.version = a.version ∧ s.published = true ∧ s.whole = true ∧
      s.revoked = false ∧ (a.prove = true → s.proved = true)

/-- Nothing is built again without a need. -/
@[lungo_spec "lungo.state"]
def BuildsOnlyAtNeed (d : Acting) : Prop :=
  ∀ s a, a.anew = false → a.project = false → s.meets a = true → d (some s) .ours a = .keep

@[lungo_claim "lungo.law" subject act spec ReplacesOnlyItsOwn]
theorem act_replaces_only_its_own : ReplacesOnlyItsOwn act := by
  intro standing place a
  unfold act
  constructor
  · intro h
    split at h
    · assumption
    · repeat' split at h
      all_goals cases h
  · intro h; simp [h]

@[lungo_claim "lungo.law" subject act spec KeepsOnlyWhatIsAsked]
theorem act_keeps_only_what_is_asked : KeepsOnlyWhatIsAsked act := by
  intro standing place a h
  unfold act at h
  split at h
  · cases h
  split at h
  · cases h
  rename_i plain
  split at h
  · cases h
  rename_i s
  split at h
  · rename_i meets
    simp only [Standing.meets, Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq, Bool.not_eq_true'] at meets plain
    obtain ⟨ours, ⟨⟨⟨version, published⟩, whole⟩, fine⟩, proved⟩ := meets
    simp only [not_or, Bool.not_eq_true] at plain
    refine ⟨ours, plain.1, plain.2, s, rfl, version, published, whole, fine, fun prove => ?_⟩
    rcases proved with p | p
    · exact p
    · rw [prove] at p; cases p
  · cases h

@[lungo_claim "lungo.law" subject act spec BuildsOnlyAtNeed]
theorem act_builds_only_at_need : BuildsOnlyAtNeed act := by
  intro s a anew project meets
  simp [act, anew, project, meets]

abbrev Removing := Folder → Bool

/-- A folder goes exactly when no command leads to it and nothing uses it: what
runs goes on, and nothing stays for good. -/
@[lungo_spec "lungo.state"]
def RemovesOnlyWhatIsDone (d : Removing) : Prop :=
  ∀ f, d f = true ↔ (f.current = false ∧ f.used = .idle)

@[lungo_claim "lungo.law" subject goes spec RemovesOnlyWhatIsDone]
theorem goes_only_what_is_done : RemovesOnlyWhatIsDone goes := by
  intro f; simp [goes]

/-- The signs are of a system where a program may run from the folder: one that
does not hide is seen, one that does is known to be there, and a system that
refuses to have files written that are being executed refuses it of this one. -/
structure Signs.Of (s : Signs) (running : Bool) : Prop where
  seenOrHidden : running = true → s.seen = true ∨ s.hidden = true
  refused : running = true → s.refuses = true → s.busy = true

abbrev Judging := Signs → Used

/-- A folder that a program runs from is never taken for idle, whether the program
hides or not, and whatever the system refuses. -/
@[lungo_spec "lungo.state"]
def NeverIdleWhileOneRuns (d : Judging) : Prop :=
  ∀ s running, s.Of running → d s = .idle → running = false

/-- What cannot be told is said only where it cannot: some process hides, and the
system does not refuse what would show it. So on others nothing stays for good. -/
@[lungo_spec "lungo.state"]
def UntoldOnlyWhereItIs (d : Judging) : Prop :=
  ∀ s, d s = .untold ↔ (s.seen = false ∧ s.busy = false ∧ s.refuses = false ∧ s.hidden = true)

@[lungo_claim "lungo.law" subject used spec NeverIdleWhileOneRuns]
theorem used_never_idle_while_one_runs : NeverIdleWhileOneRuns used := by
  intro s running h
  obtain ⟨a, b⟩ := h
  obtain ⟨seen, busy, refuses, hidden⟩ := s
  cases seen <;> cases busy <;> cases refuses <;> cases hidden <;> cases running <;> simp_all [used]

@[lungo_claim "lungo.law" subject used spec UntoldOnlyWhereItIs]
theorem used_untold_only_where_it_is : UntoldOnlyWhereItIs used := by
  intro s
  obtain ⟨seen, busy, refuses, hidden⟩ := s
  cases seen <;> cases busy <;> cases refuses <;> cases hidden <;> simp [used]

abbrev Building := Caller → Builder

/-- root builds nothing while a person is there to do it, and who is not root
puts nothing in the system's place. -/
@[lungo_spec "lungo.state"]
def RootBuildsOnlyAlone (d : Building) : Prop :=
  (∀ c, d c = .root ↔ c.root = true ∧ c.behind = false) ∧ (∀ c, d c = .nobody ↔ c.root = false)

@[lungo_claim "lungo.law" subject builder spec RootBuildsOnlyAlone]
theorem builder_root_builds_only_alone : RootBuildsOnlyAlone builder := by
  constructor <;> intro c <;> obtain ⟨root, behind⟩ := c <;> cases root <;> cases behind <;> simp [builder]

abbrev Leaving := Leave → Bool

/-- A profile is given exactly to a program that needs it on a system that keeps
it from others, and never where somebody other than root can write. -/
@[lungo_spec "lungo.state"]
def GivesLeaveOnlyWhereClosed (d : Leaving) : Prop :=
  ∀ l, d l = true ↔ l.needs = true ∧ l.restricts = true ∧ l.closed = true

@[lungo_claim "lungo.law" subject profiled spec GivesLeaveOnlyWhereClosed]
theorem profiled_only_where_closed : GivesLeaveOnlyWhereClosed profiled := by
  intro l; simp [profiled, and_assoc]

abbrev Finding := List (Option Status) → Bool

/-- A program counts as revoked exactly when the catalog has some part of it as
revoked. Yanked parts, and those that it does not list, do not count. -/
@[lungo_spec "lungo.state"]
def FindsWhatIsRevoked (d : Finding) : Prop :=
  ∀ parts, d parts = true ↔ some Status.revoked ∈ parts

@[lungo_claim "lungo.law" subject revoked spec FindsWhatIsRevoked]
theorem revoked_finds_what_is_revoked : FindsWhatIsRevoked revoked := by
  intro parts
  induction parts with
  | nil => simp [revoked]
  | cons a rest ih =>
    simp only [revoked, Bool.or_eq_true, decide_eq_true_eq, List.mem_cons, ih]
    exact or_congr ⟨Eq.symm, Eq.symm⟩ Iff.rfl

abbrev Telling := Bool → Bool → Nat → Nat → Bool × Nat

/-- It is said only to a person who reads it, and only where something was
revoked. -/
@[lungo_spec "lungo.state"]
def TellsOnlyWhatIsSo (d : Telling) : Prop :=
  ∀ reads found toldAt now, (d reads found toldAt now).1 = true → reads = true ∧ found = true

/-- Once it is said, it is not said again for a day, unless the clock is set
back. -/
@[lungo_spec "lungo.state"]
def TellsOnceADay (d : Telling) : Prop :=
  ∀ reads found toldAt now reads' found' later, (d reads found toldAt now).1 = true →
    now ≤ later → later < now + SelfUpdate.interval →
    (d reads' found' (d reads found toldAt now).2 later).1 = false

/-- After a day it is said again, for as long as it is so. -/
@[lungo_spec "lungo.state"]
def KeepsTelling (d : Telling) : Prop :=
  ∀ toldAt now, toldAt + SelfUpdate.interval ≤ now → d true true toldAt now = (true, now)

/-- What was not said is not remembered as said. -/
@[lungo_spec "lungo.state"]
def RemembersOnlyWhatItSaid (d : Telling) : Prop :=
  ∀ reads found toldAt now, (d reads found toldAt now).1 = false → (d reads found toldAt now).2 = toldAt

@[lungo_claim "lungo.law" subject tell spec TellsOnlyWhatIsSo]
theorem tell_only_what_is_so : TellsOnlyWhatIsSo tell := by
  intro reads found toldAt now h
  unfold tell at h
  split at h
  · rename_i c; simp only [Bool.and_eq_true] at c; exact c.1
  · cases h

@[lungo_claim "lungo.law" subject tell spec TellsOnceADay]
theorem tell_once_a_day : TellsOnceADay tell := by
  intro reads found toldAt now reads' found' later h from_ until_
  have said : tell reads found toldAt now = (true, now) := by
    unfold tell at h ⊢
    split at h
    · rename_i c; simp [c]
    · cases h
  rw [said]
  have : SelfUpdate.elapsed now later = false := by
    simp only [SelfUpdate.elapsed, Bool.or_eq_false_iff, decide_eq_false_iff_not]
    omega
  simp [tell, this]

@[lungo_claim "lungo.law" subject tell spec KeepsTelling]
theorem tell_keeps_telling : KeepsTelling tell := by
  intro toldAt now late
  simp [tell, SelfUpdate.elapsed, late]

@[lungo_claim "lungo.law" subject tell spec RemembersOnlyWhatItSaid]
theorem tell_remembers_only_what_it_said : RemembersOnlyWhatItSaid tell := by
  intro reads found toldAt now h
  unfold tell at h ⊢
  split
  · rename_i c; simp [c] at h
  · rfl

end Rack.Programs
