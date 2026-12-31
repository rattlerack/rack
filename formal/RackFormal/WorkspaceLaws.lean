/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the decisions about a workspace guarantee, proved, and registered with
lungo as claims about `decide` and `unpublished`.
-/
import Lungo
import RackFormal.Workspace

namespace Rack.Workspace

open Rack.Project (Request Version)

/-! ## What the laws speak of -/

/-- Member `a` depends on member `b`. -/
def DependsOn (ms : List Member) (a b : String) : Prop :=
  ∃ m ∈ ms, m.name = a ∧ b ∈ below ms m

/-- Each of a list stands in a relation to the next. -/
def Chain (r : String → String → Prop) : List String → Prop
  | [] => True
  | [_] => True
  | a :: b :: rest => r a b ∧ Chain r (b :: rest)

/-- Each depends on the next, and the last on the first. -/
def IsCycle (ms : List Member) (p : List String) : Prop :=
  Chain (DependsOn ms) p ∧ ∃ first last, p.head? = some first ∧ p.getLast? = some last ∧ DependsOn ms last first

/-- In `o`, member `m` comes after every member it depends on. -/
def ComesAfterBelow (ms : List Member) (o : List String) (m : Member) : Prop :=
  ∃ before after, o = before ++ m.name :: after ∧ ∀ n ∈ below ms m, n ∈ before

/-- What a refusal says is so. -/
def Real (ms : List Member) : Refusal → Prop
  | .empty => ms = []
  | .folderTwice f => ∃ a b, [a, b].Sublist ms ∧ a.folder = f ∧ b.folder = f
  | .nameTwice n x y => ∃ a b, [a, b].Sublist ms ∧ a.name = n ∧ b.name = n ∧ a.folder = x ∧ b.folder = y
  | .insideSources f outer => ∃ a ∈ ms, a.folder = f ∧ a.inside = some outer
  | .toolchainDiffers x y => ∃ a ∈ ms, ∃ b ∈ ms, a.name = x ∧ b.name = y ∧ a.toolchain ≠ b.toolchain
  | .onProgram x y => ∃ a ∈ ms, ∃ b ∈ ms, a.name = x ∧ b.name = y ∧ b.isProgram = true ∧ ∃ r ∈ a.dependencies, r.name = y
  | .notGiven x y => ∃ a ∈ ms, ∃ b ∈ ms, a.name = x ∧ b.name = y ∧ ∃ r ∈ a.dependencies, r.name = y ∧ b.version.gives r.version = false
  | .cycle p => IsCycle ms p

/-! ## Lemmas about lists -/

theorem length_le_of_nodup_subset {a b : List String} (hn : a.Nodup) (hs : ∀ x ∈ a, x ∈ b) : a.length ≤ b.length := by
  induction a generalizing b with
  | nil => simp
  | cons x rest ih =>
    have hx : x ∈ b := hs x (by simp)
    have hr := ih (b := b.erase x) (List.nodup_cons.mp hn).2 (by
      intro y hy
      have hne : y ≠ x := fun e => (List.nodup_cons.mp hn).1 (e ▸ hy)
      exact (List.mem_erase_of_ne hne).mpr (hs y (by simp [hy])))
    rw [List.length_erase_of_mem hx] at hr
    have : 0 < b.length := List.length_pos_of_mem hx
    simp only [List.length_cons]
    omega

theorem eq_of_name {ms : List Member} (hn : (names ms).Nodup) {a b : Member} (ha : a ∈ ms) (hb : b ∈ ms) (h : a.name = b.name) : a = b := by
  induction ms with
  | nil => cases ha
  | cons m rest ih =>
    simp only [names, List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and] at hn
    rcases List.mem_cons.mp ha with e | e <;> rcases List.mem_cons.mp hb with f | f
    · rw [e, f]
    · exact absurd (h ▸ e ▸ rfl) (hn.1 b f)
    · exact absurd (h ▸ f ▸ rfl) (hn.1 a e)
    · exact ih hn.2 e f

theorem find_mem {ms : List Member} {n : String} {m : Member} (h : find ms n = some m) : m ∈ ms ∧ m.name = n := by
  unfold find at h
  exact ⟨List.mem_of_find?_eq_some h, by simpa using List.find?_some h⟩

