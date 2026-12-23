/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the toolchain store's decisions guarantee, proved, and registered with lungo as
claims about `install`, `remove` and `setDefault`.
-/
import Lungo
import RackFormal.ToolchainStore

namespace Rack.ToolchainStore

/-! ## Lemmas -/

theorem lookup_cons_self (i : Installed) (rest : List Installed) :
    lookup (i :: rest) i.id = some i.digest := by
  simp [lookup]

theorem lookup_cons_other {i : Installed} {rest : List Installed} {id : String} (h : i.id ≠ id) :
    lookup (i :: rest) id = lookup rest id := by
  simp [lookup, h]

/-- Removing the entries of one id leaves every other id's lookup as it was. -/
theorem lookup_filter_other (l : List Installed) {x id : String} (h : id ≠ x) :
    lookup (l.filter (fun i => i.id != x)) id = lookup l id := by
  induction l with
  | nil => rfl
  | cons i rest ih =>
    rw [List.filter_cons]
    by_cases hx : i.id = x
    · have hb : (i.id != x) = false := by simp [hx]
      have hne : i.id ≠ id := fun e => h (e ▸ hx)
      rw [hb]
      simp only [Bool.false_eq_true, ite_false]
      rw [ih, lookup_cons_other hne]
    · have hb : (i.id != x) = true := by simp [hx]
      rw [hb]
      simp only [ite_true]
      by_cases hi : i.id = id
      · simp [lookup, hi]
      · rw [lookup_cons_other hi, lookup_cons_other hi, ih]

/-- Adding an entry keeps every id that was installed installed. -/
theorem lookup_cons_isSome (i : Installed) (rest : List Installed) (id : String)
    (h : (lookup rest id).isSome) : (lookup (i :: rest) id).isSome := by
  by_cases hi : i.id = id
  · simp [lookup, hi]
  · rw [lookup_cons_other hi]; exact h

theorem install_cases (s : Store) (id digest : String) (usable completed : Bool) :
    install s id digest usable completed = s ∨
      (usable = true ∧ decideInstall s id digest = .proceed ∧ completed = true ∧
        install s id digest usable completed = { s with installed := ⟨id, digest⟩ :: s.installed }) := by
  unfold install
  split
  · left; rfl
  · split
    · next hu h => right; exact ⟨by simpa using hu, h.1, h.2, rfl⟩
    · left; rfl

theorem decideInstall_proceed {s : Store} {id digest : String} (h : decideInstall s id digest = .proceed) :
    lookup s.installed id = none := by
  unfold decideInstall at h
  cases hl : lookup s.installed id with
  | none => rfl
  | some d =>
    rw [hl] at h
    by_cases hd : d = digest <;> simp [hd] at h

theorem decideRemove_proceed {s : Store} {id : String} (h : decideRemove s id = .proceed) :
    (lookup s.installed id).isSome ∧ s.default ≠ some id ∧ s.inUse.contains id = false := by
  unfold decideRemove at h
  cases hl : lookup s.installed id with
  | none => rw [hl] at h; simp at h
  | some d =>
    rw [hl] at h
    by_cases hd : s.default = some id
    · simp [hd] at h
    · cases hu : s.inUse.contains id
      · exact ⟨rfl, hd, rfl⟩
      · rw [hu] at h; simp [hd] at h

theorem decideDefault_proceed {s : Store} {id : String} {usable : Bool}
    (h : decideDefault s id usable = .proceed) : (lookup s.installed id).isSome ∧ usable = true := by
  unfold decideDefault at h
  cases hl : lookup s.installed id with
  | none => rw [hl] at h; simp at h
  | some d =>
    rw [hl] at h
    cases usable <;> simp at h ⊢

/-! ## Specifications and claims -/

/-- A store is well formed when its default toolchain is installed. -/
def WellFormed (s : Store) : Prop :=
  ∀ d, s.default = some d → (lookup s.installed d).isSome

/-- The type of an install step. -/
abbrev InstallStep := Store → String → String → Bool → Bool → Store

/-- An install keeps a well-formed store well formed. -/
@[lungo_spec "lungo.state"]
def InstallKeepsDefaultInstalled (f : InstallStep) : Prop :=
  ∀ s id digest usable completed, WellFormed s → WellFormed (f s id digest usable completed)

