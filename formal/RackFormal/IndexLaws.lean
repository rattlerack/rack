/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What following the index of cans guarantees, proved, and registered with lungo
as claims about `plan`, `permit` and `next`: doing the plan makes the registry agree
with the index, a registry that agrees has nothing done to it, a published
version keeps its source and stays revoked once it is, only what is new is
published and only as its owner's, and nobody changes another's entry except a
maintainer who withdraws a version; and a can is built only once its entry
passed and a maintainer approved it, and may be merged only once it was built.
-/
import Lungo
import RackFormal.Catalog
import RackFormal.Index

namespace Rack.Index

open Rack.Catalog (Status)

/-! ## What the steps do -/

/-- The registry after a step. -/
def perform (r : Listing) : Step → Listing
  | .setOwner name owner =>
    { r with owners := r.owners.map (fun x => if x.1 = name then (name, owner) else x) }
  | .setState name version state =>
    { r with releases := r.releases.map (fun x =>
        if x.name = name ∧ x.version = version then { x with state := state } else x) }
  | .publish w owner =>
    { releases := r.releases ++ [w],
      owners := if (ownerOf r.owners w.name).isSome then r.owners else r.owners ++ [(w.name, owner)] }

/-- The registry has what the index says: each published version is in the index
as it is, each version active in the index is published, and each can has the
owner the index gives it. -/
def Agrees (index registry : Listing) : Prop :=
  (∀ p ∈ registry.releases, find index.releases p.name p.version = some p) ∧
  (∀ w ∈ index.releases, w.state = .active → (find registry.releases w.name w.version).isSome = true) ∧
  (∀ o ∈ registry.owners, ∀ n, ownerOf index.owners o.1 = some n → n = o.2)

/-! ## Lemmas -/

theorem find_mem {l : List Release} {n v : String} {w : Release} (h : find l n v = some w) :
    w ∈ l ∧ w.name = n ∧ w.version = v := by
  have hp := List.find?_some h
  simp only [Bool.and_eq_true, beq_iff_eq] at hp
  exact ⟨List.mem_of_find?_eq_some h, hp.1, hp.2⟩

theorem find_isSome {l : List Release} {n v : String} :
    (find l n v).isSome = true ↔ ∃ w ∈ l, w.name = n ∧ w.version = v := by
  simp [find, List.find?_isSome]

theorem find_isNone {l : List Release} {n v : String} (h : (find l n v).isNone = true) :
    ∀ w ∈ l, ¬(w.name = n ∧ w.version = v) := by
  intro w hw e
  have := find_isSome.mpr ⟨w, hw, e⟩
  cases hf : find l n v <;> simp_all

/-- In a list with no version twice, a version is found as itself. -/
theorem find_self : ∀ {l : List Release}, firstRepeated l = none → ∀ w ∈ l, find l w.name w.version = some w
  | [], _, w, hw => by cases hw
  | p :: rest, h, w, hw => by
    unfold firstRepeated at h
    split at h
    · cases h
    next hp =>
    unfold find
    rw [List.find?_cons]
    cases List.mem_cons.mp hw with
    | inl e => subst e; simp
    | inr hr =>
      split
      next hk =>
        simp only [Bool.and_eq_true, beq_iff_eq] at hk
        exact absurd (find_isSome.mpr ⟨w, hr, hk.1.symm, hk.2.symm⟩) hp
      next => exact find_self h w hr

theorem ownerOf_mem {l : List (String × String)} {n o : String} (h : ownerOf l n = some o) : (n, o) ∈ l := by
  unfold ownerOf at h
  cases hf : l.find? (fun x => x.1 == n) with
  | none => simp [hf] at h
  | some x =>
    simp only [hf, Option.map_some, Option.some.injEq] at h
    have h1 := List.find?_some hf
    simp only [beq_iff_eq] at h1
    have := List.mem_of_find?_eq_some hf
    rw [← h1, ← h]; exact this

/-! ## What a plan's steps are -/