theorem find_isSome {ms : List Member} {n : String} (h : n ∈ names ms) : ∃ m, find ms n = some m := by
  simp only [names, List.mem_map] at h
  obtain ⟨m, hm, hn⟩ := h
  cases hf : find ms n with
  | some m' => exact ⟨m', rfl⟩
  | none =>
    unfold find at hf
    have := List.find?_eq_none.mp hf m hm
    simp [hn] at this

/-! ## The checks before the order -/

theorem repeatedFolder_real {ms : List Member} {f : String} (h : repeatedFolder ms = some f) :
    ∃ a b, [a, b].Sublist ms ∧ a.folder = f ∧ b.folder = f := by
  induction ms with
  | nil => cases h
  | cons m rest ih =>
    simp only [repeatedFolder] at h
    split at h
    · rename_i hany
      obtain ⟨o, ho, he⟩ := List.any_eq_true.mp hany
      simp only [Option.some.injEq] at h
      exact ⟨m, o, (List.singleton_sublist.mpr ho).cons_cons m, h, by rw [← h]; simpa using he⟩
    · obtain ⟨a, b, hs, ha, hb⟩ := ih h
      exact ⟨a, b, hs.cons m, ha, hb⟩

theorem repeatedFolder_none {ms : List Member} (h : repeatedFolder ms = none) : (ms.map (·.folder)).Nodup := by
  induction ms with
  | nil => simp
  | cons m rest ih =>
    simp only [repeatedFolder] at h
    split at h
    · cases h
    · rename_i hany
      simp only [List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and]
      refine ⟨fun o ho he => hany (List.any_eq_true.mpr ⟨o, ho, by simpa using he⟩), ih h⟩

theorem repeatedName_real {ms : List Member} {n x y : String} (h : repeatedName ms = some (n, x, y)) :
    ∃ a b, [a, b].Sublist ms ∧ a.name = n ∧ b.name = n ∧ a.folder = x ∧ b.folder = y := by
  induction ms with
  | nil => cases h
  | cons m rest ih =>
    simp only [repeatedName] at h
    split at h
    · rename_i o ho
      simp only [Option.some.injEq, Prod.mk.injEq] at h
      have hn : o.name = m.name := by simpa using List.find?_some ho
      exact ⟨m, o, (List.singleton_sublist.mpr (List.mem_of_find?_eq_some ho)).cons_cons m, h.1, hn.trans h.1, h.2.1, h.2.2⟩
    · obtain ⟨a, b, hs, hr⟩ := ih h
      exact ⟨a, b, hs.cons m, hr⟩

theorem repeatedName_none {ms : List Member} (h : repeatedName ms = none) : (names ms).Nodup := by
  induction ms with
  | nil => simp [names]
  | cons m rest ih =>
    simp only [repeatedName] at h
    split at h
    · cases h
    · rename_i hf
      simp only [names, List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and]
      refine ⟨fun o ho he => ?_, ih h⟩
      have := List.find?_eq_none.mp hf o ho
      simp [he] at this

theorem nested_real {ms : List Member} {f outer : String} (h : nested ms = some (f, outer)) :
    ∃ a ∈ ms, a.folder = f ∧ a.inside = some outer := by
  obtain ⟨m, hm, he⟩ := List.exists_of_findSome?_eq_some h
  simp only [Option.map_eq_some_iff, Prod.mk.injEq] at he
  obtain ⟨o, ho, hf, hq⟩ := he
  exact ⟨m, hm, hf, hq ▸ ho⟩

theorem nested_none {ms : List Member} (h : nested ms = none) : ∀ m ∈ ms, m.inside = none := by
  intro m hm
  simpa using List.findSome?_eq_none_iff.mp h m hm

theorem otherToolchain_real {ms : List Member} {x y : String} (h : otherToolchain ms = some (x, y)) :
    ∃ a ∈ ms, ∃ b ∈ ms, a.name = x ∧ b.name = y ∧ a.toolchain ≠ b.toolchain := by
  cases ms with
  | nil => cases h
  | cons m rest =>
    simp only [otherToolchain, Option.map_eq_some_iff, Prod.mk.injEq] at h
    obtain ⟨o, ho, hx, hy⟩ := h
    have hs : o.toolchain ≠ m.toolchain := by simpa using List.find?_some ho
    exact ⟨m, by simp, o, by simp [List.mem_of_find?_eq_some ho], hx, hy, fun e => hs e.symm⟩

