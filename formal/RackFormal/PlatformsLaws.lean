/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about platform lists guarantee, proved, and registered with lungo as claims
about `decide`, `fileUse` and `apply`.
-/
import Lungo
import RackFormal.Platforms

namespace Rack.Platforms

open Rack.Catalog (Status Snapshot Use UseVerdict usable)

/-- What `decide` asks of a list beside its catalog, whatever was taken before. -/
def Beside (catalog : Snapshot) (c : Candidate) : Prop :=
  c.listing.sequence = catalog.sequence ∧ c.listing.catalogHash = catalog.payloadHash ∧
  c.listing.files.all (fileListed catalog) = true ∧
  c.listing.proofs.all (proofListed catalog c.listing.files) = true

/-- What `decide` asks of a list against the newest one taken before. -/
def After : Option Listing → Candidate → Prop
  | none, _ => True
  | some t, c =>
    (c.listing.sequence = t.sequence ∧ c.listing.payloadHash = t.payloadHash) ∨
    (t.sequence < c.listing.sequence ∧
      (c.listing.sequence = t.sequence + 1 → c.listing.previousHash = some t.payloadHash) ∧
      preservationBreak t c.listing = none)

/-- What acceptance means. -/
theorem of_accept {p : Option Listing} {s : Snapshot} {c : Candidate} (h : decide p s c = .accept) :
    c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true ∧ Beside s c ∧ After p c := by
  unfold decide at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  split at h; · simp at h
  rename_i hk hs hr ho hf hp
  simp only [not_or, Decidable.not_not, ne_eq] at ho
  refine ⟨by simpa using hk, by simpa using hs, by simpa using hr, ⟨ho.1, ho.2, by simpa using hf, by simpa using hp⟩, ?_⟩
  cases p with
  | none => trivial
  | some t =>
    simp only at h
    split at h; · simp at h
    rename_i hlt
    split at h
    · rename_i heq
      split at h
      · rename_i hh; exact .inl ⟨heq, hh⟩
      · simp at h
    rename_i hne
    split at h; · simp at h
    rename_i hc
    refine .inr ⟨by omega, ?_, ?_⟩
    · intro hn
      by_cases hv : c.listing.previousHash = some t.payloadHash
      · exact hv
      · exact absurd ⟨hn, hv⟩ hc
    · cases hb : preservationBreak t c.listing with
      | none => rfl
      | some r => simp [hb] at h

/-! ## Specifications and claims -/

/-- The type of a decision on a platform list. -/
abbrev Decision := Option Listing → Snapshot → Candidate → Verdict

/-- An accepted list carries the embedded key's id, a valid signature, and the embedded registry's id. -/
@[lungo_spec "lungo.property"]
def Authentic (f : Decision) : Prop :=
  ∀ p s c, f p s c = .accept → c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true

/-- An accepted list is the one made with the accepted catalog: neither can be turned back, or
kept back, without the other. -/
@[lungo_spec "lungo.property"]
def OfItsCatalog (f : Decision) : Prop :=
  ∀ p s c, f p s c = .accept → c.listing.sequence = s.sequence ∧ c.listing.catalogHash = s.payloadHash

/-- An accepted list names only toolchains and releases that its catalog lists. -/
@[lungo_spec "lungo.property"]
def NamesWhatIsListed (f : Decision) : Prop :=
  ∀ p s c, f p s c = .accept →
    (∀ x ∈ c.listing.files, ∃ t ∈ s.toolchains, t.id = x.toolchain) ∧
    (∀ x ∈ c.listing.proofs, ∃ r ∈ s.cans, r.name = x.name ∧ r.version = x.version)

/-- An accepted list is never older than the one taken before, and one of the same number is the same. -/
@[lungo_spec "lungo.property"]
def NoRollback (f : Decision) : Prop :=
  ∀ t s c, f (some t) s c = .accept →
    t.sequence ≤ c.listing.sequence ∧ (c.listing.sequence = t.sequence → c.listing.payloadHash = t.payloadHash)

/-- An accepted list one number ahead chains to the one taken before. -/
@[lungo_spec "lungo.property"]
def Chained (f : Decision) : Prop :=
  ∀ t s c, f (some t) s c = .accept → c.listing.sequence = t.sequence + 1 → c.listing.previousHash = some t.payloadHash

