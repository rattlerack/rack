/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the catalog-acceptance decision guarantees, proved, and registered with
lungo as claims about `decide`, `step`, `usable` and `old`.
-/
import Lungo
import RackFormal.Catalog

namespace Rack.Catalog

/-- The conditions under which `decide` accepts, with no prior snapshot or
against one. -/
def AcceptsAgainst : Option Snapshot → Candidate → Prop
  | none, _ => True
  | some t, c =>
    (c.snapshot.sequence = t.sequence ∧ c.snapshot.payloadHash = t.payloadHash) ∨
    (t.sequence < c.snapshot.sequence ∧
      ¬ (c.snapshot.sequence = t.sequence + 1 ∧ c.snapshot.previousHash ≠ some t.payloadHash) ∧
      preservationBreak t c.snapshot = none)

/-- Exactly when `decide` accepts. -/
theorem decide_eq_accept (p : Option Snapshot) (c : Candidate) (now : Nat) :
    decide p c now = .accept ↔
      c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true ∧
      c.issuedAt ≤ now + futureSkew ∧ reviewHolds c = true ∧ AcceptsAgainst p c := by
  unfold decide
  cases hk : c.keyMatches <;> simp
  cases hs : c.signatureValid <;> simp
  cases hr : c.registryMatches <;> simp
  by_cases hf : c.issuedAt > now + futureSkew
  · simp [hf]; omega
  simp only [hf, ite_false]
  cases hv : reviewHolds c <;> simp
  cases p with
  | none => simp [AcceptsAgainst]; omega
  | some t =>
    simp only [AcceptsAgainst]
    by_cases hlt : c.snapshot.sequence < t.sequence
    · simp [hlt]; omega
    simp only [hlt, ite_false]
    by_cases heq : c.snapshot.sequence = t.sequence
    · simp only [heq, ite_true]
      by_cases hh : c.snapshot.payloadHash = t.payloadHash
      · simp [hh]; omega
      · simp [hh]
    simp only [heq, ite_false]
    by_cases hc : c.snapshot.sequence = t.sequence + 1 ∧ c.snapshot.previousHash ≠ some t.payloadHash
    · simp only [hc, ite_true]
      simp [hc.2]
    simp only [hc, ite_false]
    cases hb : preservationBreak t c.snapshot with
    | some r => simp
    | none => simp; omega

/-! ## Lemmas -/

theorem firstReason_eq_none {l : List (Option Reason)} (h : firstReason l = none) : ∀ x ∈ l, x = none := by
  induction l with
  | nil => simp
  | cons x rest ih =>
    cases x with
    | some r => simp [firstReason] at h
    | none =>
      simp only [firstReason] at h
      intro y hy
      cases hy with
      | head => rfl
      | tail _ hy => exact ih h y hy

theorem toolchainBreak_eq_none {o : ToolchainRec} {news : List ToolchainRec} (h : toolchainBreak o news = none) :
    ∃ n ∈ news, n.id = o.id ∧ n.immutable = o.immutable ∧ (o.status = .revoked → n.status = .revoked) := by
  unfold toolchainBreak at h
  cases hf : news.find? (fun n => n.id == o.id) with
  | none => simp [hf] at h
  | some n =>
    simp only [hf] at h
    have hid : n.id = o.id := by simpa using List.find?_some hf
    refine ⟨n, List.mem_of_find?_eq_some hf, hid, ?_, ?_⟩
    · by_cases hi : n.immutable = o.immutable
      · exact hi
      · simp [hi] at h
    · intro hrev
      by_cases hi : n.immutable = o.immutable
      · by_cases hs : n.status = .revoked
        · exact hs
        · simp [hi, hrev, hs] at h
      · simp [hi] at h