theorem otherToolchain_none {ms : List Member} (h : otherToolchain ms = none) : ∀ a ∈ ms, ∀ b ∈ ms, a.toolchain = b.toolchain := by
  cases ms with
  | nil => intro a ha; cases ha
  | cons m rest =>
    simp only [otherToolchain, Option.map_eq_none_iff] at h
    have all : ∀ a ∈ m :: rest, a.toolchain = m.toolchain := by
      intro a ha
      rcases List.mem_cons.mp ha with e | e
      · rw [e]
      · simpa using List.find?_eq_none.mp h a e
    intro a ha b hb
    rw [all a ha, all b hb]

theorem badRequest_real {ms : List Member} {m : Member} {r : Request} {why : Refusal} (hm : m ∈ ms) (hr : r ∈ m.dependencies)
    (h : badRequest ms m r = some why) : Real ms why := by
  unfold badRequest at h
  split at h
  · cases h
  · rename_i o ho
    obtain ⟨hmem, hname⟩ := find_mem ho
    split at h
    · rename_i hp
      cases h
      exact ⟨m, hm, o, hmem, rfl, rfl, hp, r, hr, hname.symm⟩
    · split at h
      · cases h
      · rename_i hv
        cases h
        exact ⟨m, hm, o, hmem, rfl, rfl, r, hr, hname.symm, by simpa using hv⟩

theorem firstBad_real {ms rest : List Member} {why : Refusal} (hs : ∀ m ∈ rest, m ∈ ms) (h : firstBad ms rest = some why) : Real ms why := by
  induction rest with
  | nil => cases h
  | cons m more ih =>
    simp only [firstBad] at h
    split at h
    · rename_i r hr
      cases h
      obtain ⟨q, hq, hb⟩ := List.exists_of_findSome?_eq_some hr
      exact badRequest_real (hs m (by simp)) hq hb
    · exact ih (fun x hx => hs x (by simp [hx])) h

theorem firstBad_none {ms rest : List Member} (h : firstBad ms rest = none) :
    ∀ m ∈ rest, ∀ r ∈ m.dependencies, badRequest ms m r = none := by
  induction rest with
  | nil => intro m hm; cases hm
  | cons m more ih =>
    simp only [firstBad] at h
    split at h
    · cases h
    · rename_i hn
      intro x hx r hr
      rcases List.mem_cons.mp hx with e | e
      · subst e
        exact List.findSome?_eq_none_iff.mp hn r hr
      · exact ih h x e r hr

/-! ## The order -/

theorem below_mem {ms : List Member} {m : Member} {n : String} (h : n ∈ below ms m) : n ∈ names ms := by
  simpa [below] using (List.mem_filter.mp h).2

/-- What holds of the members taken and those left. -/
structure Taken (ms : List Member) (done : List String) (left : List Member) : Prop where
  leftIn : ∀ m ∈ left, m ∈ ms
  leftNodup : (names left).Nodup
  doneNodup : done.Nodup
  apart : ∀ n ∈ done, n ∉ names left
  covers : ∀ n, n ∈ names ms ↔ n ∈ done ∨ n ∈ names left
  ordered : ∀ m ∈ ms, m.name ∈ done → ComesAfterBelow ms done m

theorem names_erase {left : List Member} {m : Member} (hn : (names left).Nodup) (hm : m ∈ left) (n : String) :
    n ∈ names (left.erase m) ↔ n ∈ names left ∧ n ≠ m.name := by
  have hl : left.Nodup := (List.pairwise_map.mp hn).imp (fun h e => h (by rw [e]))
  simp only [names, List.mem_map]
  constructor
  · rintro ⟨a, ha, rfl⟩
    obtain ⟨hne, hmem⟩ := (List.Nodup.mem_erase_iff hl).mp ha
    exact ⟨⟨a, hmem, rfl⟩, fun e => hne (eq_of_name hn hmem hm e)⟩
  · rintro ⟨⟨a, ha, rfl⟩, hne⟩
    exact ⟨a, (List.Nodup.mem_erase_iff hl).mpr ⟨fun e => hne (by rw [e]), ha⟩, rfl⟩

