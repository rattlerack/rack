/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the ledger's events guarantee, proved, and registered with lungo as
claims about `apply`: every accepted event keeps the ledger well formed and
breaks nothing a client checks of a newer catalog (no record dropped or
changed, no revoked record restored, no support withdrawn), no version is
published twice, only a can's owner publishes it, a publication needs an
active toolchain and usable dependencies, a registry that asks for a second person's
review of each release holds none without one, and the ledger never passes its capacity.
-/
import Lungo
import RackFormal.Catalog
import RackFormal.CatalogLaws
import RackFormal.Ledger

namespace Rack.Ledger

open Rack.Catalog

/-! ## Lemmas about lists -/

/-- In a list whose keys are distinct, the first element with an element's key
is that element. -/
theorem find?_self {α β : Type} [DecidableEq β] (k : α → β) (p : α → Bool) {o : α}
    (hp : ∀ n, p n = true ↔ k n = k o) :
    ∀ {l : List α}, (l.map k).Nodup → o ∈ l → l.find? p = some o
  | [], _, ho => absurd ho (List.not_mem_nil)
  | a :: t, hn, ho => by
    rw [List.map_cons, List.nodup_cons] at hn
    rw [List.find?_cons]
    cases List.mem_cons.mp ho with
    | inl h => subst h; simp [(hp o).mpr rfl]
    | inr h =>
      have hne : k a ≠ k o := by
        intro e
        exact hn.1 (e ▸ List.mem_map_of_mem h)
      have : p a = false := by
        cases hpa : p a
        · rfl
        · exact absurd ((hp a).mp hpa) hne
      rw [this]
      exact find?_self k p hp hn.2 h

/-- No element of a list has a key that `find?` does not find. -/
theorem not_mem_keys_of_find?_none {α β : Type} [DecidableEq β] (k : α → β) (p : α → Bool) {x : β}
    (hp : ∀ n, p n = true ↔ k n = x) {l : List α} (h : l.find? p = none) : x ∉ l.map k := by
  intro hx
  obtain ⟨n, hn, hk⟩ := List.mem_map.mp hx
  have := List.find?_eq_none.mp h n hn
  exact this ((hp n).mpr hk)

/-- `find?` over a list mapped by a function that keeps what the predicate
reads. -/
theorem find?_map_keep {α : Type} (p : α → Bool) (f : α → α) (hf : ∀ x, p (f x) = p x) (l : List α) :
    (l.map f).find? p = (l.find? p).map f := by
  rw [List.find?_map]
  congr 1
  have : (p ∘ f) = p := funext (fun x => hf x)
  rw [this]

theorem firstReason_of_all_none : ∀ {l : List (Option Reason)}, (∀ x ∈ l, x = none) → firstReason l = none
  | [], _ => rfl
  | x :: rest, h => by
    have hx : x = none := h x (List.mem_cons_self ..)
    subst hx
    simp only [firstReason]
    exact firstReason_of_all_none (fun y hy => h y (List.mem_cons_of_mem _ hy))

theorem preservationBreak_of {t s : Snapshot}
    (hs : ∀ o ∈ t.toolchains, toolchainBreak o s.toolchains = none) (hp : ∀ o ∈ t.cans, canBreak o s.cans = none) :
    preservationBreak t s = none := by
  unfold preservationBreak
  apply firstReason_of_all_none
  intro x hx
  cases List.mem_append.mp hx with
  | inl h =>
    obtain ⟨o, ho, e⟩ := List.mem_map.mp h
    rw [← e]; exact hs o ho
  | inr h =>
    obtain ⟨o, ho, e⟩ := List.mem_map.mp h
    rw [← e]; exact hp o ho

theorem toolchainBreak_of {o n : ToolchainRec} {news : List ToolchainRec}
    (hf : news.find? (fun x => x.id == o.id) = some n) (hi : n.immutable = o.immutable)
    (hr : o.status = .revoked → n.status = .revoked) : toolchainBreak o news = none := by
  unfold toolchainBreak
  rw [hf]
  simp only [hi, ne_eq, not_true_eq_false, ite_false]
  by_cases h : o.status = .revoked
  · simp [h, hr h]
  · simp [h]