theorem canBreak_eq_none {o : CanRec} {news : List CanRec} (h : canBreak o news = none) :
    ∃ n ∈ news, n.name = o.name ∧ n.version = o.version ∧ n.immutable = o.immutable ∧
      (o.state = .revoked → n.state = .revoked) ∧
      (∀ s ∈ o.supported, s ∈ n.supported) ∧ (∀ r ∈ o.reports, r ∈ n.reports) := by
  unfold canBreak at h
  cases hf : news.find? (fun n => n.name == o.name && n.version == o.version) with
  | none => simp [hf] at h
  | some n =>
    simp only [hf] at h
    have hkey := List.find?_some hf
    simp only [Bool.and_eq_true, beq_iff_eq] at hkey
    have hi : n.immutable = o.immutable := by
      by_cases hne : n.immutable = o.immutable
      · exact hne
      · simp [hne] at h
    have hrv : ¬ (o.state = .revoked ∧ n.state ≠ .revoked) := by
      intro hb
      simp [hi, hb] at h
    have hsup : o.supported.all (fun s => n.supported.contains s) = true := by
      by_cases hne : o.supported.all (fun s => n.supported.contains s) = true
      · exact hne
      · simp only [hi, ne_eq, not_true_eq_false, ite_false, hrv, hne] at h
        exact absurd h (by simp)
    have hrep : o.reports.all (fun r => n.reports.contains r) = true := by
      by_cases hne : o.reports.all (fun r => n.reports.contains r) = true
      · exact hne
      · simp only [hi, ne_eq, not_true_eq_false, ite_false, hrv, hsup, hne] at h
        exact absurd h (by simp)
    refine ⟨n, List.mem_of_find?_eq_some hf, hkey.1, hkey.2, hi, ?_, ?_, ?_⟩
    · intro hrev
      by_cases hs : n.state = .revoked
      · exact hs
      · exact absurd ⟨hrev, hs⟩ hrv
    · intro s hs
      simpa using List.all_eq_true.mp hsup s hs
    · intro r hr
      simpa using List.all_eq_true.mp hrep r hr

theorem preservationBreak_eq_none {t s : Snapshot} (h : preservationBreak t s = none) :
    (∀ o ∈ t.toolchains, toolchainBreak o s.toolchains = none) ∧ (∀ o ∈ t.cans, canBreak o s.cans = none) := by
  have all := firstReason_eq_none h
  constructor
  · intro o ho
    exact all _ (List.mem_append_left _ (List.mem_map_of_mem ho))
  · intro o ho
    exact all _ (List.mem_append_right _ (List.mem_map_of_mem ho))

/-! ## Specifications and claims -/

/-- The type of a catalog-acceptance decision. -/
abbrev Decision := Option Snapshot → Candidate → Nat → Verdict

/-- An accepted catalog carries the embedded key's id, a valid signature, and
the embedded registry's id. -/
@[lungo_spec "lungo.property"]
def Authentic (f : Decision) : Prop :=
  ∀ p c now, f p c now = .accept → c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true

/-- An accepted catalog was issued no more than five minutes ahead. -/
@[lungo_spec "lungo.property"]
def NotFromTheFuture (f : Decision) : Prop :=
  ∀ p c now, f p c now = .accept → c.issuedAt ≤ now + futureSkew

/-- An accepted catalog lists no release without a second person's review, unless the
trust root says that its registry may. -/
@[lungo_spec "lungo.property"]
def ReviewedUnlessOptional (f : Decision) : Prop :=
  ∀ p c now, f p c now = .accept → c.reviewOptional = false → ∀ r ∈ c.snapshot.cans, r.reviewed = true

/-- A catalog's age refuses nothing: one accepted at some time is accepted, against the
same trusted snapshot, at every later time. This does not say that it is the newest: a
later catalog may exist that rack has not been given, and what that one revokes is then
still allowed. `old` is what tells the user so. -/
@[lungo_spec "lungo.property"]
def NeverExpires (f : Decision) : Prop :=
  ∀ p c now later, f p c now = .accept → now ≤ later → f p c later = .accept

/-- A catalog is old exactly when more than ninety days have passed since its issue, so
one issued ahead of the clock is not, and an old one stays old. -/
@[lungo_spec "lungo.property"]
def OldAfterNinetyDays (o : Nat → Nat → Bool) : Prop :=
  (∀ issued now, o issued now = true ↔ issued + 90 * 86400 < now) ∧
  (∀ issued now later, o issued now = true → now ≤ later → o issued later = true)

