/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack lsp's decisions about rattle-names guarantee, proved, and registered
with lungo as claims about `shown`, `step` and `asks`.
-/
import Lungo
import RackFormal.Types

namespace Rack.Types

abbrev Showing := Facts → Shown
abbrev Living := Life → Event → Step
abbrev Asking := Life → Bool → Bool → Bool

/-- Nothing of the program's is shown unless it is of the lock's toolchain and
its answer is about the text that the editor has. -/
@[lungo_spec "lungo.state"]
def OnlyWhatFits (s : Showing) : Prop :=
  ∀ f, (s f).type = true ∨ (s f).item = .ofProgram →
    f.program = .says ∧ f.fits = true ∧ f.current = true

/-- What rests on headers from before an error is shown with those words, and
they are said of nothing else. -/
@[lungo_spec "lungo.state"]
def SaysWhenBefore (s : Showing) : Prop :=
  ∀ f, (s f).saysBefore = true ↔ ((s f).type = true ∧ f.headersNow = false)

/-- An answer that read what has changed since those headers is not shown. -/
@[lungo_spec "lungo.state"]
def NoDoubt (s : Showing) : Prop :=
  ∀ f, f.headersNow = false → f.doubt = true →
    (s f).type = false ∧ (s f).item ≠ .ofProgram

/-- Whatever the program says, an item that the names settle is the one shown. -/
@[lungo_spec "lungo.state"]
def NamesStand (s : Showing) : Prop :=
  ∀ f, f.names = .settled → (s f).item = .ofNames

/-- Without the program, hover shows just what the names say. -/
@[lungo_spec "lungo.state"]
def NamesAlone (s : Showing) : Prop :=
  ∀ f, f.program = .nothing →
    s f = ⟨if f.names = .settled then .ofNames else .none, false, false, false⟩

/-- A type is shown beside an item only if both are the program's, or if the two
agree on the item; and where they do not, the log says so. -/
@[lungo_spec "lungo.state"]
def TypeIsTheItems (s : Showing) : Prop :=
  ∀ f, f.names = .settled →
    ((s f).type = true → f.agrees = true) ∧
    ((s f).logs = true ↔ usable f = true ∧ f.agrees = false)

@[lungo_claim "lungo.law" subject shown spec OnlyWhatFits]
theorem shown_only_what_fits : OnlyWhatFits shown := by
  rintro ⟨n, p, a, b, c, d, e⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec SaysWhenBefore]
theorem shown_says_when_before : SaysWhenBefore shown := by
  rintro ⟨n, p, a, b, c, d, e⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec NoDoubt]
theorem shown_no_doubt : NoDoubt shown := by
  rintro ⟨n, p, a, b, c, d, e⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec NamesStand]
theorem shown_names_stand : NamesStand shown := by
  rintro ⟨n, p, a, b, c, d, e⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec NamesAlone]
theorem shown_names_alone : NamesAlone shown := by
  rintro ⟨n, p, a, b, c, d, e⟩
  cases n <;> cases p <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec TypeIsTheItems]
theorem shown_type_is_the_items : TypeIsTheItems shown := by
  rintro ⟨n, p, a, b, c, d, e⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

/-- The life and how often the log was told, after `events`. -/
def after (s : Living) : List Event → Life × Nat → Life × Nat
  | [], at_ => at_
  | e :: rest, (l, told) => after s rest ((s l e).life, told + (s l e).tells.toNat)

/-- However it ends, the log is told once each time that it is left alone, and
of nothing else: until a file is saved, more ends say nothing more. -/
@[lungo_spec "lungo.state"]
def TellsOnce (s : Living) : Prop :=
  (∀ l e, (s l e).tells = true ↔ l = .on ∧ (s l e).life = .off) ∧
  ∀ ends : List Nat, (after s (ends.map .ended) (.on, 0)).2 ≤ 1

/-- A save brings it back, and only too many ends in a minute turn it off. -/
@[lungo_spec "lungo.state"]
def SaveBringsBack (s : Living) : Prop :=
  (∀ l, (s l .saved).life = .on) ∧
  ∀ n, (s .on (.ended n)).life = .off ↔ tooMany ≤ n

theorem after_off (ends : List Nat) : ∀ told, after step (ends.map .ended) (.off, told) = (.off, told) := by
  induction ends with
  | nil => intro told; rfl
  | cons n rest ih => intro told; simpa [after, step] using ih told

@[lungo_claim "lungo.law" subject step spec TellsOnce]
theorem step_tells_once : TellsOnce step := by
  constructor
  · intro l e
    cases l <;> cases e <;> simp [step] <;> split <;> simp
  · intro ends
    suffices h : ∀ told, (after step (ends.map .ended) (.on, told)).2 ≤ told + 1 by simpa using h 0
    induction ends with
    | nil => intro told; simp [after]
    | cons n rest ih =>
      intro told
      by_cases h : n < tooMany
      · simpa [after, step, h] using ih told
      · simp [after, step, h, after_off]

@[lungo_claim "lungo.law" subject step spec SaveBringsBack]
theorem step_save_brings_back : SaveBringsBack step := by
  constructor
  · intro l; cases l <;> rfl
  · intro n
    by_cases h : n < tooMany
    · simp [step, h]
    · simp [step, h]; omega

/-- It is never asked about a text that ended it, while it is left alone, or
when it is not the lock's toolchain's. -/
@[lungo_spec "lungo.state"]
def AsksOnlyWhatIsSafe (a : Asking) : Prop :=
  ∀ l fits endedOnThis, a l fits endedOnThis = true ↔
    l = .on ∧ fits = true ∧ endedOnThis = false

@[lungo_claim "lungo.law" subject asks spec AsksOnlyWhatIsSafe]
theorem asks_only_what_is_safe : AsksOnlyWhatIsSafe asks := by
  intro l fits endedOnThis
  cases l <;> cases fits <;> cases endedOnThis <;> simp [asks]

end Rack.Types