/-- An accepted newer list keeps every file with its immutable fields, a revoked one revoked, and every
proof. This holds for a platform that the client does not know too. -/
@[lungo_spec "lungo.property"]
def Preserves (f : Decision) : Prop :=
  ∀ t s c, f (some t) s c = .accept → t.sequence < c.listing.sequence →
    (∀ o ∈ t.files, ∃ n ∈ c.listing.files,
      n.toolchain = o.toolchain ∧ n.platform = o.platform ∧ n.immutable = o.immutable ∧ (o.status = .revoked → n.status = .revoked)) ∧
    (∀ x ∈ t.proofs, x ∈ c.listing.proofs)

/-- A file is used only where both the toolchain and the file may be: revoking either stops it, and it is
used without a warning only when both are active. -/
@[lungo_spec "lungo.property"]
def BothAllow (u : Option Status → Option Status → Use → UseVerdict) : Prop :=
  (∀ t use, u t none use = .rejectUnknown) ∧ (∀ f use, u none f use = .rejectUnknown) ∧
  (∀ f use, u (some .revoked) (some f) use = .rejectRevoked) ∧ (∀ t use, u (some t) (some .revoked) use = .rejectRevoked) ∧
  (∀ t f use, u (some t) (some f) use = .allow ↔ t = .active ∧ f = .active)