/-- An accepted catalog's sequence is never below the trusted one. -/
@[lungo_spec "lungo.property"]
def NoRollback (f : Decision) : Prop :=
  ∀ t c now, f (some t) c now = .accept → t.sequence ≤ c.snapshot.sequence

/-- An accepted catalog at the trusted sequence has the trusted payload. -/
@[lungo_spec "lungo.property"]
def NoEquivocation (f : Decision) : Prop :=
  ∀ t c now, f (some t) c now = .accept → c.snapshot.sequence = t.sequence →
    c.snapshot.payloadHash = t.payloadHash

/-- An accepted catalog one sequence ahead chains to the trusted payload. -/
@[lungo_spec "lungo.property"]
def Chained (f : Decision) : Prop :=
  ∀ t c now, f (some t) c now = .accept → c.snapshot.sequence = t.sequence + 1 →
    c.snapshot.previousHash = some t.payloadHash

/-- An accepted catalog ahead of the trusted one keeps every trusted toolchain record
with its immutable fields, and a revoked one revoked. -/
@[lungo_spec "lungo.property"]
def PreservesToolchains (f : Decision) : Prop :=
  ∀ t c now, f (some t) c now = .accept → t.sequence < c.snapshot.sequence →
    ∀ o ∈ t.toolchains, ∃ n ∈ c.snapshot.toolchains,
      n.id = o.id ∧ n.immutable = o.immutable ∧ (o.status = .revoked → n.status = .revoked)

/-- An accepted catalog ahead of the trusted one keeps every trusted release with
its immutable fields, a revoked one revoked, and every supported toolchain and proof
report it had. -/
@[lungo_spec "lungo.property"]
def PreservesCans (f : Decision) : Prop :=
  ∀ t c now, f (some t) c now = .accept → t.sequence < c.snapshot.sequence →
    ∀ o ∈ t.cans, ∃ n ∈ c.snapshot.cans,
      n.name = o.name ∧ n.version = o.version ∧ n.immutable = o.immutable ∧
      (o.state = .revoked → n.state = .revoked) ∧
      (∀ s ∈ o.supported, s ∈ n.supported) ∧ (∀ r ∈ o.reports, r ∈ n.reports)

/-- A refused catalog changes nothing: the trusted snapshot stays as it was. -/
@[lungo_spec "lungo.state"]
def RejectKeepsState (d : Decision) (s : Option Snapshot → Candidate → Nat → Option Snapshot) : Prop :=
  ∀ p c now r, d p c now = .reject r → s p c now = p

/-- The trusted sequence never decreases. -/
@[lungo_spec "lungo.state"]
def SequenceMonotone (s : Option Snapshot → Candidate → Nat → Option Snapshot) : Prop :=
  ∀ t c now n, s (some t) c now = some n → t.sequence ≤ n.sequence

/-- A revoked or unknown record is never used, and a yanked one only from a lock
made while it was active. -/
@[lungo_spec "lungo.property"]
def UsePolicy (u : Option Status → Use → UseVerdict) : Prop :=
  (∀ use, u (some .revoked) use = .rejectRevoked) ∧
  (∀ use, u none use = .rejectUnknown) ∧
  (∀ use, u (some .active) use = .allow) ∧
  (∀ use, u (some .yanked) use = .allowWithWarning ↔ use = .locked .active) ∧
  (∀ use, use ≠ .locked .active → u (some .yanked) use = .rejectYanked)

@[lungo_claim "lungo.law" subject decide spec Authentic]
theorem decide_authentic : Authentic decide := by
  intro p c now h
  have := (decide_eq_accept p c now).mp h
  exact ⟨this.1, this.2.1, this.2.2.1⟩

@[lungo_claim "lungo.law" subject decide spec NotFromTheFuture]
theorem decide_not_from_the_future : NotFromTheFuture decide := by
  intro p c now h
  exact ((decide_eq_accept p c now).mp h).2.2.2.1

@[lungo_claim "lungo.law" subject decide spec ReviewedUnlessOptional]
theorem decide_reviewed_unless_optional : ReviewedUnlessOptional decide := by
  intro p c now h hreq r hr
  have hv := ((decide_eq_accept p c now).mp h).2.2.2.2.1
  simp only [reviewHolds, hreq, Bool.false_or] at hv
  exact List.all_eq_true.mp hv r hr

