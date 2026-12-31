/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack lsp's decisions about rattle-names guarantee, proved, and registered
with lungo as claims about `shown`, `offered`, `whole`, `turn`, `step` and `put`.
-/
import Lungo
import RackFormal.Types

namespace Rack.Types

abbrev Showing := Facts → Shown
abbrev Offering := Heard → Candidate → Offered
abbrev Turning := Asked → Wait → Comes → Turn
abbrev Living := Life → Event → Step
abbrev Putting := Asking → Put

/-- Nothing of the program's is shown unless it is of the lock's toolchain and
its answer is about the text that the editor has. -/
@[lungo_spec "lungo.state"]
def OnlyWhatFits (s : Showing) : Prop :=
  ∀ f, (s f).type = true ∨ (s f).item = .ofProgram →
    f.heard.program = .says ∧ f.heard.fits = true ∧ f.heard.current = true

/-- What rests on headers from before an error is shown with those words, and
they are said of nothing else. -/
@[lungo_spec "lungo.state"]
def SaysWhenBefore (s : Showing) : Prop :=
  ∀ f, (s f).saysBefore = true ↔ ((s f).type = true ∧ f.heard.headersNow = false)

/-- An answer that read what has changed since those headers is not shown. -/
@[lungo_spec "lungo.state"]
def NoDoubt (s : Showing) : Prop :=
  ∀ f, f.heard.headersNow = false → f.heard.doubt = true →
    (s f).type = false ∧ (s f).item ≠ .ofProgram

/-- Whatever the program says, an item that the names settle is the one shown. -/
@[lungo_spec "lungo.state"]
def NamesStand (s : Showing) : Prop :=
  ∀ f, f.names = .settled → (s f).item = .ofNames

/-- Without the program, hover shows just what the names say. -/
@[lungo_spec "lungo.state"]
def NamesAlone (s : Showing) : Prop :=
  ∀ f, f.heard.program = .nothing →
    s f = ⟨if f.names = .settled then .ofNames else .none, false, false, false, f.coming⟩

/-- A type is shown beside an item only if both are the program's, or if the two
agree on the item; and where they do not, the log says so. -/
@[lungo_spec "lungo.state"]
def TypeIsTheItems (s : Showing) : Prop :=
  ∀ f, f.names = .settled →
    ((s f).type = true → f.agrees = true) ∧
    ((s f).logs = true ↔ usable f.heard = true ∧ f.agrees = false)

/-- A type is said to be on its way only where none is shown and the program was
not asked yet, and always there. -/
@[lungo_spec "lungo.state"]
def SaysWhenComing (s : Showing) : Prop :=
  ∀ f, (s f).saysComing = true ↔ f.coming = true ∧ usable f.heard = false

@[lungo_claim "lungo.law" subject shown spec OnlyWhatFits]
theorem shown_only_what_fits : OnlyWhatFits shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec SaysWhenBefore]
theorem shown_says_when_before : SaysWhenBefore shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec NoDoubt]
theorem shown_no_doubt : NoDoubt shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec NamesStand]
theorem shown_names_stand : NamesStand shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec NamesAlone]
theorem shown_names_alone : NamesAlone shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec TypeIsTheItems]
theorem shown_type_is_the_items : TypeIsTheItems shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

@[lungo_claim "lungo.law" subject shown spec SaysWhenComing]
theorem shown_says_when_coming : SaysWhenComing shown := by
  rintro ⟨n, ⟨p, a, b, c, d⟩, e, g⟩
  cases n <;> cases p <;> cases a <;> cases b <;> cases c <;> cases d <;> cases e <;> simp [shown, usable]

/-- Where the program's list may be used, only what it has is offered, but for
macros: no other name is offered beside it, whatever the source says. -/
@[lungo_spec "lungo.state"]
def ProgramDecides (o : Offering) : Prop :=
  ∀ h c, usable h = true → c.isMacro = false →
    ((o h c).offer = .no ↔ c.listed = .notListed)