theorem canBreak_of {o n : CanRec} {news : List CanRec}
    (hf : news.find? (fun x => x.name == o.name && x.version == o.version) = some n)
    (hi : n.immutable = o.immutable) (hr : o.state = .revoked → n.state = .revoked)
    (hs : ∀ s ∈ o.supported, s ∈ n.supported) (hp : ∀ r ∈ o.reports, r ∈ n.reports) :
    canBreak o news = none := by
  unfold canBreak
  rw [hf]
  simp only [hi, ne_eq, not_true_eq_false, ite_false]
  have hsx : ¬ ∃ x, x ∈ o.supported ∧ ¬ x ∈ n.supported := fun ⟨x, hx, hn⟩ => hn (hs x hx)
  have hpx : ∀ (a b : String), (a, b) ∈ o.reports → (a, b) ∈ n.reports := fun a b h => hp (a, b) h
  by_cases h : o.state = .revoked
  · simp [h, hr h, hsx]; exact hpx
  · simp [h, hsx]; exact hpx

/-! ## Lemmas about the ledger -/

/-- The parts of a ledger a client's check of a newer catalog reads. -/
def snap (l : Ledger) : Snapshot := ⟨0, "", none, l.toolchains, l.cans⟩

/-- A release's identity. -/
def key (p : CanRec) : String × String := (p.name, p.version)

/-- A ledger is well formed when its toolchain ids and release identities are
distinct, it is within its capacity, and every can with a release has an
owner. -/
def WellFormed (l : Ledger) : Prop :=
  (l.toolchains.map (·.id)).Nodup ∧ (l.cans.map key).Nodup ∧ l.cans.length ≤ maxReleases ∧
    ∀ p ∈ l.cans, (ownerOf l p.name).isSome

theorem toolchain_find_self {l : List ToolchainRec} (hn : (l.map (·.id)).Nodup) {o : ToolchainRec} (ho : o ∈ l) :
    l.find? (fun x => x.id == o.id) = some o :=
  find?_self (·.id) _ (fun n => by simp) hn ho

theorem can_find_self {l : List CanRec} (hn : (l.map key).Nodup) {o : CanRec} (ho : o ∈ l) :
    l.find? (fun x => x.name == o.name && x.version == o.version) = some o :=
  find?_self key _ (fun n => by simp [key]) hn ho

theorem toolchains_kept (l : List ToolchainRec) (hn : (l.map (·.id)).Nodup) : ∀ o ∈ l, toolchainBreak o l = none :=
  fun _ ho => toolchainBreak_of (toolchain_find_self hn ho) rfl id

theorem cans_kept (l : List CanRec) (hn : (l.map key).Nodup) : ∀ o ∈ l, canBreak o l = none :=
  fun _ ho => canBreak_of (can_find_self hn ho) rfl id (fun _ h => h) (fun _ h => h)

theorem findToolchain_self {l : Ledger} (hn : (l.toolchains.map (·.id)).Nodup) {o : ToolchainRec} (ho : o ∈ l.toolchains) :
    findToolchain l o.id = some o := toolchain_find_self hn ho

theorem findRelease_self {l : Ledger} (hn : (l.cans.map key).Nodup) {o : CanRec} (ho : o ∈ l.cans) :
    findRelease l o.name o.version = some o := can_find_self hn ho

theorem find?_append_some {α : Type} {p : α → Bool} {l₁ : List α} {o : α} (l₂ : List α)
    (h : l₁.find? p = some o) : (l₁ ++ l₂).find? p = some o := by
  rw [List.find?_append, h]; rfl

theorem not_mem_toolchain_ids {l : Ledger} {id : String} (h : findToolchain l id = none) : id ∉ l.toolchains.map (·.id) :=
  not_mem_keys_of_find?_none (·.id) _ (fun n => by simp) h

theorem not_mem_keys {l : Ledger} {name version : String} (h : findRelease l name version = none) :
    (name, version) ∉ l.cans.map key :=
  not_mem_keys_of_find?_none key _ (fun n => by simp [key]) h