/-- An install never gives an installed id another archive, and leaves every
other installed toolchain as it was. -/
@[lungo_spec "lungo.state"]
def InstallNeverOverwrites (f : InstallStep) : Prop :=
  ∀ s id digest usable completed x d, lookup s.installed x = some d →
    lookup (f s id digest usable completed).installed x = some d

/-- A refused or failed install changes nothing: one the catalog does not
allow, one whose id is installed already, and one with a stage that did not
complete. -/
@[lungo_spec "lungo.state"]
def InstallFailureKeepsState (f : InstallStep) : Prop :=
  ∀ s id digest usable completed,
    (usable = false ∨ decideInstall s id digest ≠ .proceed ∨ completed = false) →
      f s id digest usable completed = s

/-- An install the catalog allows, of an id that is not installed, whose every
stage completed, installs exactly that archive and changes neither the default
nor what is in use. -/
@[lungo_spec "lungo.state"]
def InstallInstalls (f : InstallStep) : Prop :=
  ∀ s id digest, lookup s.installed id = none →
    let s' := f s id digest true true
    lookup s'.installed id = some digest ∧ s'.default = s.default ∧ s'.inUse = s.inUse

@[lungo_claim "lungo.law" subject install spec InstallKeepsDefaultInstalled]
theorem install_keeps_default_installed : InstallKeepsDefaultInstalled install := by
  intro s id digest usable completed hw d hd
  rcases install_cases s id digest usable completed with h | ⟨_, _, _, h⟩
  · rw [h] at hd ⊢; exact hw d hd
  · rw [h] at hd ⊢
    exact lookup_cons_isSome _ _ _ (hw d hd)

@[lungo_claim "lungo.law" subject install spec InstallNeverOverwrites]
theorem install_never_overwrites : InstallNeverOverwrites install := by
  intro s id digest usable completed x d hx
  rcases install_cases s id digest usable completed with h | ⟨_, hp, _, h⟩
  · rw [h]; exact hx
  · rw [h]
    have hnone := decideInstall_proceed hp
    have hne : id ≠ x := by
      intro e; rw [e] at hnone; rw [hnone] at hx; cases hx
    show lookup (⟨id, digest⟩ :: s.installed) x = some d
    rw [lookup_cons_other (i := ⟨id, digest⟩) hne]
    exact hx

@[lungo_claim "lungo.law" subject install spec InstallFailureKeepsState]
theorem install_failure_keeps_state : InstallFailureKeepsState install := by
  intro s id digest usable completed h
  unfold install
  rcases h with h | h | h
  · simp [h]
  · cases usable <;> simp [h]
  · cases usable <;> simp [h]

@[lungo_claim "lungo.law" subject install spec InstallInstalls]
theorem install_installs : InstallInstalls install := by
  intro s id digest hnone
  have hp : decideInstall s id digest = .proceed := by simp [decideInstall, hnone]
  have h : install s id digest true true = { s with installed := ⟨id, digest⟩ :: s.installed } := by
    simp [install, hp]
  refine ⟨?_, ?_, ?_⟩ <;> simp [h, lookup]

/-- The type of a removal step. -/
abbrev RemoveStep := Store → String → Store

/-- A removal keeps a well-formed store well formed: the default is never
removed. -/
@[lungo_spec "lungo.state"]
def RemoveKeepsDefaultInstalled (f : RemoveStep) : Prop :=
  ∀ s id, WellFormed s → WellFormed (f s id)

/-- A removal never removes a toolchain that a running operation holds, nor changes
any toolchain but the one removed. -/
@[lungo_spec "lungo.state"]
def RemoveSparesOthersAndInUse (f : RemoveStep) : Prop :=
  ∀ s id x, (x ≠ id ∨ s.inUse.contains x = true) →
    lookup (f s id).installed x = lookup s.installed x

/-- A removal that proceeds leaves the id not installed; one that does not
changes nothing. -/
@[lungo_spec "lungo.state"]
def RemoveRemovesOrKeeps (f : RemoveStep) : Prop :=
  ∀ s id, (decideRemove s id = .proceed → lookup (f s id).installed id = none) ∧
    (decideRemove s id ≠ .proceed → f s id = s)