/-- A followable index: what `problem` finding nothing means. -/
structure Sound (i r : Listing) : Prop where
  once : ∀ w ∈ i.releases, find i.releases w.name w.version = some w
  owned : ∀ w ∈ i.releases, ∃ o, ownerOf i.owners w.name = some o
  kept : ∀ p ∈ r.releases, ∃ w, find i.releases p.name p.version = some w ∧ w.source = p.source ∧
    (p.state = .revoked → w.state = .revoked)

theorem sound_of {i r : Listing} (h : problem i r = none) : Sound i r := by
  unfold problem at h
  split at h
  · cases h
  next hrep =>
  split at h
  · cases h
  next hown =>
  refine ⟨find_self hrep, fun w hw => ?_, fun p hp => ?_⟩
  · have := List.find?_eq_none.mp hown w hw
    cases ho : ownerOf i.owners w.name with
    | none => simp [ho] at this
    | some o => exact ⟨o, rfl⟩
  · have hpr := List.findSome?_eq_none_iff.mp h p hp
    unfold releaseProblem at hpr
    split at hpr
    · cases hpr
    next w hw =>
    split at hpr
    · cases hpr
    next hs =>
    split at hpr
    · cases hpr
    next hr =>
    refine ⟨w, hw, by simpa using hs, fun hrev => ?_⟩
    by_cases hx : w.state = .revoked
    · exact hx
    · exact absurd ⟨hrev, hx⟩ hr

theorem steps_of {i r : Listing} {s : List Step} (h : plan i r = .steps s) :
    Sound i r ∧ s = r.owners.filterMap (ownerStep i.owners)
      ++ (r.releases.filterMap (stateStep i.releases)
        ++ i.releases.filterMap (publishStep i.owners r.releases)) := by
  unfold plan at h
  split at h
  · cases h
  next hp => exact ⟨sound_of hp, by injection h with h; exact h.symm⟩

theorem ownerStep_some {l : List (String × String)} {o : String × String} {st : Step} (h : ownerStep l o = some st) :
    ∃ n, ownerOf l o.1 = some n ∧ n ≠ o.2 ∧ st = .setOwner o.1 n := by
  unfold ownerStep at h
  split at h
  · cases h
  next n hn =>
  split at h
  · cases h
  next hne => exact ⟨n, hn, hne, by injection h with h; exact h.symm⟩

theorem stateStep_some {l : List Release} {p : Release} {st : Step} (h : stateStep l p = some st) :
    ∃ w, find l p.name p.version = some w ∧ w.state ≠ p.state ∧ st = .setState p.name p.version w.state := by
  unfold stateStep at h
  split at h
  · cases h
  next w hw =>
  split at h
  · cases h
  next hne => exact ⟨w, hw, hne, by injection h with h; exact h.symm⟩

theorem publishStep_some {os : List (String × String)} {l : List Release} {w : Release} {st : Step}
    (h : publishStep os l w = some st) :
    w.state = .active ∧ (find l w.name w.version).isNone = true ∧ ∃ o, ownerOf os w.name = some o ∧ st = .publish w o := by
  unfold publishStep at h
  split at h
  next hc =>
    obtain ⟨o, ho, e⟩ := Option.map_eq_some_iff.mp h
    exact ⟨hc.1, hc.2, o, ho, e.symm⟩
  · cases h

/-! ## Doing the owners' steps -/