theorem nodup_append_single {α : Type} {l : List α} {x : α} (hn : l.Nodup) (hx : x ∉ l) : (l ++ [x]).Nodup := by
  rw [List.nodup_append]
  refine ⟨hn, (by simp), ?_⟩
  intro a ha b hb e
  rw [List.mem_singleton] at hb
  subst hb; subst e; exact hx ha

/-- An owner list mapped by a function that keeps each entry's can keeps
every can's owner present or absent. -/
theorem ownerOf_isSome_map {l : Ledger} (g : String × String → String × String) (hg : ∀ x, (g x).1 = x.1)
    (name : String) : ((l.owners.map g).find? (fun o => o.1 == name)).isSome = (ownerOf l name).isSome := by
  rw [find?_map_keep _ g (fun x => by simp [hg x])]
  simp [ownerOf]

theorem ownerOf_append_of_isSome {l : Ledger} {name : String} (extra : List (String × String))
    (h : (ownerOf l name).isSome) : ((l.owners ++ extra).find? (fun o => o.1 == name)).map (·.2) = ownerOf l name := by
  unfold ownerOf at h ⊢
  cases hf : l.owners.find? (fun o => o.1 == name) with
  | none => rw [hf] at h; simp at h
  | some o => rw [find?_append_some _ hf]

/-! ## Specifications and claims -/

/-- The type of the ledger's step. -/
abbrev Step := Ledger → Event → Outcome

/-- An accepted event keeps a well-formed ledger well formed, and a catalog of
the ledger after it is a valid successor of one before it: it drops and changes
no record, restores no revoked record, and withdraws no supported toolchain or proof
report (`Rack.Catalog.preservationBreak`). -/
@[lungo_spec "lungo.state"]
def AppendOnly (f : Step) : Prop :=
  ∀ l e l', WellFormed l → f l e = .ok l' → WellFormed l' ∧ preservationBreak (snap l) (snap l') = none

/-- A version that is catalogued is never published again, nor one that differs from it in build metadata
or in the case of letters alone. -/
@[lungo_spec "lungo.state"]
def NoOverwrite (f : Step) : Prop :=
  ∀ l name version immutable reviewed toolchain report submitter deps, (∃ p ∈ l.cans, p.name = name ∧ slot p.version = slot version) →
    f l (.publish name version immutable reviewed toolchain report submitter deps) = .refused .duplicateVersion

/-- Only a can's owner publishes it, and the first publisher of a can
becomes its owner. -/
@[lungo_spec "lungo.state"]
def OwnerPublishes (f : Step) : Prop :=
  ∀ l name version immutable reviewed toolchain report submitter deps l',
    f l (.publish name version immutable reviewed toolchain report submitter deps) = .ok l' →
      (ownerOf l name = none ∨ ownerOf l name = some submitter) ∧ ownerOf l' name = some submitter

/-- A release is catalogued, or gains a toolchain, only against an active toolchain, and
only when each dependency's minimum version is an active release checked
against that toolchain. -/
@[lungo_spec "lungo.state"]
def NeedsUsableInputs (f : Step) : Prop :=
  (∀ l name version immutable reviewed toolchain report submitter deps l',
    f l (.publish name version immutable reviewed toolchain report submitter deps) = .ok l' →
      toolchainUsable l toolchain = true ∧ deps.all (depUsable l toolchain) = true) ∧
  (∀ l name version immutable toolchain report deps l',
    f l (.attest name version immutable toolchain report deps) = .ok l' →
      toolchainUsable l toolchain = true ∧ deps.all (depUsable l toolchain) = true)

