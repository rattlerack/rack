/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack's decisions about reusing proof results guarantee, proved, and
registered with lungo as claims about `reuse`, `library`, `decideRecord`, `decideImport`,
`budget` and `kept`.
-/
import Lungo
import RackFormal.Proofs

namespace Rack.Proofs

abbrev ReuseDecision := Bool → Purpose → Reuse

/-- rack verify, and the check of a release, take no result, and the latter adds
none. -/
@[lungo_spec "lungo.state"]
def ProvesAllItself (d : ReuseDecision) : Prop :=
  ∀ able p, p.provesAll = true → (d able p).takes = false ∧ (p = .release → (d able p).adds = false)

/-- No run in which a project's own code runs adds a result. -/
@[lungo_spec "lungo.state"]
def ProjectCodeAddsNothing (d : ReuseDecision) : Prop :=
  ∀ able p, p.runsProject = true → (d able p).adds = false

/-- What rack verify proved is there for later builds. -/
@[lungo_spec "lungo.state"]
def VerifyAdds (d : ReuseDecision) : Prop :=
  (d true .verify).adds = true

/-- A toolchain whose rules cannot take results is used as if there were none. -/
@[lungo_spec "lungo.state"]
def NothingWithoutTheToolchain (d : ReuseDecision) : Prop :=
  ∀ p, d false p = { takes := false, adds := false }

@[lungo_claim "lungo.law" subject reuse spec ProvesAllItself]
theorem reuse_proves_all_itself : ProvesAllItself reuse := by
  intro able p h
  exact ⟨by simp [reuse, h], fun e => by simp [reuse, e]⟩

@[lungo_claim "lungo.law" subject reuse spec ProjectCodeAddsNothing]
theorem reuse_project_code_adds_nothing : ProjectCodeAddsNothing reuse := by
  intro able p h
  simp [reuse, h]

@[lungo_claim "lungo.law" subject reuse spec VerifyAdds]
theorem reuse_verify_adds : VerifyAdds reuse := rfl

@[lungo_claim "lungo.law" subject reuse spec NothingWithoutTheToolchain]
theorem reuse_nothing_without_the_toolchain : NothingWithoutTheToolchain reuse := by
  intro p
  simp [reuse]

abbrev LibraryDecision := Bool → Purpose → Bool → Bool → Library

/-- A library whose proofs the registry has for this platform, or that this
computer proved, is never left out: there is nothing to warn of. -/
@[lungo_spec "lungo.state"]
def ProvedWhereItCanBe (d : LibraryDecision) : Prop :=
  ∀ able p published kept, published = true ∨ kept = true → d able p published kept = .proved

/-- No proof that is missing is forced on a build, a test or a check. -/
@[lungo_spec "lungo.state"]
def ForcesNoProof (d : LibraryDecision) : Prop :=
  ∀ p, p.provesAll = false → d true p false false = .without

/-- rack verify and the check of a release leave no library out. -/
@[lungo_spec "lungo.state"]
def LeavesNoneOutOfAWholeProof (d : LibraryDecision) : Prop :=
  ∀ able p published kept, p.provesAll = true → d able p published kept = .proved

@[lungo_claim "lungo.law" subject library spec ProvedWhereItCanBe]
theorem library_proved_where_it_can_be : ProvedWhereItCanBe library := by
  intro able p published kept h
  rcases h with rfl | rfl <;> simp [library]

@[lungo_claim "lungo.law" subject library spec ForcesNoProof]
theorem library_forces_no_proof : ForcesNoProof library := by
  intro p h
  simp [library, h]

@[lungo_claim "lungo.law" subject library spec LeavesNoneOutOfAWholeProof]
theorem library_leaves_none_out_of_a_whole_proof : LeavesNoneOutOfAWholeProof library := by
  intro able p published kept h
  simp [library, h]

abbrev RecordDecision := RecordFacts → RecordAction