theorem lookup_filter_self (l : List Installed) (x : String) :
    lookup (l.filter (fun i => i.id != x)) x = none := by
  induction l with
  | nil => rfl
  | cons i rest ih =>
    rw [List.filter_cons]
    by_cases hx : i.id = x
    · have hb : (i.id != x) = false := by simp [hx]
      rw [hb]
      simp only [Bool.false_eq_true, ite_false]
      exact ih
    · have hb : (i.id != x) = true := by simp [hx]
      rw [hb]
      simp only [ite_true]
      rw [lookup_cons_other hx]
      exact ih

@[lungo_claim "lungo.law" subject remove spec RemoveKeepsDefaultInstalled]
theorem remove_keeps_default_installed : RemoveKeepsDefaultInstalled remove := by
  intro s id hw d hd
  unfold remove at hd ⊢
  by_cases hp : decideRemove s id = .proceed
  · simp only [hp, ite_true] at hd ⊢
    have ⟨_, hdef, _⟩ := decideRemove_proceed hp
    have hne : d ≠ id := by intro e; rw [e] at hd; exact hdef hd
    rw [lookup_filter_other _ hne]
    exact hw d hd
  · simp only [hp, ite_false] at hd ⊢
    exact hw d hd

@[lungo_claim "lungo.law" subject remove spec RemoveSparesOthersAndInUse]
theorem remove_spares_others_and_in_use : RemoveSparesOthersAndInUse remove := by
  intro s id x hx
  unfold remove
  by_cases hp : decideRemove s id = .proceed
  · simp only [hp, ite_true]
    have ⟨_, _, hnu⟩ := decideRemove_proceed hp
    have hne : x ≠ id := by
      rcases hx with h | h
      · exact h
      · intro e; rw [e] at h; rw [h] at hnu; exact Bool.noConfusion hnu
    exact lookup_filter_other _ hne
  · simp [hp]

@[lungo_claim "lungo.law" subject remove spec RemoveRemovesOrKeeps]
theorem remove_removes_or_keeps : RemoveRemovesOrKeeps remove := by
  intro s id
  constructor
  · intro hp
    simp only [remove, hp, ite_true]
    exact lookup_filter_self _ _
  · intro hp
    simp [remove, hp]

/-- The type of a default step. -/
abbrev DefaultStep := Store → String → Bool → Store

/-- Making a toolchain the default keeps a well-formed store well formed: only an
installed toolchain becomes the default. -/
@[lungo_spec "lungo.state"]
def DefaultIsInstalled (f : DefaultStep) : Prop :=
  ∀ s id usable, WellFormed s → WellFormed (f s id usable)

/-- Only a toolchain the catalog allows becomes the default, and the step changes
nothing else. -/
@[lungo_spec "lungo.state"]
def DefaultNeedsCatalog (f : DefaultStep) : Prop :=
  ∀ s id usable, (f s id usable).installed = s.installed ∧ (f s id usable).inUse = s.inUse ∧
    ((f s id usable).default = some id ∧ s.default ≠ some id → usable = true)

@[lungo_claim "lungo.law" subject setDefault spec DefaultIsInstalled]
theorem setDefault_is_installed : DefaultIsInstalled setDefault := by
  intro s id usable hw d hd
  unfold setDefault at hd ⊢
  by_cases hp : decideDefault s id usable = .proceed
  · simp only [hp, ite_true] at hd ⊢
    simp at hd
    rw [← hd]
    exact (decideDefault_proceed hp).1
  · simp only [hp, ite_false] at hd ⊢
    exact hw d hd

@[lungo_claim "lungo.law" subject setDefault spec DefaultNeedsCatalog]
theorem setDefault_needs_catalog : DefaultNeedsCatalog setDefault := by
  intro s id usable
  unfold setDefault
  split
  · next hp => exact ⟨rfl, rfl, fun _ => (decideDefault_proceed hp).2⟩
  · next hp => exact ⟨rfl, rfl, fun ⟨h1, h2⟩ => absurd h1 h2⟩

end Rack.ToolchainStore
