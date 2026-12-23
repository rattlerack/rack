/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack's decisions about how a command speaks guarantee, proved, and
registered with lungo as claims about `canAsk`, `form`, `settle`, `colour`,
`worthTelling`, `interrupt` and `outcome`.
-/
import Lungo
import RackFormal.Terminal

namespace Rack.Terminal

abbrev AskDecision := Place → Asked → Bool

/-- A question is asked only of a person at a terminal: never with `--json` or
`--no-input`, in CI, in the background, on a terminal whose cursor cannot be
moved, or when stdin or stderr is not a terminal. -/
@[lungo_spec "lungo.state"]
def AsksOnlyAPerson (d : AskDecision) : Prop :=
  ∀ p a, d p a = true ↔
    (p.stdinTerminal = true ∧ p.stderrTerminal = true ∧ p.background = false ∧
      p.dumb = false ∧ p.ci = false ∧ a.json = false ∧ a.noInput = false)

@[lungo_claim "lungo.law" subject canAsk spec AsksOnlyAPerson]
theorem canAsk_asks_only_a_person : AsksOnlyAPerson canAsk := by
  intro p a
  obtain ⟨i, e, b, c, d⟩ := p
  obtain ⟨g, q, v, j, n⟩ := a
  cases i <;> cases e <;> cases b <;> cases c <;> cases d <;> cases j <;> cases n <;>
    simp [canAsk, canDraw]

abbrev FormDecision := Place → Asked → Form

/-- A live view is drawn only where one can be. -/
@[lungo_spec "lungo.state"]
def DrawsOnlyWhereItCan (d : FormDecision) : Prop :=
  ∀ p a, d p a = .live → (p.stdinTerminal = true ∧ p.stderrTerminal = true ∧
    p.background = false ∧ p.dumb = false ∧ a.json = false)

/-- A program that asks for records gets records or the answer, never prose. -/
@[lungo_spec "lungo.state"]
def AProgramGetsRecords (d : FormDecision) : Prop :=
  ∀ p a, a.json = true → d p a = .records ∨ d p a = .answer ∨ ∃ why, d p a = .refused why

/-- A person never gets records unasked. -/
@[lungo_spec "lungo.state"]
def RecordsOnlyWhenAsked (d : FormDecision) : Prop :=
  ∀ p a, (d p a = .records ∨ d p a = .answer) → a.json = true

/-- With no flag of its own, no place is refused. -/
@[lungo_spec "lungo.state"]
def AutoIsNeverRefused (d : FormDecision) : Prop :=
  ∀ p a, a.progress = .auto → (a.quiet && a.verbose) = false → ∀ why, d p a ≠ .refused why

@[lungo_claim "lungo.law" subject form spec DrawsOnlyWhereItCan]
theorem form_draws_only_where_it_can : DrawsOnlyWhereItCan form := by
  intro p a
  obtain ⟨i, e, b, c, d⟩ := p
  obtain ⟨g, q, v, j, n⟩ := a
  cases i <;> cases e <;> cases b <;> cases c <;> cases d <;> cases g <;> cases q <;> cases v <;>
    cases j <;> cases n <;> simp [form, canAsk, canDraw]

@[lungo_claim "lungo.law" subject form spec AProgramGetsRecords]
theorem form_a_program_gets_records : AProgramGetsRecords form := by
  intro p a h
  obtain ⟨g, q, v, j, n⟩ := a
  cases h
  cases g <;> cases q <;> cases v <;> simp [form]

@[lungo_claim "lungo.law" subject form spec RecordsOnlyWhenAsked]
theorem form_records_only_when_asked : RecordsOnlyWhenAsked form := by
  intro p a h
  obtain ⟨i, e, b, c, d⟩ := p
  obtain ⟨g, q, v, j, n⟩ := a
  cases j
  · exfalso
    revert h
    cases i <;> cases e <;> cases b <;> cases c <;> cases d <;> cases g <;> cases q <;> cases v <;>
      cases n <;> simp [form, canAsk, canDraw]
  · rfl

@[lungo_claim "lungo.law" subject form spec AutoIsNeverRefused]
theorem form_auto_is_never_refused : AutoIsNeverRefused form := by
  intro p a hp hq why
  obtain ⟨i, e, b, c, d⟩ := p
  obtain ⟨g, q, v, j, n⟩ := a
  cases hp
  revert hq
  cases i <;> cases e <;> cases b <;> cases c <;> cases d <;> cases q <;> cases v <;>
    cases j <;> cases n <;> simp [form, canAsk, canDraw]

abbrev SettleDecision := Bool → Bool → Ways → Settled

/-- Nobody is asked where nobody can answer. -/
@[lungo_spec "lungo.state"]
def AsksOnlyWhereItMay (d : SettleDecision) : Prop :=
  ∀ asks takes w, d asks takes w = .ask → asks = true

/-- Only what is the one way, and may be taken, is taken unasked. -/
@[lungo_spec "lungo.state"]
def TakesOnlyTheOneWay (d : SettleDecision) : Prop :=
  ∀ asks takes w, d asks takes w = .take ↔ (w = .one ∧ takes = true)

