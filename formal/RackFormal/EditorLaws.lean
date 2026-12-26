/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack lsp's decisions guarantee, proved, and registered with lungo as
claims about `step`, `shown`, `panel` and `start`.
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

/-- The type of the decision about what the panel says. -/
abbrev Saying := PanelFacts → Says

/-- That no goal is open is said exactly after a check that passed, of texts
that nobody edited since. -/
@[lungo_spec "lungo.state"]
def NoOpenGoalOnlyAfterAPass (s : Saying) : Prop :=
  ∀ f, s f = .noOpenGoal ↔ (f.checked = true ∧ f.answer = .passed ∧ f.current = true)

/-- A goal that the check listed is shown, whatever else it found. -/
@[lungo_spec "lungo.state"]
def ListedGoalsAreShown (s : Saying) : Prop :=
  ∀ f, f.checked = true → f.answer = .failed → f.reached = true →
    f.listed = true → s f = .openGoals

/-- The type of the decision about the start of a proof. -/
abbrev Starting := StartFacts → Start

/-- Whether it writes into proofs/. -/
def Start.writes : Start → Bool
  | .writeNewFile | .writeBelowHeader | .writeWithHeader => true
  | _ => false

/-- Nothing is written where the goal has an answer, nor anything but the text
that rack knows, for the function that the check read. -/
@[lungo_spec "lungo.state"]
def WritesOnlyAMissingAnswer (s : Starting) : Prop :=
  ∀ f, (s f).writes = true → f.answered = false ∧ f.known = true ∧ f.asRead = true

/-- Declarations that take no target never come to take one, and a file is made
only where there is none. -/
@[lungo_spec "lungo.state"]
def KeepsWhatIsThere (s : Starting) : Prop :=
  ∀ f, (f.file = .declares → (s f).writes = false) ∧
    (s f = .writeWithHeader → f.file = .onlyImports) ∧
    (s f = .writeNewFile → f.file = .absent)

@[lungo_claim "lungo.law" subject panel spec NoOpenGoalOnlyAfterAPass]
theorem panel_no_open_goal_only_after_a_pass : NoOpenGoalOnlyAfterAPass panel := by
  intro f
  obtain ⟨c, a, r, k, l, p, u⟩ := f
  cases c <;> cases a <;> cases r <;> cases k <;> cases l <;> cases p <;> cases u <;> simp [panel]

@[lungo_claim "lungo.law" subject panel spec ListedGoalsAreShown]
theorem panel_listed_goals_are_shown : ListedGoalsAreShown panel := by
  intro f hc ha hr hl
  simp [panel, hc, ha, hr, hl]

@[lungo_claim "lungo.law" subject start spec WritesOnlyAMissingAnswer]
theorem start_writes_only_a_missing_answer : WritesOnlyAMissingAnswer start := by
  intro f
  obtain ⟨a, k, r, l⟩ := f
  cases a <;> cases k <;> cases r <;> cases l <;> simp [start, Start.writes]

@[lungo_claim "lungo.law" subject start spec KeepsWhatIsThere]
theorem start_keeps_what_is_there : KeepsWhatIsThere start := by
  intro f
  obtain ⟨a, k, r, l⟩ := f
  cases a <;> cases k <;> cases r <;> cases l <;> simp [start, Start.writes]

end Rack.Editor