/-- An event adds only files of platforms that the registry publishes for, and takes no file and no proof away. -/
@[lungo_spec "lungo.state"]
def KeepsRecords (a : List String → Ledger.Ledger → Records → Event → Outcome) : Prop :=
  ∀ known l r e r', a known l r e = .ok r' →
    (∀ o ∈ r.files, ∃ n ∈ r'.files, n.toolchain = o.toolchain ∧ n.platform = o.platform ∧ n.immutable = o.immutable ∧ (o.status = .revoked → n.status = .revoked)) ∧
    (∀ x ∈ r.proofs, x ∈ r'.proofs) ∧
    (∀ n ∈ r'.files, known.contains n.platform = true ∨ ∃ o ∈ r.files, o.platform = n.platform)

theorem isFile_iff {t p : String} {f : File} : isFile t p f = true ↔ f.toolchain = t ∧ f.platform = p := by
  simp [isFile]

theorem fileBreak_eq_none {o : File} {news : List File} (h : fileBreak o news = none) :
    ∃ n ∈ news, n.toolchain = o.toolchain ∧ n.platform = o.platform ∧ n.immutable = o.immutable ∧ (o.status = .revoked → n.status = .revoked) := by
  unfold fileBreak at h
  cases hf : news.find? (isFile o.toolchain o.platform) with
  | none => simp [hf] at h
  | some n =>
    simp only [hf] at h
    have hkey := isFile_iff.mp (List.find?_some hf)
    split at h; · simp at h
    rename_i hi
    split at h; · simp at h
    rename_i hr
    refine ⟨n, List.mem_of_find?_eq_some hf, hkey.1, hkey.2, by simpa using hi, ?_⟩
    intro hrev
    by_cases hs : n.status = .revoked
    · exact hs
    · exact absurd ⟨hrev, hs⟩ hr

@[lungo_claim "lungo.law" subject decide spec Authentic]
theorem decide_authentic : Authentic decide := by
  intro p s c h
  have := of_accept h
  exact ⟨this.1, this.2.1, this.2.2.1⟩

@[lungo_claim "lungo.law" subject decide spec OfItsCatalog]
theorem decide_of_its_catalog : OfItsCatalog decide := by
  intro p s c h
  have := (of_accept h).2.2.2.1
  exact ⟨this.1, this.2.1⟩

@[lungo_claim "lungo.law" subject decide spec NamesWhatIsListed]
theorem decide_names_what_is_listed : NamesWhatIsListed decide := by
  intro p s c h
  have hb := (of_accept h).2.2.2.1
  constructor
  · intro x hx
    simpa [fileListed] using List.all_eq_true.mp hb.2.2.1 x hx
  · intro x hx
    have := List.all_eq_true.mp hb.2.2.2 x hx
    simp only [proofListed, Bool.and_eq_true, List.any_eq_true, beq_iff_eq] at this
    exact this.1

@[lungo_claim "lungo.law" subject decide spec NoRollback]
theorem decide_no_rollback : NoRollback decide := by
  intro t s c h
  rcases (of_accept h).2.2.2.2 with ⟨he, hh⟩ | ⟨hlt, _, _⟩
  · exact ⟨by omega, fun _ => hh⟩
  · exact ⟨by omega, fun he => by omega⟩

@[lungo_claim "lungo.law" subject decide spec Chained]
theorem decide_chained : Chained decide := by
  intro t s c h hn
  rcases (of_accept h).2.2.2.2 with ⟨he, _⟩ | ⟨_, hc, _⟩
  · omega
  · exact hc hn

@[lungo_claim "lungo.law" subject decide spec Preserves]
theorem decide_preserves : Preserves decide := by
  intro t s c h hlt
  rcases (of_accept h).2.2.2.2 with ⟨he, _⟩ | ⟨_, _, hb⟩
  · omega
  unfold preservationBreak at hb
  split at hb; · simp at hb
  rename_i hfiles
  constructor
  · intro o ho
    exact fileBreak_eq_none (List.findSome?_eq_none_iff.mp hfiles o ho)
  · intro x hx
    split at hb
    · rename_i hp
      simpa using List.all_eq_true.mp hp x hx
    · simp at hb

@[lungo_claim "lungo.law" subject fileUse spec BothAllow]
theorem fileUse_both_allow : BothAllow fileUse := by
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · intro t use; cases t <;> rfl
  · intro f use; rfl
  · intro f use; rfl
  · intro t use; cases t <;> rfl
  · intro t f use
    cases t <;> cases f <;> cases use <;> try simp [fileUse, worse, usable]
    all_goals (rename_i s; cases s <;> simp)

@[lungo_claim "lungo.law" subject apply spec KeepsRecords]
theorem apply_keeps_records : KeepsRecords apply := by
  intro known l r e r' h
  have same : ∀ o ∈ r.files, ∃ n ∈ r.files, n.toolchain = o.toolchain ∧ n.platform = o.platform ∧ n.immutable = o.immutable ∧ (o.status = .revoked → n.status = .revoked) :=
    fun o ho => ⟨o, ho, rfl, rfl, rfl, id⟩
  cases e with
  | addFile f =>
    simp only [apply] at h
    split at h; · simp at h
    rename_i hk
    split at h; · simp at h
    split at h; · simp at h
    split at h; · simp at h
    injection h with h; subst h
    refine ⟨fun o ho => ?_, fun x hx => hx, fun n hn => ?_⟩
    · exact ⟨o, List.mem_append_left _ ho, rfl, rfl, rfl, id⟩
    · rcases List.mem_append.mp hn with hn | hn
      · exact .inr ⟨n, hn, rfl⟩
      · have : n = f := by simpa using hn
        subst this
        exact .inl (by simpa using hk)
  | setFile t p st =>
    simp only [apply] at h
    split at h; · simp at h
    rename_i f hf
    split at h; · simp at h
    rename_i hrev
    split at h; · simp at h
    injection h with h; subst h
    refine ⟨fun o ho => ?_, fun x hx => hx, fun n hn => ?_⟩
    · refine ⟨_, List.mem_map_of_mem ho, ?_⟩
      unfold setStatus
      split
      · rename_i hi
        refine ⟨rfl, rfl, rfl, fun hr => ?_⟩
        simp [hr] at hi
      · exact ⟨rfl, rfl, rfl, id⟩
    · obtain ⟨o, ho, he⟩ := List.mem_map.mp hn
      refine .inr ⟨o, ho, ?_⟩
      subst he
      unfold setStatus
      split <;> rfl
  | prove x =>
    simp only [apply] at h
    split at h; · simp at h
    split at h; · simp at h
    split at h
    · split at h; · simp at h
      split at h; · simp at h
      injection h with h; subst h
      exact ⟨same, fun y hy => List.mem_append_left _ hy, fun n hn => .inr ⟨n, hn, rfl⟩⟩
    · simp at h

end Rack.Platforms
