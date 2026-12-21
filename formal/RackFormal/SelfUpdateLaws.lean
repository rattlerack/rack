/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack's decisions about its own releases guarantee, proved, and registered
with lungo as claims about `start`, `tell` and `decideUpdate`.
-/
import Lungo
import RackFormal.SelfUpdate
import RackFormal.ProjectLaws

namespace Rack.SelfUpdate

open Rack.Project (Version)

/-! ## Lemmas -/

theorem allowed_iff (s : Setting) :
    allowed s = true ↔ s.released = true ∧ s.ci = false ∧ s.off = false ∧ s.looks = true := by
  obtain ⟨r, c, o, l⟩ := s
  cases r <;> cases c <;> cases o <;> cases l <;> simp [allowed]

theorem elapsed_within {since now : Nat} (h₁ : since ≤ now) (h₂ : now < since + interval) :
    elapsed since now = false := by
  simp only [elapsed, Bool.or_eq_false_iff, decide_eq_false_iff_not]
  omega

/-- The type of a command's decision to start a check. -/
abbrev Starting := Setting → State → Nat → Bool × State

/-- A check starts only from a released rack, never in CI, never when turned
off, and only after a command that may look. -/
@[lungo_spec "lungo.state"]
def StartsOnlyWhenAllowed (f : Starting) : Prop :=
  ∀ s st now, (f s st now).1 = true → s.released = true ∧ s.ci = false ∧ s.off = false ∧ s.looks = true

/-- Once a check started, no command within a day of it starts another. -/
@[lungo_spec "lungo.state"]
def StartsOnceADay (f : Starting) : Prop :=
  ∀ s s' st now later, (f s st now).1 = true → now ≤ later → later < now + interval →
    (f s' (f s st now).2 later).1 = false

/-- Where checks are allowed, one starts a day after the last. -/
@[lungo_spec "lungo.state"]
def StartsWhenDue (f : Starting) : Prop :=
  ∀ s st now, allowed s = true → st.checkedAt + interval ≤ now → (f s st now).1 = true

/-- Starting a check forgets neither the release found nor when it was told. -/
@[lungo_spec "lungo.state"]
def StartKeepsWhatWasFound (f : Starting) : Prop :=
  ∀ s st now, (f s st now).2.latest = st.latest ∧ (f s st now).2.notifiedAt = st.notifiedAt

@[lungo_claim "lungo.law" subject start spec StartsOnlyWhenAllowed]
theorem start_only_when_allowed : StartsOnlyWhenAllowed start := by
  intro s st now h
  unfold start at h
  split at h
  · next hc =>
    simp only [Bool.and_eq_true] at hc
    exact (allowed_iff s).mp hc.1
  · simp at h

@[lungo_claim "lungo.law" subject start spec StartsOnceADay]
theorem start_once_a_day : StartsOnceADay start := by
  intro s s' st now later h h₁ h₂
  have hs : (start s st now).2.checkedAt = now := by
    unfold start at h ⊢
    split at h
    · next hc => simp [hc]
    · simp at h
  have he : elapsed (start s st now).2.checkedAt later = false := by
    rw [hs]; exact elapsed_within h₁ h₂
  generalize (start s st now).2 = t at he
  simp [start, he]

@[lungo_claim "lungo.law" subject start spec StartsWhenDue]
theorem start_when_due : StartsWhenDue start := by
  intro s st now ha hd
  simp [start, ha, elapsed, hd]

@[lungo_claim "lungo.law" subject start spec StartKeepsWhatWasFound]
theorem start_keeps_what_was_found : StartKeepsWhatWasFound start := by
  intro s st now
  unfold start
  split <;> exact ⟨rfl, rfl⟩

/-- The type of a command's decision to tell a newer release. -/
abbrev Telling := Setting → State → Version → Nat → Option Version × State

/-- What is told is the release the last check found, it is newer than the
rack that runs, and it is told only where checks are allowed. -/
@[lungo_spec "lungo.state"]
def TellsOnlyANewerRelease (f : Telling) : Prop :=
  ∀ s st current now v, (f s st current now).1 = some v →
    st.latest = some v ∧ v.le current = false ∧ allowed s = true

/-- Once a release was told, no command within a day of it tells another. -/
@[lungo_spec "lungo.state"]
def TellsOnceADay (f : Telling) : Prop :=
  ∀ s s' st current current' now later v, (f s st current now).1 = some v → now ≤ later →
    later < now + interval → (f s' (f s st current now).2 current' later).1 = none

theorem tell_some {s : Setting} {st : State} {current : Version} {now : Nat} {v : Version}
    (h : (tell s st current now).1 = some v) :
    st.latest = some v ∧ allowed s = true ∧ newer v current = true ∧
      (tell s st current now).2 = { st with notifiedAt := now } := by
  unfold tell at h ⊢
  cases hl : st.latest with
  | none => simp [hl] at h
  | some w =>
    simp only [hl] at h ⊢
    split at h
    · next hc =>
      simp only [Bool.and_eq_true] at hc
      simp only [Option.some.injEq] at h
      subst h
      simp [hc.1.1, hc.1.2, hc.2]
    · simp at h

@[lungo_claim "lungo.law" subject tell spec TellsOnlyANewerRelease]
theorem tell_only_a_newer_release : TellsOnlyANewerRelease tell := by
  intro s st current now v h
  obtain ⟨hl, ha, hn, _⟩ := tell_some h
  exact ⟨hl, by simpa [newer] using hn, ha⟩

@[lungo_claim "lungo.law" subject tell spec TellsOnceADay]
theorem tell_once_a_day : TellsOnceADay tell := by
  intro s s' st current current' now later v h h₁ h₂
  obtain ⟨hl, _, _, hs⟩ := tell_some h
  rw [hs]
  have he : elapsed now later = false := elapsed_within h₁ h₂
  simp [tell, hl, he]

/-- The type of an update's decision. -/
abbrev Updating := Version → Version → UpdateVerdict

/-- An update installs a release exactly when it is newer than the rack that
runs: a registry that serves an older signed manifest never takes rack back. -/
@[lungo_spec "lungo.state"]
def InstallsOnlyNewer (f : Updating) : Prop :=
  ∀ current published, f current published = .install ↔ published.le current = false

@[lungo_claim "lungo.law" subject decideUpdate spec InstallsOnlyNewer]
theorem decideUpdate_installs_only_newer : InstallsOnlyNewer decideUpdate := by
  intro current published
  unfold decideUpdate newer
  cases published.le current <;> simp

end Rack.SelfUpdate