theorem Taken.step {ms : List Member} {done : List String} {left : List Member} {m : Member} (hms : (names ms).Nodup)
    (t : Taken ms done left) (hm : m ∈ left) (hr : ready ms done m = true) : Taken ms (done ++ [m.name]) (left.erase m) := by
  have hname : m.name ∈ names left := List.mem_map.mpr ⟨m, hm, rfl⟩
  have hnew : m.name ∉ done := fun h => t.apart _ h hname
  refine ⟨fun x hx => t.leftIn x (List.mem_of_mem_erase hx), ?_, ?_, ?_, ?_, ?_⟩
  · exact t.leftNodup.sublist (List.Sublist.map _ List.erase_sublist)
  · rw [List.nodup_append]
    refine ⟨t.doneNodup, by simp, ?_⟩
    intro a ha b hb e
    simp only [List.mem_singleton] at hb
    exact hnew (hb ▸ e ▸ ha)
  · intro n hn h
    rw [names_erase t.leftNodup hm] at h
    rcases List.mem_append.mp hn with e | e
    · exact t.apart n e h.1
    · exact h.2 (by simpa using e)
  · intro n
    rw [t.covers, names_erase t.leftNodup hm, List.mem_append, List.mem_singleton]
    by_cases e : n = m.name
    · subst e; simp [hname]
    · simp [e]
  · intro x hx hd
    rcases List.mem_append.mp hd with e | e
    · obtain ⟨b, a, ho, hb⟩ := t.ordered x hx e
      exact ⟨b, a ++ [m.name], by rw [ho]; simp, hb⟩
    · have : x = m := eq_of_name hms hx (t.leftIn m hm) (by simpa using e)
      subst this
      refine ⟨done, [], rfl, fun n hn => ?_⟩
      simpa using List.all_eq_true.mp hr n hn

theorem peel_taken {ms : List Member} (hms : (names ms).Nodup) (fuel : Nat) (done : List String) (left : List Member)
    (t : Taken ms done left) (hf : left.length ≤ fuel) :
    Taken ms (peel ms fuel done left).1 (peel ms fuel done left).2 ∧
      ∀ m ∈ (peel ms fuel done left).2, ready ms (peel ms fuel done left).1 m = false := by
  induction fuel generalizing done left with
  | zero =>
    have : left = [] := List.length_eq_zero_iff.mp (Nat.le_zero.mp hf)
    subst this
    exact ⟨t, fun m hm => by cases hm⟩
  | succ fuel ih =>
    simp only [peel]
    split
    · rename_i hn
      exact ⟨t, fun m hm => by simpa using List.find?_eq_none.mp hn m hm⟩
    · rename_i m hm
      have hmem := List.mem_of_find?_eq_some hm
      refine ih _ _ (t.step hms hmem (List.find?_some hm)) ?_
      rw [List.length_erase_of_mem hmem]
      omega

theorem chain_append {r : String → String → Prop} {p : List String} {last n : String} (hc : Chain r p)
    (hl : p.getLast? = some last) (h : r last n) : Chain r (p ++ [n]) := by
  induction p with
  | nil => cases hl
  | cons a rest ih =>
    cases rest with
    | nil =>
      simp only [List.getLast?_singleton, Option.some.injEq] at hl
      subst hl
      exact ⟨h, trivial⟩
    | cons b more =>
      rw [List.getLast?_cons_cons] at hl
      exact ⟨hc.1, ih hc.2 hl⟩

theorem from_cycle {r : String → String → Prop} {p : List String} {n last : String} (hn : n ∈ p) (hc : Chain r p)
    (hl : p.getLast? = some last) : Chain r (from? n p) ∧ (from? n p).head? = some n ∧ (from? n p).getLast? = some last := by
  induction p with
  | nil => cases hn
  | cons a rest ih =>
    simp only [from?]
    split
    · rename_i he
      exact ⟨hc, by simpa using he, hl⟩
    · rename_i he
      have hr : n ∈ rest := by
        rcases List.mem_cons.mp hn with e | e
        · exact absurd (by simpa using e.symm) he
        · exact e
      cases rest with
      | nil => cases hr
      | cons b more =>
        rw [List.getLast?_cons_cons] at hl
        exact ih hr hc.2 hl

