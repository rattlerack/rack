/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack lsp's decisions guarantee, proved, and registered with lungo as
claims about `step` and `shown`.
-/
import Lungo
import RackFormal.Editor

namespace Rack.Editor

/-- The type of the decision about checks. -/
abbrev Stepping := Checks → Event → Step

/-- A check starts only where none runs: when one is asked for while idle, or
when the one before it has ended. -/
@[lungo_spec "lungo.state"]
def OneAtATime (s : Stepping) : Prop :=
  ∀ c e, (s c e).starts = true → (c = .idle ∧ e = .asked) ∨ e = .ended

/-- Whether the latest check to start did so at or after the latest request,
after one more event. -/
def currentAfter (s : Stepping) (c : Checks) (current : Bool) (e : Event) : Bool :=
  (s c e).starts || (current && e != .asked)

/-- The checks and `current` after `events`. -/
def after (s : Stepping) : List Event → Checks × Bool → Checks × Bool
  | [], at_ => at_
  | e :: rest, (c, current) => after s rest ((s c e).checks, currentAfter s c current e)

/-- However saves and checks fall together, the last request is met by a check
that began no earlier, unless one is still to follow: none is lost, and rack
lsp is never idle on an answer about older files. -/
@[lungo_spec "lungo.state"]
def NoRequestIsLost (s : Stepping) : Prop :=
  ∀ events, (after s events (.idle, true)).2 = true ∨
    (after s events (.idle, true)).1 = .runningThenAgain

theorem after_keeps (events : List Event) : ∀ c current,
    (current = true ∨ c = .runningThenAgain) →
    (after step events (c, current)).2 = true ∨
      (after step events (c, current)).1 = .runningThenAgain := by
  induction events with
  | nil => intro c current h; exact h
  | cons e rest ih =>
    intro c current h
    apply ih
    cases c <;> cases e <;> cases current <;> simp_all [step, currentAfter]

@[lungo_claim "lungo.law" subject step spec OneAtATime]
theorem step_one_at_a_time : OneAtATime step := by
  intro c e
  cases c <;> cases e <;> simp [step]

@[lungo_claim "lungo.law" subject step spec NoRequestIsLost]
theorem step_no_request_is_lost : NoRequestIsLost step := by
  intro events
  exact after_keeps events .idle true (Or.inl rfl)

/-- The type of the decision about what a file shows. -/
abbrev Showing := Answer → FileFacts → Shown

/-- A file is shown free of faults and notices only when its very text was
read by a check that found none in it. -/
@[lungo_spec "lungo.state"]
def CleanOnlyWhenChecked (s : Showing) : Prop :=
  ∀ a f, s a f = ⟨false, .clear⟩ →
    f.asRead = true ∧ (a = .passed ∨ (a = .failed ∧ f.faulty = false ∧ f.reached = true))

/-- Where rack could not check a file, or did not get to it, it says so, edited
or not; and once it did, it does not any more. -/
@[lungo_spec "lungo.state"]
def NoticeExactlyWhenNotChecked (s : Showing) : Prop :=
  ∀ a f, (s a f).notice = true ↔ (a = .notChecked ∨ (a = .failed ∧ f.reached = false))

/-- Faults are put only on the text they were found in. -/
@[lungo_spec "lungo.state"]
def FaultsOnlyOnTheTextRead (s : Showing) : Prop :=
  ∀ a f, (s a f).faults = .replace →
    a = .failed ∧ f.asRead = true ∧ f.faulty = true ∧ f.reached = true

/-- Mended faults go: a check that passes leaves none on a text it read. -/
@[lungo_spec "lungo.state"]
def MendedFaultsGo (s : Showing) : Prop :=
  ∀ f, f.asRead = true → s .passed f = ⟨false, .clear⟩

@[lungo_claim "lungo.law" subject shown spec CleanOnlyWhenChecked]
theorem shown_clean_only_when_checked : CleanOnlyWhenChecked shown := by
  intro a f
  obtain ⟨r, y, g⟩ := f
  cases a <;> cases r <;> cases y <;> cases g <;> simp [shown]

@[lungo_claim "lungo.law" subject shown spec NoticeExactlyWhenNotChecked]
theorem shown_notice_exactly_when_not_checked : NoticeExactlyWhenNotChecked shown := by
  intro a f
  obtain ⟨r, y, g⟩ := f
  cases a <;> cases r <;> cases y <;> cases g <;> simp [shown]

@[lungo_claim "lungo.law" subject shown spec FaultsOnlyOnTheTextRead]
theorem shown_faults_only_on_the_text_read : FaultsOnlyOnTheTextRead shown := by
  intro a f
  obtain ⟨r, y, g⟩ := f
  cases a <;> cases r <;> cases y <;> cases g <;> simp [shown]

@[lungo_claim "lungo.law" subject shown spec MendedFaultsGo]
theorem shown_mended_faults_go : MendedFaultsGo shown := by
  intro f h
  simp [shown, h]

end Rack.Editor