theorem owners_done {i : List (String × String)} : ∀ (os : List (String × String)) (r : Listing),
    let r' := (os.filterMap (ownerStep i)).foldl perform r
    r'.releases = r.releases ∧
    (∀ o' ∈ r'.owners, ∃ o ∈ r.owners, o'.1 = o.1 ∧
      (o'.2 = o.2 ∧ (∀ x ∈ os, x.1 = o.1 → ownerStep i x = none) ∨ ownerOf i o'.1 = some o'.2))
  | [], r => ⟨rfl, fun o' h => ⟨o', h, rfl, Or.inl ⟨rfl, fun x hx => by cases hx⟩⟩⟩
  | x :: os, r => by
    intro r'
    cases hx : ownerStep i x with
    | none =>
      have hr : r' = (os.filterMap (ownerStep i)).foldl perform r := by simp [r', hx]
      obtain ⟨h1, h2⟩ := owners_done os r
      rw [hr]
      refine ⟨h1, fun o' ho' => ?_⟩
      obtain ⟨o, ho, hk, hc⟩ := h2 o' ho'
      refine ⟨o, ho, hk, hc.imp (fun ⟨e, hn⟩ => ⟨e, fun y hy hyk => ?_⟩) id⟩
      cases List.mem_cons.mp hy with
      | inl e => subst e; exact hx
      | inr hy => exact hn y hy hyk
    | some st =>
      obtain ⟨n, hn, _, rfl⟩ := ownerStep_some hx
      have hr : r' = (os.filterMap (ownerStep i)).foldl perform (perform r (.setOwner x.1 n)) := by simp [r', hx]
      obtain ⟨h1, h2⟩ := owners_done os (perform r (.setOwner x.1 n))
      rw [hr]
      refine ⟨h1, fun o' ho' => ?_⟩
      obtain ⟨o₁, ho₁, hk, hc⟩ := h2 o' ho'
      simp only [perform, List.mem_map] at ho₁
      obtain ⟨o, ho, rfl⟩ := ho₁
      by_cases he : o.1 = x.1
      · simp only [he, ite_true] at hk hc
        refine ⟨o, ho, by rw [hk, he], Or.inr ?_⟩
        cases hc with
        | inl hc => rw [hk, hc.1]; exact hn
        | inr hc => exact hc
      · simp only [he, ite_false] at hk hc
        refine ⟨o, ho, hk, hc.imp (fun ⟨e, hz⟩ => ⟨e, fun y hy hyk => ?_⟩) id⟩
        cases List.mem_cons.mp hy with
        | inl e => subst e; exact absurd hyk.symm he
        | inr hy => exact hz y hy hyk

/-! ## Doing the states' steps -/