/-- No event changes whether the registry asks for a second person's review, and
one that asks for it, whose releases all have it, takes no release without. -/
@[lungo_spec "lungo.state"]
def ReviewHeld (f : Step) : Prop :=
  ∀ l e l', f l e = .ok l' → l'.reviewOptional = l.reviewOptional ∧
    (l.reviewOptional = false → (∀ r ∈ l.cans, r.reviewed = true) → ∀ r ∈ l'.cans, r.reviewed = true)

theorem ok_inj {a b : Ledger} (h : Outcome.ok a = Outcome.ok b) : a = b := by cases h; rfl

theorem addToolchain_ok {l l' : Ledger} {s : ToolchainRec} (hw : WellFormed l) (h : apply l (.addToolchain s) = .ok l') :
    WellFormed l' ∧ preservationBreak (snap l) (snap l') = none := by
  obtain ⟨hn, hk, hc, ho⟩ := hw
  simp only [apply] at h
  split at h
  · cases h
  split at h
  · cases h
  next hnone _ =>
  have e := ok_inj h; subst e
  have hfind : findToolchain l s.id = none := by simpa using hnone
  refine ⟨⟨?_, hk, hc, ho⟩, ?_⟩
  · rw [List.map_append]; exact nodup_append_single hn (not_mem_toolchain_ids hfind)
  · apply preservationBreak_of
    · intro o hm
      exact toolchainBreak_of (find?_append_some _ (toolchain_find_self hn hm)) rfl id
    · exact cans_kept _ hk