theorem follow_cycle {ms left : List Member} (hin : ∀ m ∈ left, m ∈ ms)
    (stuck : ∀ m ∈ left, ∃ n ∈ below ms m, n ∈ names left) (fuel : Nat) (path : List String) (m : Member) (hm : m ∈ left)
    (hl : path.getLast? = some m.name) (hc : Chain (DependsOn ms) path) (hn : path.Nodup) (hs : ∀ n ∈ path, n ∈ names left)
    (hf : left.length + 1 ≤ path.length + fuel) : IsCycle ms (follow ms left fuel path m) := by
  induction fuel generalizing path m with
  | zero =>
    have := length_le_of_nodup_subset hn hs
    simp only [names, List.length_map] at this
    omega
  | succ fuel ih =>
    simp only [follow]
    split
    · rename_i hnone
      obtain ⟨n, hb, hl⟩ := stuck m hm
      have := List.find?_eq_none.mp hnone n hb
      simp [hl] at this
    · rename_i n hfound
      have hb : n ∈ below ms m := List.mem_of_find?_eq_some hfound
      have hleft : n ∈ names left := by simpa using List.find?_some hfound
      have hd : DependsOn ms m.name n := ⟨m, hin m hm, rfl, hb⟩
      split
      · rename_i hp
        obtain ⟨h1, h2, h3⟩ := from_cycle (by simpa using hp) hc hl
        exact ⟨h1, n, m.name, h2, h3, hd⟩
      · rename_i hp
        have hp : n ∉ path := by simpa using hp
        obtain ⟨o, ho⟩ := find_isSome hleft
        rw [ho]
        obtain ⟨hmem, hname⟩ := find_mem ho
        refine ih (path ++ [n]) o hmem (by simp [hname]) (chain_append hc hl hd) ?_ ?_ ?_
        · rw [List.nodup_append]
          exact ⟨hn, by simp, fun a ha b hb e => hp ((List.mem_singleton.mp hb) ▸ e ▸ ha)⟩
        · intro x hx
          rcases List.mem_append.mp hx with e | e
          · exact hs x e
          · rw [List.mem_singleton.mp e]; exact hleft
        · simp only [List.length_append, List.length_singleton]
          omega

theorem taken_start {ms : List Member} (hms : (names ms).Nodup) : Taken ms [] ms :=
  ⟨fun _ h => h, hms, List.nodup_nil, fun _ h => absurd h List.not_mem_nil, fun n => by simp, fun _ _ h => absurd h List.not_mem_nil⟩

theorem order_accepted {ms : List Member} (hms : (names ms).Nodup) {o : List String} (h : order ms = .accepted o) :
    o.Nodup ∧ (∀ n, n ∈ o ↔ n ∈ names ms) ∧ ∀ m ∈ ms, ComesAfterBelow ms o m := by
  obtain ⟨t, -⟩ := peel_taken hms ms.length [] ms (taken_start hms) (Nat.le_refl _)
  unfold order at h
  split at h
  · rename_i done hp
    cases h
    rw [hp] at t
    have hc : ∀ n, n ∈ o ↔ n ∈ names ms := fun n => by rw [t.covers n]; simp [names]
    exact ⟨t.doneNodup, hc, fun m hm => t.ordered m hm ((hc _).mpr (List.mem_map.mpr ⟨m, hm, rfl⟩))⟩
  · cases h

theorem order_refused {ms : List Member} (hms : (names ms).Nodup) {why : Refusal} (h : order ms = .refused why) : Real ms why := by
  obtain ⟨t, hstuck⟩ := peel_taken hms ms.length [] ms (taken_start hms) (Nat.le_refl _)
  unfold order at h
  split at h
  · cases h
  · rename_i done m rest hp
    cases h
    rw [hp] at t hstuck
    refine follow_cycle t.leftIn ?_ _ [m.name] m (by simp) (by simp) trivial (by simp) (by simp [names]) (by simp; omega)
    intro x hx
    have hr := hstuck x hx
    simp only [ready, List.all_eq_false] at hr
    obtain ⟨n, hb, hd⟩ := hr
    refine ⟨n, hb, ?_⟩
    rcases (t.covers n).mp (below_mem hb) with e | e
    · simp [e] at hd
    · exact e