/-- A list that may not be used changes nothing: what is offered is what the
source alone offers. -/
@[lungo_spec "lungo.state"]
def SourceAlone (o : Offering) : Prop :=
  ∀ h c, usable h = false →
    o h c = ⟨if c.names = .settled then .yes else .no, false⟩

/-- Nothing is offered on nobody's word: the program lists it, or the source
settles it. -/
@[lungo_spec "lungo.state"]
def OnSomeWord (o : Offering) : Prop :=
  ∀ h c, (o h c).offer ≠ .no →
    (usable h = true ∧ c.listed ≠ .notListed) ∨ c.names = .settled

/-- A macro that the source settles is offered, whatever the program says. -/
@[lungo_spec "lungo.state"]
def MacrosStand (o : Offering) : Prop :=
  ∀ h c, c.isMacro = true → c.names = .settled → (o h c).offer ≠ .no

/-- What lacks a `mut` is offered with those words, and nothing else is. -/
@[lungo_spec "lungo.state"]
def SaysWhatLacks (o : Offering) : Prop :=
  ∀ h c, (o h c).offer = .needsMut ↔ usable h = true ∧ c.listed = .lacksMut

/-- What rests on headers from before an error is offered with those words, and
they are said of nothing else. -/
@[lungo_spec "lungo.state"]
def OffersWithBefore (o : Offering) : Prop :=
  ∀ h c, (o h c).saysBefore = true ↔
    usable h = true ∧ c.listed ≠ .notListed ∧ h.headersNow = false

@[lungo_claim "lungo.law" subject offered spec ProgramDecides]
theorem offered_program_decides : ProgramDecides offered := by
  rintro h ⟨m, n, l⟩ hu hm
  cases m <;> cases n <;> cases l <;> simp_all [offered]

@[lungo_claim "lungo.law" subject offered spec SourceAlone]
theorem offered_source_alone : SourceAlone offered := by
  rintro h ⟨m, n, l⟩ hu
  cases n <;> simp [offered, hu]

@[lungo_claim "lungo.law" subject offered spec OnSomeWord]
theorem offered_on_some_word : OnSomeWord offered := by
  rintro h ⟨m, n, l⟩
  cases hu : usable h <;> cases m <;> cases n <;> cases l <;> simp [offered, hu]

@[lungo_claim "lungo.law" subject offered spec MacrosStand]
theorem offered_macros_stand : MacrosStand offered := by
  rintro h ⟨m, n, l⟩ hm hn
  cases hu : usable h <;> cases l <;> simp_all [offered]

@[lungo_claim "lungo.law" subject offered spec SaysWhatLacks]
theorem offered_says_what_lacks : SaysWhatLacks offered := by
  rintro h ⟨m, n, l⟩
  cases hu : usable h <;> cases m <;> cases n <;> cases l <;> simp [offered, hu]

@[lungo_claim "lungo.law" subject offered spec OffersWithBefore]
theorem offered_with_before : OffersWithBefore offered := by
  rintro h ⟨m, n, l⟩
  cases hu : usable h <;> cases hn : h.headersNow <;> cases m <;> cases n <;> cases l <;>
    simp [offered, hu, hn]

/-- The editor is told that a list is whole exactly when the program's is, may
be used, and nothing was cut from it. -/
@[lungo_spec "lungo.state"]
def WholeOnlyWhenKnown (w : Heard → Bool → Bool → Bool) : Prop :=
  ∀ h programs cut, w h programs cut = true ↔
    usable h = true ∧ programs = true ∧ cut = false

@[lungo_claim "lungo.law" subject whole spec WholeOnlyWhenKnown]
theorem whole_only_when_known : WholeOnlyWhenKnown whole := by
  intro h programs cut
  cases hu : usable h <;> cases programs <;> cases cut <;> simp [whole, hu]