theorem setToolchain_ok {l l' : Ledger} {id : String} {st : Status} (hw : WellFormed l)
    (h : apply l (.setToolchain id st) = .ok l') : WellFormed l' ∧ preservationBreak (snap l) (snap l') = none := by
  obtain ⟨hn, hk, hc, ho⟩ := hw
  simp only [apply] at h
  split at h
  · cases h
  next s hs =>
  split at h
  · cases h
  next ht =>
  have e := ok_inj h; subst e
  let f := fun x : ToolchainRec => if x.id == id then { x with status := st } else x
  have hid : ∀ x, (f x).id = x.id := by intro x; simp only [f]; split <;> rfl
  have himm : ∀ x, (f x).immutable = x.immutable := by intro x; simp only [f]; split <;> rfl
  have hids : (l.toolchains.map f).map (·.id) = l.toolchains.map (·.id) := by
    rw [List.map_map]; congr 1; funext x; exact hid x
  refine ⟨⟨?_, hk, hc, ho⟩, ?_⟩
  · show ((l.toolchains.map f).map (·.id)).Nodup
    rw [hids]; exact hn
  · apply preservationBreak_of
    · intro o hm
      have hfind : (l.toolchains.map f).find? (fun x => x.id == o.id) = some (f o) := by
        rw [find?_map_keep _ f (fun x => by simp [hid x]), toolchain_find_self hn hm]; rfl
      refine toolchainBreak_of hfind (himm o) ?_
      intro hrev
      by_cases hio : o.id = id
      · have : findToolchain l id = some o := hio ▸ findToolchain_self hn hm
        rw [this] at hs
        cases hs
        simp [transition, hrev] at ht
      · simp only [f]; simp [hio, hrev]
    · exact cans_kept _ hk

theorem publish_ok {l l' : Ledger} {name version immutable : String} {reviewed : Bool} {toolchain report submitter : String}
    {deps : List (String × String)} (hw : WellFormed l)
    (h : apply l (.publish name version immutable reviewed toolchain report submitter deps) = .ok l') :
    WellFormed l' ∧ preservationBreak (snap l) (snap l') = none := by
  obtain ⟨hn, hk, hc, ho⟩ := hw
  simp only [apply] at h
  split at h
  · cases h
  next hdup =>
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  next hcap =>
  have e := ok_inj h; subst e
  have hnone : findRelease l name version = none := by
    apply List.find?_eq_none.mpr
    intro p hp e
    simp only [Bool.and_eq_true, beq_iff_eq] at e
    exact hdup (List.any_eq_true.mpr ⟨p, hp, by simp [e.1, e.2]⟩)
  refine ⟨⟨hn, ?_, ?_, ?_⟩, ?_⟩
  · show ((l.cans ++ [newRelease name version immutable reviewed toolchain report]).map key).Nodup
    rw [List.map_append]
    exact nodup_append_single hk (not_mem_keys hnone)
  · show (l.cans ++ [newRelease name version immutable reviewed toolchain report]).length ≤ maxReleases
    simp only [List.length_append, List.length_singleton]; omega
  · intro p hp
    show ((((if (ownerOf l name).isSome then l.owners else l.owners ++ [(name, submitter)])).find?
      (fun o => o.1 == p.name)).map (·.2)).isSome
    have hnew : p ∈ l.cans ∨ p = newRelease name version immutable reviewed toolchain report := by
      cases List.mem_append.mp hp with
      | inl h => exact Or.inl h
      | inr h => exact Or.inr (List.mem_singleton.mp h)
    by_cases hown : (ownerOf l name).isSome
    · simp only [hown, ite_true]
      cases hnew with
      | inl h => exact ho p h
      | inr h => subst h; exact hown
    · have hf : (ownerOf l name).isSome = false := by simpa using hown
      rw [hf]; simp only [Bool.false_eq_true, ite_false]
      cases hnew with
      | inl h => rw [ownerOf_append_of_isSome _ (ho p h)]; exact ho p h
      | inr h =>
        subst h
        have hn0 : l.owners.find? (fun o => o.1 == name) = none := by
          unfold ownerOf at hown; cases hf : l.owners.find? (fun o => o.1 == name) <;> simp_all
        simp [newRelease, List.find?_append, hn0]
  · apply preservationBreak_of
    · exact toolchains_kept _ hn
    · intro o hm
      exact canBreak_of (find?_append_some _ (can_find_self hk hm)) rfl id (fun _ h => h) (fun _ h => h)

/-- A change to the releases that keeps each one's identity, immutable digest
and owner's can, takes no toolchain or proof report away, and leaves a revoked
release revoked, keeps the ledger well formed and append-only. -/
theorem map_cans_ok {l : Ledger} (f : CanRec → CanRec) (hw : WellFormed l)
    (hkey : ∀ x, key (f x) = key x) (himm : ∀ x, (f x).immutable = x.immutable)
    (hsup : ∀ x, ∀ s ∈ x.supported, s ∈ (f x).supported) (hrep : ∀ x, ∀ r ∈ x.reports, r ∈ (f x).reports)
    (hrev : ∀ x ∈ l.cans, x.state = .revoked → (f x).state = .revoked) :
    WellFormed { l with cans := l.cans.map f } ∧
      preservationBreak (snap l) (snap { l with cans := l.cans.map f }) = none := by
  obtain ⟨hn, hk, hc, ho⟩ := hw
  have hname : ∀ x, (f x).name = x.name := fun x => congrArg Prod.fst (hkey x)
  have hkeys : (l.cans.map f).map key = l.cans.map key := by
    rw [List.map_map]; congr 1; funext x; exact hkey x
  refine ⟨⟨hn, ?_, ?_, ?_⟩, ?_⟩
  · show ((l.cans.map f).map key).Nodup
    rw [hkeys]; exact hk
  · show (l.cans.map f).length ≤ maxReleases
    rw [List.length_map]; exact hc
  · intro p hp
    obtain ⟨q, hq, e⟩ := List.mem_map.mp hp
    subst e
    show (ownerOf l (f q).name).isSome
    rw [hname]; exact ho q hq
  · apply preservationBreak_of
    · exact toolchains_kept _ hn
    · intro o hm
      have hp : ∀ x, ((fun x : CanRec => x.name == o.name && x.version == o.version) (f x)) =
          (fun x : CanRec => x.name == o.name && x.version == o.version) x := by
        intro x
        have e := hkey x
        simp only [key, Prod.mk.injEq] at e
        simp [e.1, e.2]
      have hfind : (l.cans.map f).find? (fun x => x.name == o.name && x.version == o.version) = some (f o) := by
        rw [find?_map_keep _ f hp, can_find_self hk hm]; rfl
      exact canBreak_of hfind (himm o) (hrev o hm) (hsup o) (hrep o)

theorem attest_ok {l l' : Ledger} {name version immutable toolchain report : String} {deps : List (String × String)}
    (hw : WellFormed l) (h : apply l (.attest name version immutable toolchain report deps) = .ok l') :
    WellFormed l' ∧ preservationBreak (snap l) (snap l') = none := by
  simp only [apply] at h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  have e := ok_inj h; subst e
  apply map_cans_ok _ hw
  · intro x; simp only [key]; split <;> rfl
  · intro x; split <;> rfl
  · intro x s hs; split
    · exact List.mem_append_left _ hs
    · exact hs
  · intro x r hr; split
    · exact List.mem_append_left _ hr
    · exact hr
  · intro x _ hx; split
    · exact hx
    · exact hx

theorem setRelease_ok {l l' : Ledger} {name version : String} {st : Status} (hw : WellFormed l)
    (h : apply l (.setRelease name version st) = .ok l') :
    WellFormed l' ∧ preservationBreak (snap l) (snap l') = none := by
  have hk := hw.2.1
  simp only [apply] at h
  split at h
  · cases h
  next r hr =>
  split at h
  · cases h
  next ht =>
  have e := ok_inj h; subst e
  apply map_cans_ok _ hw
  · intro x; simp only [key]; split <;> rfl
  · intro x; split <;> rfl
  · intro x s hs; split
    · exact hs
    · exact hs
  · intro x r hr; split
    · exact hr
    · exact hr
  · intro x hm hx
    split
    · next hi =>
      have hkx : x.name = name ∧ x.version = version := by simpa [isRelease] using hi
      have : findRelease l name version = some x := hkx.1 ▸ hkx.2 ▸ findRelease_self hk hm
      rw [this] at hr
      cases hr
      simp [transition, hx] at ht
    · exact hx

theorem setOwner_ok {l l' : Ledger} {name owner : String} (hw : WellFormed l)
    (h : apply l (.setOwner name owner) = .ok l') :
    WellFormed l' ∧ preservationBreak (snap l) (snap l') = none := by
  obtain ⟨hn, hk, hc, ho⟩ := hw
  simp only [apply] at h
  split at h
  · cases h
  split at h
  · cases h
  have e := ok_inj h; subst e
  let g := fun x : String × String => if x.1 == name then (name, owner) else x
  have hg : ∀ x, (g x).1 = x.1 := by
    intro x; simp only [g]; split
    · next hx => simpa using (beq_iff_eq.mp hx).symm
    · rfl
  refine ⟨⟨hn, hk, hc, ?_⟩, ?_⟩
  · intro p hp
    show (((l.owners.map g).find? (fun o => o.1 == p.name)).map (·.2)).isSome
    rw [Option.isSome_map, ownerOf_isSome_map g hg]
    exact ho p hp
  · exact preservationBreak_of (toolchains_kept _ hn) (cans_kept _ hk)

@[lungo_claim "lungo.law" subject apply spec AppendOnly]
theorem apply_append_only : AppendOnly apply := by
  intro l e l' hw h
  cases e with
  | addToolchain s => exact addToolchain_ok hw h
  | setToolchain id st => exact setToolchain_ok hw h
  | publish name version immutable reviewed toolchain report submitter deps => exact publish_ok hw h
  | attest name version immutable toolchain report deps => exact attest_ok hw h
  | setRelease name version st => exact setRelease_ok hw h
  | setOwner name owner => exact setOwner_ok hw h

@[lungo_claim "lungo.law" subject apply spec NoOverwrite]
theorem apply_no_overwrite : NoOverwrite apply := by
  intro l name version immutable reviewed toolchain report submitter deps h
  obtain ⟨p, hp, e, k⟩ := h
  have h : taken l name version = true := List.any_eq_true.mpr ⟨p, hp, by simp [e, k]⟩
  simp [apply, h]

@[lungo_claim "lungo.law" subject apply spec OwnerPublishes]
theorem apply_owner_publishes : OwnerPublishes apply := by
  intro l name version immutable reviewed toolchain report submitter deps l' h
  simp only [apply] at h
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  next hother =>
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  have e := ok_inj h; subst e
  have hown : ownerOf l name = none ∨ ownerOf l name = some submitter := by
    unfold ownedByOther at hother
    cases hf : ownerOf l name with
    | none => exact Or.inl rfl
    | some o => rw [hf] at hother; right; simpa using hother
  refine ⟨hown, ?_⟩
  show ((((if (ownerOf l name).isSome then l.owners else l.owners ++ [(name, submitter)])).find?
    (fun o => o.1 == name)).map (·.2)) = some submitter
  cases hown with
  | inl hn =>
    have hf : l.owners.find? (fun o => o.1 == name) = none := by
      unfold ownerOf at hn; cases hx : l.owners.find? (fun o => o.1 == name) <;> simp_all
    simp [hn, List.find?_append, hf]
  | inr hs =>
    have hsome : (ownerOf l name).isSome = true := by simp [hs]
    simp only [hsome, ite_true]
    exact hs

/-- A change to the releases that keeps each one's review keeps every release reviewed. -/
theorem map_reviewed {l : List CanRec} (f : CanRec → CanRec) (hf : ∀ x, (f x).reviewed = x.reviewed)
    (h : ∀ r ∈ l, r.reviewed = true) : ∀ r ∈ l.map f, r.reviewed = true := by
  intro r hr
  obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hr
  rw [hf]; exact h x hx

@[lungo_claim "lungo.law" subject apply spec ReviewHeld]
theorem apply_review_held : ReviewHeld apply := by
  intro l e l' h
  cases e with
  | addToolchain s =>
    simp only [apply] at h
    repeat' split at h
    all_goals first | cases h; done | (have e := ok_inj h; subst e; exact ⟨rfl, fun _ hr => hr⟩)
  | setToolchain id st =>
    simp only [apply] at h
    repeat' split at h
    all_goals first | cases h; done | (have e := ok_inj h; subst e; exact ⟨rfl, fun _ hr => hr⟩)
  | publish name version immutable reviewed toolchain report submitter deps =>
    simp only [apply] at h
    split at h
    · cases h
    split at h
    · cases h
    next hrev =>
    repeat' split at h
    all_goals first
      | cases h; done
      | (have e := ok_inj h
         subst e
         refine ⟨rfl, fun hreq hr r hm => ?_⟩
         cases List.mem_append.mp hm with
         | inl hm => exact hr r hm
         | inr hm => rw [List.mem_singleton.mp hm]; simpa [hreq, newRelease] using hrev)
  | attest name version immutable toolchain report deps =>
    simp only [apply] at h
    repeat' split at h
    all_goals first
      | cases h; done
      | (have e := ok_inj h; subst e
         exact ⟨rfl, fun _ hr => map_reviewed _ (fun x => by split <;> rfl) hr⟩)
  | setRelease name version st =>
    simp only [apply] at h
    repeat' split at h
    all_goals first
      | cases h; done
      | (have e := ok_inj h; subst e
         exact ⟨rfl, fun _ hr => map_reviewed _ (fun x => by split <;> rfl) hr⟩)
  | setOwner name owner =>
    simp only [apply] at h
    repeat' split at h
    all_goals first | cases h; done | (have e := ok_inj h; subst e; exact ⟨rfl, fun _ hr => hr⟩)

@[lungo_claim "lungo.law" subject apply spec NeedsUsableInputs]
theorem apply_needs_usable_inputs : NeedsUsableInputs apply := by
  constructor
  · intro l name version immutable reviewed toolchain report submitter deps l' h
    simp only [apply] at h
    split at h
    · cases h
    split at h
    · cases h
    split at h
    · cases h
    split at h
    · cases h
    next hs =>
    split at h
    · cases h
    next hd =>
    exact ⟨by simpa using hs, by simpa using hd⟩
  · intro l name version immutable toolchain report deps l' h
    simp only [apply] at h
    split at h
    · cases h
    split at h
    · cases h
    split at h
    · cases h
    split at h
    · cases h
    split at h
    · cases h
    next hs =>
    split at h
    · cases h
    next hd =>
    exact ⟨by simpa using hs, by simpa using hd⟩

end Rack.Ledger