/-! ## Specifications and claims -/

/-- The type of the decision about a workspace. -/
abbrev WorkspaceDecision := List Member → Verdict

/-- The order of an accepted workspace holds each member once, after every
member it depends on: so no member depends on itself, however far around. -/
@[lungo_spec "lungo.state"]
def OrdersDependenciesFirst (d : WorkspaceDecision) : Prop :=
  ∀ ms o, d ms = .accepted o → o.Nodup ∧ (∀ n, n ∈ o ↔ n ∈ names ms) ∧ ∀ m ∈ ms, ComesAfterBelow ms o m

/-- An accepted workspace has a member, no folder and no name twice, no member
in another's sources, and one toolchain. -/
@[lungo_spec "lungo.state"]
def MembersAreApart (d : WorkspaceDecision) : Prop :=
  ∀ ms o, d ms = .accepted o →
    ms ≠ [] ∧ (ms.map (·.folder)).Nodup ∧ (names ms).Nodup ∧ (∀ m ∈ ms, m.inside = none) ∧ ∀ a ∈ ms, ∀ b ∈ ms, a.toolchain = b.toolchain

/-- In an accepted workspace, whatever a member asks of another is given: a
library, of a version that gives what is asked. -/
@[lungo_spec "lungo.state"]
def RequestsAreMet (d : WorkspaceDecision) : Prop :=
  ∀ ms o, d ms = .accepted o → ∀ a ∈ ms, ∀ r ∈ a.dependencies, ∀ b ∈ ms, b.name = r.name →
    b.isProgram = false ∧ b.version.gives r.version = true

/-- What a refusal says is so: the members it names are the ones at fault,
and a cycle it gives is one. -/
@[lungo_spec "lungo.state"]
def RefusalsAreReal (d : WorkspaceDecision) : Prop :=
  ∀ ms why, d ms = .refused why → Real ms why

/-- The checks that an accepted workspace has passed. -/
theorem decide_accepted {ms : List Member} {o : List String} (h : decide ms = .accepted o) :
    ms ≠ [] ∧ repeatedFolder ms = none ∧ repeatedName ms = none ∧ nested ms = none ∧ otherToolchain ms = none ∧ firstBad ms ms = none ∧ order ms = .accepted o := by
  unfold decide at h
  split at h
  · cases h
  · rename_i he
    split at h
    · cases h
    · rename_i hf
      split at h
      · cases h
      · rename_i hn
        split at h
        · cases h
        · rename_i hi
          split at h
          · cases h
          · rename_i hs
            split at h
            · cases h
            · rename_i hb
              exact ⟨by simpa using he, hf, hn, hi, hs, hb, h⟩

@[lungo_claim "lungo.law" subject decide spec OrdersDependenciesFirst]
theorem decide_orders_dependencies_first : OrdersDependenciesFirst decide := by
  intro ms o h
  obtain ⟨-, -, hn, -, -, -, ho⟩ := decide_accepted h
  exact order_accepted (repeatedName_none hn) ho

@[lungo_claim "lungo.law" subject decide spec MembersAreApart]
theorem decide_members_are_apart : MembersAreApart decide := by
  intro ms o h
  obtain ⟨he, hf, hn, hi, hs, -, -⟩ := decide_accepted h
  exact ⟨he, repeatedFolder_none hf, repeatedName_none hn, nested_none hi, otherToolchain_none hs⟩

@[lungo_claim "lungo.law" subject decide spec RequestsAreMet]
theorem decide_requests_are_met : RequestsAreMet decide := by
  intro ms o h a ha r hr b hb hname
  obtain ⟨-, -, hn, -, -, hbad, -⟩ := decide_accepted h
  have hnone := firstBad_none hbad a ha r hr
  obtain ⟨b', hf⟩ := find_isSome (ms := ms) (n := r.name) (List.mem_map.mpr ⟨b, hb, hname⟩)
  obtain ⟨hmem, hname'⟩ := find_mem hf
  have : b' = b := eq_of_name (repeatedName_none hn) hmem hb (hname'.trans hname.symm)
  subst this
  simp only [badRequest, hf] at hnone
  split at hnone
  · cases hnone
  · rename_i hp
    split at hnone
    · rename_i hv
      exact ⟨by simpa using hp, hv⟩
    · cases hnone