/-- What the editor is told in all, and where the question then is. -/
def replies (t : Turning) (a : Asked) : List Comes → Wait → List Reply × Wait
  | [], w => ([], w)
  | c :: rest, w =>
    let after := replies t a rest (t a w c).wait
    (if (t a w c).reply = .nothing then after.1 else (t a w c).reply :: after.1, after.2)

/-- However answers, newer lists and cancels fall together, the editor is told
one thing at most; and once the program's answer has come, exactly one. -/
@[lungo_spec "lungo.state"]
def AnswersOnce (t : Turning) : Prop :=
  ∀ a cs, (replies t a cs .waits).1.length ≤ 1 ∧
    (.answer ∈ cs → (replies t a cs .waits).1.length = 1 ∧ (replies t a cs .waits).2 = .over)

/-- A newer list lets only a list go, and says at once that it is not whole; and
only the program's answer takes a question from the line, so that none of its
answers is taken for another question's. -/
@[lungo_spec "lungo.state"]
def KeepsItsPlace (t : Turning) : Prop :=
  (∀ w, t .place w .newerList = ⟨w, .nothing⟩) ∧
  t .list .waits .newerList = ⟨.letGo, .emptyList⟩ ∧
  ∀ a w c, w ≠ .over → ((t a w c).wait = .over ↔ c = .answer)

theorem replies_over (a : Asked) (cs : List Comes) : replies turn a cs .over = ([], .over) := by
  induction cs with
  | nil => rfl
  | cons c rest ih => cases a <;> cases c <;> simp [replies, turn, ih]

theorem replies_let_go (a : Asked) (cs : List Comes) :
    (replies turn a cs .letGo).1 = [] ∧
    (.answer ∈ cs → (replies turn a cs .letGo).2 = .over) := by
  induction cs with
  | nil => simp [replies]
  | cons c rest ih => cases a <;> cases c <;> simp_all [replies, turn, replies_over]

@[lungo_claim "lungo.law" subject turn spec AnswersOnce]
theorem turn_answers_once : AnswersOnce turn := by
  intro a cs
  induction cs with
  | nil => simp [replies]
  | cons c rest ih =>
    have gone := replies_let_go a rest
    cases a <;> cases c <;> simp_all [replies, turn, replies_over]

@[lungo_claim "lungo.law" subject turn spec KeepsItsPlace]
theorem turn_keeps_its_place : KeepsItsPlace turn := by
  refine ⟨?_, rfl, ?_⟩
  · intro w; cases w <;> rfl
  · intro a w c h; cases a <;> cases w <;> cases c <;> simp_all [turn]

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

/-- It is never asked where the toolchain has none, about a text that ended it, or
while it is left alone; nor started before a check has prepared what it is given, or while one runs. -/
@[lungo_spec "lungo.state"]
def AsksOnlyWhatIsSafe (p : Putting) : Prop :=
  ∀ a, p a = .asked ↔
    a.has = true ∧ a.life = .on ∧ a.endedOnThis = false ∧
      (a.runs = true ∨ (a.checking = false ∧ a.prepared = true))

/-- A question is held back for a check alone, and only where the toolchain has the
program; and the same one is asked once the check has ended and prepared what
there is to give. -/
@[lungo_spec "lungo.state"]
def AsksAfterTheCheck (p : Putting) : Prop :=
  ∀ a, p a = .notYet →
    a.has = true ∧ a.checking = true ∧ p { a with checking := false, prepared := true } = .asked

@[lungo_claim "lungo.law" subject put spec AsksOnlyWhatIsSafe]
theorem put_only_what_is_safe : AsksOnlyWhatIsSafe put := by
  rintro ⟨h, l, r, c, f, e⟩
  cases h <;> cases l <;> cases r <;> cases c <;> cases f <;> cases e <;> simp [put]

@[lungo_claim "lungo.law" subject put spec AsksAfterTheCheck]
theorem put_after_the_check : AsksAfterTheCheck put := by
  rintro ⟨h, l, r, c, f, e⟩
  cases h <;> cases l <;> cases r <;> cases c <;> cases f <;> cases e <;> simp [put]

end Rack.Types