theorem states_done {i : List Release} : ∀ (ps : List Release) (r : Listing),
    let r' := (ps.filterMap (stateStep i)).foldl perform r
    r'.owners = r.owners ∧
    (∀ p ∈ r.releases, ∃ p' ∈ r'.releases, p'.name = p.name ∧ p'.version = p.version) ∧
    (∀ p' ∈ r'.releases, ∃ p ∈ r.releases, p'.name = p.name ∧ p'.version = p.version ∧ p'.source = p.source ∧
      (p'.state = p.state ∧ (∀ x ∈ ps, x.name = p.name → x.version = p.version → stateStep i x = none) ∨
        ∃ w, find i p'.name p'.version = some w ∧ p'.state = w.state))
  | [], r => ⟨rfl, fun p h => ⟨p, h, rfl, rfl⟩,
      fun p h => ⟨p, h, rfl, rfl, rfl, Or.inl ⟨rfl, fun x hx => by cases hx⟩⟩⟩
  | x :: ps, r => by
    intro r'
    cases hx : stateStep i x with
    | none =>
      have hr : r' = (ps.filterMap (stateStep i)).foldl perform r := by simp [r', hx]
      obtain ⟨h1, h2, h3⟩ := states_done ps r
      rw [hr]
      refine ⟨h1, h2, fun p' hp' => ?_⟩
      obtain ⟨p, hp, hn, hv, hs, hc⟩ := h3 p' hp'
      refine ⟨p, hp, hn, hv, hs, hc.imp (fun ⟨e, hz⟩ => ⟨e, fun y hy hyn hyv => ?_⟩) id⟩
      cases List.mem_cons.mp hy with
      | inl e => subst e; exact hx
      | inr hy => exact hz y hy hyn hyv
    | some st =>
      obtain ⟨w, hw, _, rfl⟩ := stateStep_some hx
      have hr : r' = (ps.filterMap (stateStep i)).foldl perform (perform r (.setState x.name x.version w.state)) := by
        simp [r', hx]
      obtain ⟨h1, h2, h3⟩ := states_done ps (perform r (.setState x.name x.version w.state))
      rw [hr]
      refine ⟨h1, fun p hp => ?_, fun p' hp' => ?_⟩
      · obtain ⟨p', hp', hn, hv⟩ := h2 _ (List.mem_map_of_mem hp)
        refine ⟨p', hp', ?_, ?_⟩
        · rw [hn]; split <;> rfl
        · rw [hv]; split <;> rfl
      · obtain ⟨p₁, hp₁, hn, hv, hs, hc⟩ := h3 p' hp'
        simp only [perform, List.mem_map] at hp₁
        obtain ⟨p, hp, rfl⟩ := hp₁
        by_cases he : p.name = x.name ∧ p.version = x.version
        · simp only [he, and_self, ite_true] at hn hv hs hc
          refine ⟨p, hp, by rw [hn, he.1], by rw [hv, he.2], hs, Or.inr ?_⟩
          cases hc with
          | inl hc => exact ⟨w, by rw [hn, hv]; exact hw, hc.1⟩
          | inr hc => exact hc
        · simp only [he, ite_false] at hn hv hs hc
          refine ⟨p, hp, hn, hv, hs, hc.imp (fun ⟨e, hz⟩ => ⟨e, fun y hy hyn hyv => ?_⟩) id⟩
          cases List.mem_cons.mp hy with
          | inl e => subst e; exact absurd ⟨hyn.symm, hyv.symm⟩ he
          | inr hy => exact hz y hy hyn hyv

/-! ## Doing the publications -/

theorem publishes_done {i : List (String × String)} {l : List Release} : ∀ (ws : List Release) (r : Listing),
    let r' := (ws.filterMap (publishStep i l)).foldl perform r
    (∀ p, p ∈ r'.releases ↔ p ∈ r.releases ∨ (p ∈ ws ∧ (publishStep i l p).isSome = true)) ∧
    (∀ o ∈ r'.owners, o ∈ r.owners ∨ ownerOf i o.1 = some o.2)
  | [], r => ⟨fun p => by simp, fun o h => Or.inl h⟩
  | x :: ws, r => by
    intro r'
    cases hx : publishStep i l x with
    | none =>
      have hr : r' = (ws.filterMap (publishStep i l)).foldl perform r := by simp [r', hx]
      obtain ⟨h1, h2⟩ := publishes_done ws r
      rw [hr]
      refine ⟨fun p => ?_, h2⟩
      rw [h1 p]
      constructor
      · exact Or.imp id (fun ⟨a, b⟩ => ⟨List.mem_cons_of_mem _ a, b⟩)
      · refine Or.imp id (fun ⟨a, b⟩ => ⟨?_, b⟩)
        cases List.mem_cons.mp a with
        | inl e => subst e; simp [hx] at b
        | inr a => exact a
    | some st =>
      obtain ⟨_, _, o, ho, rfl⟩ := publishStep_some hx
      have hr : r' = (ws.filterMap (publishStep i l)).foldl perform (perform r (.publish x o)) := by simp [r', hx]
      obtain ⟨h1, h2⟩ := publishes_done ws (perform r (.publish x o))
      rw [hr]
      refine ⟨fun p => ?_, fun q hq => ?_⟩
      · rw [h1 p]
        simp only [perform, List.mem_append, List.mem_cons, List.not_mem_nil, or_false]
        constructor
        · rintro ((h | rfl) | h)
          · exact Or.inl h
          · exact Or.inr ⟨Or.inl rfl, by simp [hx]⟩
          · exact Or.inr ⟨Or.inr h.1, h.2⟩
        · rintro (h | ⟨rfl | h, hs⟩)
          · exact Or.inl (Or.inl h)
          · exact Or.inl (Or.inr rfl)
          · exact Or.inr ⟨h, hs⟩
      · cases h2 q hq with
        | inr h => exact Or.inr h
        | inl h =>
          simp only [perform] at h
          split at h
          · exact Or.inl h
          · cases List.mem_append.mp h with
            | inl h => exact Or.inl h
            | inr h => rw [List.mem_singleton.mp h]; exact Or.inr ho

/-! ## The laws of a plan -/

/-- The type of the plan. -/
abbrev Planner := Listing → Listing → Plan

/-- Doing a plan's steps makes the registry agree with the index. -/
@[lungo_spec "lungo.state"]
def DoingItMakesThemAgree (d : Planner) : Prop :=
  ∀ i r s, d i r = .steps s → Agrees i (s.foldl perform r)

/-- A registry that agrees with the index has nothing done to it, and only
such a one. -/
@[lungo_spec "lungo.state"]
def NothingNewNothingDone (d : Planner) : Prop :=
  ∀ i r s, d i r = .steps s → (s = [] ↔ Agrees i r)

/-- An index is followed only when it keeps every published version with the
source it was published from, revoked if it was revoked. -/
@[lungo_spec "lungo.state"]
def PublishedStays (d : Planner) : Prop :=
  ∀ i r s, d i r = .steps s → ∀ p ∈ r.releases, ∃ w ∈ i.releases,
    w.name = p.name ∧ w.version = p.version ∧ w.source = p.source ∧ (p.state = .revoked → w.state = .revoked)

/-- What is published is a version that the index lists as active and the
registry does not have, as the can's owner's. -/
@[lungo_spec "lungo.state"]
def PublishesOnlyWhatIsNew (d : Planner) : Prop :=
  ∀ i r s, d i r = .steps s → ∀ w o, .publish w o ∈ s →
    w ∈ i.releases ∧ w.state = .active ∧ (find r.releases w.name w.version).isNone = true ∧ ownerOf i.owners w.name = some o

@[lungo_claim "lungo.law" subject plan spec DoingItMakesThemAgree]
theorem plan_doing_it_makes_them_agree : DoingItMakesThemAgree plan := by
  intro i r s h
  obtain ⟨hs, rfl⟩ := steps_of h
  rw [List.foldl_append, List.foldl_append]
  obtain ⟨a1, a2⟩ := owners_done (i := i.owners) r.owners r
  revert a1 a2
  generalize (r.owners.filterMap (ownerStep i.owners)).foldl perform r = ra
  intro a1 a2
  obtain ⟨b1, b2, b3⟩ := states_done (i := i.releases) r.releases ra
  revert b1 b2 b3
  generalize (r.releases.filterMap (stateStep i.releases)).foldl perform ra = rb
  intro b1 b2 b3
  obtain ⟨c1, c2⟩ := publishes_done (i := i.owners) (l := r.releases) i.releases rb
  revert c1 c2
  generalize (i.releases.filterMap (publishStep i.owners r.releases)).foldl perform rb = rc
  intro c1 c2
  refine ⟨fun p' hp' => ?_, fun w hw hact => ?_, fun o' ho' n hn => ?_⟩
  · cases (c1 p').mp hp' with
    | inr h => exact hs.once p' h.1
    | inl h =>
      obtain ⟨p, hp, hn, hv, hsrc, hc⟩ := b3 p' h
      rw [a1] at hp
      obtain ⟨w, hw, hws, _⟩ := hs.kept p hp
      have hkey := find_mem hw
      have hst : p'.state = w.state := by
        cases hc with
        | inl hc =>
          have hz := hc.2 p hp rfl rfl
          unfold stateStep at hz
          rw [hw] at hz
          simp only at hz
          split at hz
          next e => rw [hc.1, e]
          · cases hz
        | inr hc =>
          obtain ⟨w', hw', e⟩ := hc
          rw [hn, hv, hw] at hw'
          injection hw' with hw'
          rw [e, hw']
      rw [hn, hv, hw]
      congr 1
      cases w; cases p'
      simp_all
  · cases hf : find r.releases w.name w.version with
    | none =>
      apply find_isSome.mpr
      refine ⟨w, (c1 w).mpr (Or.inr ⟨hw, ?_⟩), rfl, rfl⟩
      obtain ⟨o, ho⟩ := hs.owned w hw
      simp [publishStep, hact, hf, ho]
    | some p =>
      obtain ⟨hp, hpn, hpv⟩ := find_mem hf
      rw [← a1] at hp
      obtain ⟨p', hp', hn, hv⟩ := b2 p hp
      exact find_isSome.mpr ⟨p', (c1 p').mpr (Or.inl hp'), by rw [hn, hpn], by rw [hv, hpv]⟩
  · cases c2 o' ho' with
    | inr h => rw [h] at hn; injection hn with hn; exact hn.symm
    | inl h =>
      rw [b1] at h
      obtain ⟨o, ho, hk, hc⟩ := a2 o' h
      cases hc with
      | inr hc => rw [hc] at hn; injection hn with hn; exact hn.symm
      | inl hc =>
        have hz := hc.2 o ho rfl
        unfold ownerStep at hz
        rw [← hk, hn] at hz
        simp only at hz
        split at hz
        next e => rw [hc.1, e]
        · cases hz

@[lungo_claim "lungo.law" subject plan spec NothingNewNothingDone]
theorem plan_nothing_new_nothing_done : NothingNewNothingDone plan := by
  intro i r s h
  constructor
  · intro e
    have := plan_doing_it_makes_them_agree i r s h
    rw [e] at this
    exact this
  · intro ⟨h1, h2, h3⟩
    obtain ⟨_, rfl⟩ := steps_of h
    simp only [List.append_eq_nil_iff, List.filterMap_eq_nil_iff]
    refine ⟨fun o ho => ?_, fun p hp => ?_, fun w hw => ?_⟩
    · unfold ownerStep
      split
      · rfl
      next n hn => simp [h3 o ho n hn]
    · simp [stateStep, h1 p hp]
    · unfold publishStep
      split
      next hc =>
        have := h2 w hw hc.1
        cases hf : find r.releases w.name w.version <;> simp_all
      · rfl

@[lungo_claim "lungo.law" subject plan spec PublishedStays]
theorem plan_published_stays : PublishedStays plan := by
  intro i r s h p hp
  obtain ⟨w, hw, hsrc, hrev⟩ := (steps_of h).1.kept p hp
  obtain ⟨hm, hn, hv⟩ := find_mem hw
  exact ⟨w, hm, hn, hv, hsrc, hrev⟩

@[lungo_claim "lungo.law" subject plan spec PublishesOnlyWhatIsNew]
theorem plan_publishes_only_what_is_new : PublishesOnlyWhatIsNew plan := by
  intro i r s h w o hm
  obtain ⟨_, rfl⟩ := steps_of h
  simp only [List.mem_append, List.mem_filterMap] at hm
  rcases hm with ⟨x, _, hx⟩ | ⟨x, _, hx⟩ | ⟨x, hxm, hx⟩
  · obtain ⟨_, _, _, e⟩ := ownerStep_some hx; cases e
  · obtain ⟨_, _, _, e⟩ := stateStep_some hx; cases e
  · obtain ⟨ha, hn, o', ho', e⟩ := publishStep_some hx
    injection e with e1 e2
    subst e1; subst e2
    exact ⟨hxm, ha, hn, ho'⟩

/-! ## The laws of who may change an entry -/

/-- The type of the permission. -/
abbrev Permitter := Change → Permission

/-- A can's entry changes only when its owner opened the pull request or
approved it as it stands, except that a maintainer may withdraw a version. -/
@[lungo_spec "lungo.state"]
def OwnerAgrees (d : Permitter) : Prop :=
  ∀ c o, d c = .allowed → c.before = some o →
    o ∈ c.agreed ∨ (c.after = some o ∧ c.maintainer = true ∧ c.onlyWithdraws = true)

/-- Nobody is made an owner without agreeing to it. -/
@[lungo_spec "lungo.state"]
def NewOwnerAgrees (d : Permitter) : Prop :=
  ∀ c n, d c = .allowed → c.after = some n → c.before ≠ some n → n ∈ c.agreed

/-- A published can keeps its entry. -/
@[lungo_spec "lungo.state"]
def PublishedKeepsItsEntry (d : Permitter) : Prop :=
  ∀ c, d c = .allowed → c.before.isSome = true → c.published = true → c.after.isSome = true

@[lungo_claim "lungo.law" subject permit spec OwnerAgrees]
theorem permit_owner_agrees : OwnerAgrees permit := by
  intro c o h hb
  unfold permit at h
  rw [hb] at h
  cases ha : c.after with
  | none =>
    simp only [ha] at h
    repeat' split at h
    all_goals first | (left; assumption) | cases h
  | some n =>
    simp only [ha] at h
    split at h
    next hc => right; exact ⟨by rw [hc.1], hc.2⟩
    split at h
    · cases h
    next ho => left; simpa using ho

@[lungo_claim "lungo.law" subject permit spec NewOwnerAgrees]
theorem permit_new_owner_agrees : NewOwnerAgrees permit := by
  intro c n h ha hb
  unfold permit at h
  rw [ha] at h
  cases hx : c.before with
  | none =>
    simp only [hx] at h
    split at h
    · assumption
    · cases h
  | some o =>
    simp only [hx] at h
    split at h
    next hc => exact absurd (by rw [hx, hc.1]) hb
    split at h
    · cases h
    split at h
    · cases h
    next hn => simpa using hn

@[lungo_claim "lungo.law" subject permit spec PublishedKeepsItsEntry]
theorem permit_published_keeps_its_entry : PublishedKeepsItsEntry permit := by
  intro c h hb hp
  unfold permit at h
  cases hx : c.before with
  | none => simp [hx] at hb
  | some o =>
    cases ha : c.after with
    | none => simp [hx, ha, hp] at h
    | some n => rfl

/-! ## The laws of what is done next -/

/-- The type of the decision. -/
abbrev Stepper := Progress → Next

/-- A can's code runs only when its entry passed, a maintainer approved it as
it stands, and it was not built already. -/
@[lungo_spec "lungo.state"]
def BuiltOnlyOnceApproved (d : Stepper) : Prop :=
  ∀ p, d p = .build ↔ (p.publishes = true ∧ p.entry = .passed ∧ p.approved = true ∧ p.build = .none)

/-- What would publish a version is ready to merge exactly when its entry and
its build passed. -/
@[lungo_spec "lungo.state"]
def ReadyOnlyOnceBuilt (d : Stepper) : Prop :=
  ∀ p, p.publishes = true → (d p = .ready ↔ (p.entry = .passed ∧ p.build = .passed))

/-- Nothing is started while a run is going. -/
@[lungo_spec "lungo.state"]
def OneRunAtATime (d : Stepper) : Prop :=
  ∀ p, (p.entry = .going ∨ (p.entry = .passed ∧ p.build = .going)) → d p ≠ .checkEntry ∧ d p ≠ .build

@[lungo_claim "lungo.law" subject next spec BuiltOnlyOnceApproved]
theorem next_built_only_once_approved : BuiltOnlyOnceApproved next := by
  intro ⟨e, a, p, b⟩
  cases e <;> cases a <;> cases p <;> cases b <;> simp [next]

@[lungo_claim "lungo.law" subject next spec ReadyOnlyOnceBuilt]
theorem next_ready_only_once_built : ReadyOnlyOnceBuilt next := by
  intro ⟨e, a, p, b⟩
  cases e <;> cases a <;> cases p <;> cases b <;> simp [next]

@[lungo_claim "lungo.law" subject next spec OneRunAtATime]
theorem next_one_run_at_a_time : OneRunAtATime next := by
  intro ⟨e, a, p, b⟩
  cases e <;> cases a <;> cases p <;> cases b <;> simp [next]

end Rack.Index