/-- A record is given to a run exactly when it is whole, unharmed, under its own
key and safe to unpack. -/
@[lungo_spec "lungo.state"]
def OffersOnlyGoodRecords (d : RecordDecision) : Prop :=
  ∀ f, d f = .offer ↔ (f.sealed = true ∧ f.intact = true ∧ f.named = true ∧ f.plain = true)

/-- What accident can do costs a proof and no more; what it cannot do is
refused: a finished, unchanged record under another key, or unsafe to unpack. -/
@[lungo_spec "lungo.state"]
def RefusesWhatNoAccidentDoes (d : RecordDecision) : Prop :=
  ∀ f, (∃ why, d f = .refuse why) ↔
    (f.sealed = true ∧ f.intact = true ∧ ¬(f.named = true ∧ f.plain = true))

@[lungo_claim "lungo.law" subject decideRecord spec OffersOnlyGoodRecords]
theorem decideRecord_offers_only_good_records : OffersOnlyGoodRecords decideRecord := by
  intro f
  obtain ⟨s, i, n, p⟩ := f
  cases s <;> cases i <;> cases n <;> cases p <;> simp [decideRecord]

@[lungo_claim "lungo.law" subject decideRecord spec RefusesWhatNoAccidentDoes]
theorem decideRecord_refuses_what_no_accident_does : RefusesWhatNoAccidentDoes decideRecord := by
  intro f
  obtain ⟨s, i, n, p⟩ := f
  cases s <;> cases i <;> cases n <;> cases p <;> simp [decideRecord]

theorem faultOf_none (f : RecordFacts) :
    faultOf f = none ↔ (f.sealed = true ∧ f.intact = true ∧ f.named = true ∧ f.plain = true) := by
  obtain ⟨s, i, n, p⟩ := f
  cases s <;> cases i <;> cases n <;> cases p <;> simp [faultOf]

theorem firstFault_none (l : List RecordFacts) (n : Nat) :
    firstFault n l = none ↔ ∀ f ∈ l, faultOf f = none := by
  induction l generalizing n with
  | nil => simp [firstFault]
  | cons f rest ih =>
    cases h : faultOf f with
    | none => simp [firstFault, h, ih]
    | some why => simp [firstFault, h]

theorem firstFault_some (l : List RecordFacts) (n i : Nat) (why : Fault)
    (h : firstFault n l = some (i, why)) :
    ∃ f, n ≤ i ∧ l[i - n]? = some f ∧ faultOf f = some why := by
  induction l generalizing n with
  | nil => simp [firstFault] at h
  | cons f rest ih =>
    cases hf : faultOf f with
    | some w =>
      simp [firstFault, hf] at h
      obtain ⟨rfl, rfl⟩ := h
      exact ⟨f, Nat.le_refl _, by simp, hf⟩
    | none =>
      simp [firstFault, hf] at h
      obtain ⟨g, hle, hg, hw⟩ := ih (n + 1) h
      refine ⟨g, by omega, ?_, hw⟩
      have : i - n = (i - (n + 1)) + 1 := by omega
      rw [this]
      simpa using hg

abbrev ImportDecision := ImportFacts → ImportVerdict

/-- An import is taken exactly when it is the file that was asked for, whole, for
an installed toolchain, and every record in it is good: one bad record keeps out all. -/
@[lungo_spec "lungo.state"]
def TakenExactlyWhenAllIsGood (d : ImportDecision) : Prop :=
  ∀ f, d f = .accept ↔
    (f.asked = true ∧ f.whole = true ∧ f.installed = true ∧
      ∀ r ∈ f.records, r.sealed = true ∧ r.intact = true ∧ r.named = true ∧ r.plain = true)

/-- The record that a refusal names is there and has the fault it says. -/
@[lungo_spec "lungo.state"]
def NamesTheRecordAtFault (d : ImportDecision) : Prop :=
  ∀ f i why, d f = .badRecord i why → ∃ r, f.records[i]? = some r ∧ faultOf r = some why