@[lungo_claim "lungo.law" subject settle spec AsksOnlyWhereItMay]
theorem settle_asks_only_where_it_may : AsksOnlyWhereItMay settle := by
  intro asks takes w
  cases asks <;> cases takes <;> cases w <;> simp [settle]

@[lungo_claim "lungo.law" subject settle spec TakesOnlyTheOneWay]
theorem settle_takes_only_the_one_way : TakesOnlyTheOneWay settle := by
  intro asks takes w
  cases asks <;> cases takes <;> cases w <;> simp [settle]

abbrev ColourDecision := ColorChoice → Stream → Bool

/-- What a program reads is never coloured, whatever the flag. -/
@[lungo_spec "lungo.state"]
def NeverColoursAResult (d : ColourDecision) : Prop :=
  ∀ c s, s.machine = true → d c s = false

/-- Left to itself, rack colours only a terminal that can show it, whose user
has not said no. -/
@[lungo_spec "lungo.state"]
def ColoursOnlyAWillingTerminal (d : ColourDecision) : Prop :=
  ∀ s, d .auto s = true ↔
    (s.machine = false ∧ s.terminal = true ∧ s.dumb = false ∧ s.noColor = false)

@[lungo_claim "lungo.law" subject colour spec NeverColoursAResult]
theorem colour_never_colours_a_result : NeverColoursAResult colour := by
  intro c s h
  simp [colour, h]

@[lungo_claim "lungo.law" subject colour spec ColoursOnlyAWillingTerminal]
theorem colour_colours_only_a_willing_terminal : ColoursOnlyAWillingTerminal colour := by
  intro s
  obtain ⟨t, d, n, m⟩ := s
  cases t <;> cases d <;> cases n <;> cases m <;> simp [colour]

abbrev TellDecision := Nat → Bool → Bool → Nat → Nat → Bool

/-- Without `-v`, a step's progress is told no more often than it may be. -/
@[lungo_spec "lungo.state"]
def ToldApart (d : TellDecision) : Prop :=
  ∀ every new last now, d every false new last now = true → last + every ≤ now

/-- A step that goes on is told of again: silence never outlasts the interval
once there is progress. -/
@[lungo_spec "lungo.state"]
def SilenceEnds (d : TellDecision) : Prop :=
  ∀ every verbose new last now, last + every ≤ now → d every verbose new last now = true

/-- With `-v`, each new thing a step works on is told. -/
@[lungo_spec "lungo.state"]
def VerboseTellsEach (d : TellDecision) : Prop :=
  ∀ every last now, d every true true last now = true

@[lungo_claim "lungo.law" subject worthTelling spec ToldApart]
theorem worthTelling_told_apart : ToldApart worthTelling := by
  intro every new last now h
  simpa [worthTelling] using h

@[lungo_claim "lungo.law" subject worthTelling spec SilenceEnds]
theorem worthTelling_silence_ends : SilenceEnds worthTelling := by
  intro every verbose new last now h
  simp [worthTelling, h]

@[lungo_claim "lungo.law" subject worthTelling spec VerboseTellsEach]
theorem worthTelling_verbose_tells_each : VerboseTellsEach worthTelling := by
  intro every last now
  simp [worthTelling]

abbrev InterruptStep := Phase → Act × Phase

/-- The first interrupt cancels, and every later one ends rack at once. -/
@[lungo_spec "lungo.state"]
def CancelsThenEnds (d : InterruptStep) : Prop :=
  (d .running).1 = .cancel ∧ (d (d .running).2).1 = .endNow ∧
    (d (d (d .running).2).2).1 = .endNow

@[lungo_claim "lungo.law" subject interrupt spec CancelsThenEnds]
theorem interrupt_cancels_then_ends : CancelsThenEnds interrupt := by
  simp [CancelsThenEnds, interrupt]

abbrev OutcomeDecision := Phase → Bool → Outcome

/-- Only an interrupted command is reported cancelled, and finished work never
is. -/
@[lungo_spec "lungo.state"]
def CancelledOnlyWhenInterrupted (d : OutcomeDecision) : Prop :=
  ∀ p finished, d p finished = .cancelled ↔ (p = .cancelling ∧ finished = false)

/-- Success is reported exactly for finished work. -/
@[lungo_spec "lungo.state"]
def SucceedsExactlyWhenFinished (d : OutcomeDecision) : Prop :=
  ∀ p finished, d p finished = .succeeded ↔ finished = true

@[lungo_claim "lungo.law" subject outcome spec CancelledOnlyWhenInterrupted]
theorem outcome_cancelled_only_when_interrupted : CancelledOnlyWhenInterrupted outcome := by
  intro p finished
  cases p <;> cases finished <;> simp [outcome]

@[lungo_claim "lungo.law" subject outcome spec SucceedsExactlyWhenFinished]
theorem outcome_succeeds_exactly_when_finished : SucceedsExactlyWhenFinished outcome := by
  intro p finished
  cases p <;> cases finished <;> simp [outcome]

end Rack.Terminal