@[lungo_claim "lungo.law" subject decide spec RefusalsAreReal]
theorem decide_refusals_are_real : RefusalsAreReal decide := by
  intro ms why h
  unfold decide at h
  split at h
  · rename_i he
    cases h
    show ms = []
    simpa using he
  · split at h
    · rename_i hf
      cases h
      exact repeatedFolder_real hf
    · split at h
      · rename_i hn
        cases h
        exact repeatedName_real hn
      · rename_i hn
        split at h
        · rename_i hi
          cases h
          exact nested_real hi
        · split at h
          · rename_i hs
            cases h
            exact otherToolchain_real hs
          · split at h
            · rename_i hb
              cases h
              exact firstBad_real (fun _ hm => hm) hb
            · exact order_refused (repeatedName_none hn) h

/-- The type of what a publication waits for. -/
abbrev Awaited := List Member → List Request → Member → List Request

/-- A publication waits for exactly the members it asks for in a version that
is not published: none is passed over, and no can and no published member is
named. -/
@[lungo_spec "lungo.state"]
def AwaitsExactlyTheUnpublished (f : Awaited) : Prop :=
  ∀ ms published m r, r ∈ f ms published m ↔ r ∈ m.dependencies ∧ r.name ∈ names ms ∧ r ∉ published

@[lungo_claim "lungo.law" subject unpublished spec AwaitsExactlyTheUnpublished]
theorem unpublished_exact : AwaitsExactlyTheUnpublished unpublished := by
  intro ms published m r
  simp [unpublished]

/-- The type of what is done with a member. -/
abbrev Turns := List Member → List Request → List Request → Member → Turn

/-- A member is checked exactly when it is not published yet, and all that it
asks for of other members is published or prepared before it: a member that was
left out or refused stops those that use it, and no other. -/
@[lungo_spec "lungo.state"]
def ChecksWhatHasAllItUses (f : Turns) : Prop :=
  ∀ ms published prepared m, f ms published prepared m = .check ↔
    ({ name := m.name, version := m.version } : Request) ∉ published ∧
      ∀ r ∈ m.dependencies, r.name ∈ names ms → r ∈ published ∨ r ∈ prepared

@[lungo_claim "lungo.law" subject turn spec ChecksWhatHasAllItUses]
theorem turn_checks : ChecksWhatHasAllItUses turn := by
  intro ms published prepared m
  have none_awaited : unpublished ms (published ++ prepared) m = [] ↔
      ∀ r ∈ m.dependencies, r.name ∈ names ms → r ∈ published ∨ r ∈ prepared := by
    simp [unpublished, List.filter_eq_nil_iff, Decidable.or_iff_not_imp_left]
  unfold turn
  split
  · rename_i h
    simp_all
  · rename_i h
    rw [← none_awaited]
    split <;> simp_all

/-- One that is left out waits for something, and all that it is said to wait
for is a member that it asks for and that is neither published nor prepared. -/
@[lungo_spec "lungo.state"]
def WaitsForWhatIsLacking (f : Turns) : Prop :=
  ∀ ms published prepared m rs, f ms published prepared m = .waits rs →
    rs ≠ [] ∧ ∀ r, r ∈ rs ↔ r ∈ m.dependencies ∧ r.name ∈ names ms ∧ r ∉ published ∧ r ∉ prepared

@[lungo_claim "lungo.law" subject turn spec WaitsForWhatIsLacking]
theorem turn_waits : WaitsForWhatIsLacking turn := by
  intro ms published prepared m rs h
  unfold turn at h
  split at h
  · cases h
  · split at h
    · cases h
    · rename_i r rest hu
      cases h
      refine ⟨by simp, fun q => ?_⟩
      rw [← hu]
      simp [unpublished]

end Rack.Workspace