@[lungo_claim "lungo.law" subject decideImport spec TakenExactlyWhenAllIsGood]
theorem decideImport_taken_exactly_when_all_is_good : TakenExactlyWhenAllIsGood decideImport := by
  intro f
  have key := firstFault_none f.records 0
  simp only [faultOf_none] at key
  obtain ⟨a, w, s, rs⟩ := f
  cases a <;> cases w <;> cases s <;> simp only [decideImport] <;> try simp
  cases h : firstFault 0 rs with
  | none => simpa using key.mp h
  | some p =>
    have : ¬ ∀ f ∈ rs, f.sealed = true ∧ f.intact = true ∧ f.named = true ∧ f.plain = true :=
      fun all => by simp [key.mpr all] at h
    simpa using this

@[lungo_claim "lungo.law" subject decideImport spec NamesTheRecordAtFault]
theorem decideImport_names_the_record_at_fault : NamesTheRecordAtFault decideImport := by
  intro f i why h
  obtain ⟨a, w, s, rs⟩ := f
  cases a <;> cases w <;> cases s <;> simp [decideImport] at h
  cases hf : firstFault 0 rs with
  | none => simp [hf] at h
  | some p =>
    obtain ⟨j, y⟩ := p
    simp [hf] at h
    obtain ⟨rfl, rfl⟩ := h
    obtain ⟨r, _, hr, hw⟩ := firstFault_some rs 0 j y hf
    exact ⟨r, by simpa using hr, hw⟩

abbrev BudgetDecision := Nat → Nat → Nat → Nat → Nat → Nat

/-- The store never passes its cap. -/
@[lungo_spec "lungo.state"]
def WithinTheCap (d : BudgetDecision) : Prop :=
  ∀ cap need free used held, d cap need free used held ≤ cap

/-- The store gives way: where a host has the room that rack asks for once the
store is empty, it still has it with a store of any size the budget allows. -/
@[lungo_spec "lungo.state"]
def LeavesTheRoomRackNeeds (d : BudgetDecision) : Prop :=
  ∀ cap need free used held size, need ≤ free + used + held →
    size ≤ d cap need free used held → need + size ≤ free + used + held

@[lungo_claim "lungo.law" subject budget spec WithinTheCap]
theorem budget_within_the_cap : WithinTheCap budget := by
  intro cap need free used held
  simp only [budget]
  omega

@[lungo_claim "lungo.law" subject budget spec LeavesTheRoomRackNeeds]
theorem budget_leaves_the_room_rack_needs : LeavesTheRoomRackNeeds budget := by
  intro cap need free used held size enough h
  simp only [budget] at h
  omega

abbrev KeepDecision := Nat → List Nat → Nat

/-- What stays fits the budget. -/
@[lungo_spec "lungo.state"]
def KeptFits (d : KeepDecision) : Prop :=
  ∀ (b : Nat) (l : List Nat), (l.take (d b l)).sum ≤ b

/-- Nothing goes that had room: with the next record, the store would pass the
budget. -/
@[lungo_spec "lungo.state"]
def NothingGoesNeedlessly (d : KeepDecision) : Prop :=
  ∀ (b : Nat) (l : List Nat), d b l < l.length → b < (l.take (d b l + 1)).sum

@[lungo_claim "lungo.law" subject kept spec KeptFits]
theorem kept_fits : KeptFits kept := by
  intro b l
  induction l generalizing b with
  | nil => simp [kept]
  | cons size rest ih =>
    by_cases h : size ≤ b
    · have := ih (b - size)
      simp only [kept, h, ite_true, List.take_succ_cons, List.sum_cons]
      omega
    · simp [kept, h]

@[lungo_claim "lungo.law" subject kept spec NothingGoesNeedlessly]
theorem kept_nothing_goes_needlessly : NothingGoesNeedlessly kept := by
  intro b l
  induction l generalizing b with
  | nil => simp [kept]
  | cons size rest ih =>
    intro hlt
    by_cases h : size ≤ b
    · simp only [kept, h, ite_true, List.length_cons] at hlt
      have := ih (b - size) (by omega)
      simp only [kept, h, ite_true, List.take_succ_cons, List.sum_cons] at this ⊢
      omega
    · simp [kept, h]
      omega

end Rack.Proofs