@[lungo_claim "lungo.law" subject decide spec NeverExpires]
theorem decide_never_expires : NeverExpires decide := by
  intro p c now later h hle
  have ⟨hk, hs, hr, hi, hv, ha⟩ := (decide_eq_accept p c now).mp h
  exact (decide_eq_accept p c later).mpr ⟨hk, hs, hr, by omega, hv, ha⟩

@[lungo_claim "lungo.law" subject old spec OldAfterNinetyDays]
theorem old_after_ninety_days : OldAfterNinetyDays old := by
  constructor
  · intro issued now
    simp [old, oldAfter]
  · intro issued now later h hle
    simp [old, oldAfter] at h ⊢
    omega

@[lungo_claim "lungo.law" subject decide spec NoRollback]
theorem decide_no_rollback : NoRollback decide := by
  intro t c now h
  have := ((decide_eq_accept _ c now).mp h).2.2.2.2.2
  simp only [AcceptsAgainst] at this
  omega

@[lungo_claim "lungo.law" subject decide spec NoEquivocation]
theorem decide_no_equivocation : NoEquivocation decide := by
  intro t c now h heq
  have := ((decide_eq_accept _ c now).mp h).2.2.2.2.2
  simp only [AcceptsAgainst] at this
  rcases this with ⟨_, hh⟩ | ⟨hlt, _, _⟩
  · exact hh
  · omega

@[lungo_claim "lungo.law" subject decide spec Chained]
theorem decide_chained : Chained decide := by
  intro t c now h hnext
  have := ((decide_eq_accept _ c now).mp h).2.2.2.2.2
  simp only [AcceptsAgainst] at this
  rcases this with ⟨heq, _⟩ | ⟨_, hc, _⟩
  · omega
  · by_cases hp : c.snapshot.previousHash = some t.payloadHash
    · exact hp
    · exact absurd ⟨hnext, hp⟩ hc

theorem accept_ahead_preserves {t : Snapshot} {c : Candidate} {now : Nat}
    (h : decide (some t) c now = .accept) (hlt : t.sequence < c.snapshot.sequence) :
    preservationBreak t c.snapshot = none := by
  have := ((decide_eq_accept _ c now).mp h).2.2.2.2.2
  simp only [AcceptsAgainst] at this
  rcases this with ⟨heq, _⟩ | ⟨_, _, hb⟩
  · omega
  · exact hb

@[lungo_claim "lungo.law" subject decide spec PreservesToolchains]
theorem decide_preserves_toolchains : PreservesToolchains decide := by
  intro t c now h hlt o ho
  exact toolchainBreak_eq_none ((preservationBreak_eq_none (accept_ahead_preserves h hlt)).1 o ho)

@[lungo_claim "lungo.law" subject decide spec PreservesCans]
theorem decide_preserves_cans : PreservesCans decide := by
  intro t c now h hlt o ho
  exact canBreak_eq_none ((preservationBreak_eq_none (accept_ahead_preserves h hlt)).2 o ho)

@[lungo_claim "lungo.law" subject decide step spec RejectKeepsState]
theorem step_reject_keeps_state : RejectKeepsState decide step := by
  intro p c now r h
  simp [step, h]

@[lungo_claim "lungo.law" subject step spec SequenceMonotone]
theorem step_sequence_monotone : SequenceMonotone step := by
  intro t c now n h
  unfold step at h
  cases hd : decide (some t) c now with
  | reject r =>
    simp [hd] at h
    subst h
    exact Nat.le_refl _
  | accept =>
    simp [hd] at h
    rw [← h]
    exact decide_no_rollback t c now hd

@[lungo_claim "lungo.law" subject usable spec UsePolicy]
theorem usable_policy : UsePolicy usable := by
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · intro use; rfl
  · intro use; rfl
  · intro use; rfl
  · intro use
    cases use with
    | fresh => simp [usable]
    | locked s => cases s <;> simp [usable]
  · intro use hne
    cases use with
    | fresh => rfl
    | locked s =>
      cases s with
      | active => exact absurd rfl hne
      | yanked => rfl
      | revoked => rfl

end Rack.Catalog
