/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What the builds that a workspace is taken in guarantee, proved, and registered
with lungo as claims about `builds` and `built`.
-/
import Lungo
import RackFormal.Builds

namespace Rack.Builds

/-! ## What the laws speak of -/

def names (ms : List Member) : List String := ms.map (·.name)

/-- The names of the members that builds are for, in order. -/
def flat (bs : List Build) : List String := bs.flatMap (·.members)

/-- Each member comes after all of these that it uses. -/
def Ordered (ms : List Member) : Prop :=
  ∀ before m after, ms = before ++ m :: after → ∀ d ∈ m.uses, d ∈ names ms → d ∈ names before

/-- What rack gives `builds`: each member once, after those it uses. -/
def WellFormed (ms : List Member) : Prop := (names ms).Nodup ∧ Ordered ms

/-- A build is for `n`, and `d` has its build before that one, or shares it. -/
def Follows (bs : List Build) (n d : String) : Prop :=
  ∃ before b after, bs = before ++ b :: after ∧ n ∈ b.members ∧ (d ∈ flat before ∨ (d ∈ b.members ∧ b.alone = false))

/-! ## Lemmas -/

theorem join_perm (m : Member) (bs : List Build) : (flat (join m bs)).Perm (m.name :: flat bs) := by
  induction bs with
  | nil => simp [join, flat]
  | cons b rest ih =>
    unfold join
    split
    · simp only [flat, List.flatMap_cons]
      rw [List.append_assoc]
      exact List.perm_middle
    · simp only [flat, List.flatMap_cons] at ih ⊢
      exact (List.Perm.append_left b.members ih).trans List.perm_middle

theorem place_perm (m : Member) (bs : List Build) : (flat (place bs m)).Perm (m.name :: flat bs) := by
  unfold place
  split
  · simp only [flat, List.flatMap_append, List.flatMap_cons, List.flatMap_nil, List.append_nil]
    exact List.perm_append_comm
  · exact join_perm m bs

theorem follows_cons {bs : List Build} {n d : String} (b : Build) (h : Follows bs n d) : Follows (b :: bs) n d := by
  obtain ⟨before, c, after, rfl, hn, hd⟩ := h
  refine ⟨b :: before, c, after, rfl, hn, ?_⟩
  rcases hd with hd | hd
  · left
    simp only [flat, List.flatMap_cons, List.mem_append]
    exact Or.inr hd
  · exact Or.inr hd

/-- Adding a member to a build, or a build at the end, moves no other. -/
theorem follows_join (m : Member) {bs : List Build} {n d : String} (h : Follows bs n d) : Follows (join m bs) n d := by
  induction bs with
  | nil =>
    obtain ⟨before, c, after, he, -⟩ := h
    simp at he
  | cons b rest ih =>
    obtain ⟨before, c, after, he, hn, hd⟩ := h
    unfold join
    split
    · cases before with
      | nil =>
        simp only [List.nil_append, List.cons.injEq] at he
        obtain ⟨rfl, rfl⟩ := he
        refine ⟨[], _, _, rfl, by simp [hn], ?_⟩
        rcases hd with hd | hd
        · simp [flat] at hd
        · exact Or.inr ⟨by simp [hd.1], hd.2⟩
      | cons p before =>
        simp only [List.cons_append, List.cons.injEq] at he
        obtain ⟨rfl, rfl⟩ := he
        refine ⟨_ :: before, c, after, rfl, hn, ?_⟩
        rcases hd with hd | hd
        · left
          simp only [flat, List.flatMap_cons, List.mem_append] at hd ⊢
          rcases hd with hd | hd
          · exact Or.inl (Or.inl hd)
          · exact Or.inr hd
        · exact Or.inr hd
    · cases before with
      | nil =>
        simp only [List.nil_append, List.cons.injEq] at he
        obtain ⟨rfl, rfl⟩ := he
        exact ⟨[], b, _, rfl, hn, hd⟩
      | cons p before =>
        simp only [List.cons_append, List.cons.injEq] at he
        obtain ⟨rfl, rfl⟩ := he
        rcases hd with hd | hd
        · simp only [flat, List.flatMap_cons, List.mem_append] at hd
          rcases hd with hd | hd
          · -- `d` is in the first build, and `n` in a later one.
            have : ∃ before' c' after', join m (before ++ c :: after) = before' ++ c' :: after' ∧ n ∈ c'.members := by
              have hp := (join_perm m (before ++ c :: after)).symm.subset
              have : n ∈ flat (join m (before ++ c :: after)) := hp (by simp [flat, hn])
              obtain ⟨c', hc', hn'⟩ := List.mem_flatMap.mp this
              obtain ⟨x, y, hxy⟩ := List.append_of_mem hc'
              exact ⟨x, c', y, hxy, hn'⟩
            obtain ⟨x, c', y, hxy, hn'⟩ := this
            refine ⟨b :: x, c', y, by rw [hxy]; rfl, hn', Or.inl ?_⟩
            simp only [flat, List.flatMap_cons, List.mem_append]
            exact Or.inl hd
          · exact follows_cons b (ih ⟨before, c, after, rfl, hn, Or.inl hd⟩)
        · exact follows_cons b (ih ⟨before, c, after, rfl, hn, Or.inr hd⟩)

theorem follows_place (m : Member) {bs : List Build} {n d : String} (h : Follows bs n d) : Follows (place bs m) n d := by
  unfold place
  split
  · obtain ⟨before, c, after, rfl, hn, hd⟩ := h
    exact ⟨before, c, after ++ [{ alone := true, members := [m.name] }], by simp, hn, hd⟩
  · exact follows_join m h

/-- The new member comes after all that it uses. -/
theorem join_follows (m : Member) {bs : List Build} {d : String} (hu : d ∈ m.uses) (hd : d ∈ flat bs) : Follows (join m bs) m.name d := by
  induction bs with
  | nil => simp [flat] at hd
  | cons b rest ih =>
    simp only [flat, List.flatMap_cons, List.mem_append] at hd
    unfold join
    split
    · rename_i h
      simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
      refine ⟨[], _, rest, rfl, by simp, Or.inr ⟨?_, h.1⟩⟩
      rcases hd with hd | hd
      · simp [hd]
      · obtain ⟨c, hc, hdc⟩ := List.mem_flatMap.mp hd
        have := h.2
        simp only [free, List.all_eq_true] at this
        have := this c hc d hdc
        simp [hu] at this
    · rcases hd with hd | hd
      · have : m.name ∈ flat (join m rest) := (join_perm m rest).symm.subset (by simp)
        obtain ⟨c, hc, hn⟩ := List.mem_flatMap.mp this
        obtain ⟨x, y, hxy⟩ := List.append_of_mem hc
        refine ⟨b :: x, c, y, by rw [hxy]; rfl, hn, Or.inl ?_⟩
        simp only [flat, List.flatMap_cons, List.mem_append]
        exact Or.inl hd
      · exact follows_cons b (ih hd)

theorem place_follows (m : Member) {bs : List Build} {d : String} (hu : d ∈ m.uses) (hd : d ∈ flat bs) : Follows (place bs m) m.name d := by
  unfold place
  split
  · exact ⟨bs, _, [], rfl, by simp, Or.inl hd⟩
  · exact join_follows m hu hd

theorem foldl_perm (ms : List Member) (bs : List Build) : (flat (ms.foldl place bs)).Perm (names ms ++ flat bs) := by
  induction ms generalizing bs with
  | nil => simp [names]
  | cons m rest ih =>
    refine (ih (place bs m)).trans ?_
    refine (List.Perm.append_left _ (place_perm m bs)).trans ?_
    simp only [names, List.map_cons, List.cons_append]
    exact List.perm_middle

theorem foldl_keeps (ms : List Member) {bs : List Build} {n d : String} (h : Follows bs n d) : Follows (ms.foldl place bs) n d := by
  induction ms generalizing bs with
  | nil => exact h
  | cons m rest ih => exact ih (follows_place m h)

theorem ordered_filter {ms : List Member} (hw : WellFormed ms) (p : Member → Bool) : WellFormed (ms.filter p) := by
  induction ms with
  | nil => exact hw
  | cons x rest _ =>
    refine ⟨(List.Sublist.map _ List.filter_sublist).nodup hw.1, ?_⟩
    intro before m after he d hd hdn
    obtain ⟨b', a', hms, hb, ha⟩ := List.filter_eq_append_iff.mp he
    obtain ⟨skipped, a'', ha', hs, hpm, haf⟩ := List.filter_eq_cons_iff.mp ha
    subst ha'
    have hdall : d ∈ names (x :: rest) := (List.Sublist.map _ List.filter_sublist).subset hdn
    have hin := hw.2 (b' ++ skipped) m a'' (by rw [hms]; simp) d hd hdall
    -- The member of that name is wanted, so it is among those before.
    obtain ⟨o, ho, hon⟩ := List.mem_map.mp hin
    obtain ⟨o', ho', hon'⟩ := List.mem_map.mp hdn
    have hoall : o ∈ x :: rest := by rw [hms]; simp only [List.mem_append, List.mem_cons] at ho ⊢; rcases ho with h | h <;> simp [h]
    have ho'all := List.mem_filter.mp ho'
    have hsame : o = o' := by
      have := hw.1
      exact eq_of_name this hoall ho'all.1 (hon.trans hon'.symm)
    subst hsame
    rw [← hb]
    rcases List.mem_append.mp ho with h | h
    · exact List.mem_map.mpr ⟨o, List.mem_filter.mpr ⟨h, ho'all.2⟩, hon⟩
    · exact absurd ho'all.2 (by simpa using hs o h)
where
  eq_of_name {ms : List Member} (hn : (names ms).Nodup) {a b : Member} (ha : a ∈ ms) (hb : b ∈ ms) (h : a.name = b.name) : a = b := by
    induction ms with
    | nil => cases ha
    | cons m rest ih =>
      simp only [names, List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and] at hn
      rcases List.mem_cons.mp ha with e | e <;> rcases List.mem_cons.mp hb with f | f
      · rw [e, f]
      · exact absurd (h ▸ e ▸ rfl) (hn.1 b f)
      · exact absurd (h ▸ f ▸ rfl) (hn.1 a e)
      · exact ih hn.2 e f

/-- A build of a large member is for it alone, and a shared one for none. -/
def Sorted (ms : List Member) (bs : List Build) : Prop :=
  ∀ b ∈ bs, (b.alone = true → ∃ m ∈ ms, m.large = true ∧ b.members = [m.name]) ∧
    (b.alone = false → ∀ n ∈ b.members, ∃ m ∈ ms, m.large = false ∧ m.name = n)

theorem join_sorted {ms : List Member} {m : Member} (hm : m ∈ ms) (hl : m.large = false) {bs : List Build} (h : Sorted ms bs) : Sorted ms (join m bs) := by
  induction bs with
  | nil =>
    intro b hb
    simp only [join, List.mem_singleton] at hb
    subst hb
    exact ⟨by simp, fun _ n hn => ⟨m, hm, hl, (List.mem_singleton.mp hn).symm⟩⟩
  | cons c rest ih =>
    have hc := h c (by simp)
    have hrest : Sorted ms rest := fun b hb => h b (by simp [hb])
    unfold join
    split
    · rename_i hj
      simp only [Bool.and_eq_true, Bool.not_eq_true'] at hj
      intro b hb
      rcases List.mem_cons.mp hb with e | e
      · subst e
        refine ⟨by simp [hj.1], fun _ n hn => ?_⟩
        rcases List.mem_append.mp hn with hn | hn
        · exact hc.2 hj.1 n hn
        · exact ⟨m, hm, hl, (List.mem_singleton.mp hn).symm⟩
      · exact hrest b e
    · intro b hb
      rcases List.mem_cons.mp hb with e | e
      · exact e ▸ hc
      · exact ih hrest b e

theorem foldl_sorted {all : List Member} (ms : List Member) (hs : ∀ m ∈ ms, m ∈ all) {bs : List Build} (h : Sorted all bs) : Sorted all (ms.foldl place bs) := by
  induction ms generalizing bs with
  | nil => exact h
  | cons m rest ih =>
    refine ih (fun x hx => hs x (by simp [hx])) ?_
    unfold place
    split
    · rename_i hl
      intro b hb
      rcases List.mem_append.mp hb with e | e
      · exact h b e
      · simp only [List.mem_singleton] at e
        subst e
        exact ⟨fun _ => ⟨m, hs m (by simp), hl, rfl⟩, by simp⟩
    · rename_i hl
      exact join_sorted (hs m (by simp)) (by simpa using hl) h

theorem follows_all {ms : List Member} (hw : WellFormed ms) : ∀ m ∈ ms, ∀ d ∈ m.uses, d ∈ names ms → Follows (ms.foldl place []) m.name d := by
  intro m hm d hd hdn
  obtain ⟨before, after, rfl⟩ := List.append_of_mem hm
  have hb := hw.2 before m after rfl d hd hdn
  rw [List.foldl_append, List.foldl_cons]
  apply foldl_keeps
  apply place_follows m hd
  exact (foldl_perm before []).symm.subset (by simp [hb])

theorem one_build {ms : List Member} (h : ∀ m ∈ ms, m.large = false) : ∀ bs : List Build, bs.length ≤ 1 → (∀ b ∈ bs, b.alone = false) → (ms.foldl place bs).length ≤ 1 := by
  induction ms with
  | nil => intro bs hb _; exact hb
  | cons m rest ih =>
    intro bs hb ha
    have hl := h m (by simp)
    refine ih (fun x hx => h x (by simp [hx])) _ ?_ ?_
    · match bs, hb, ha with
      | [], _, _ => simp [place, hl, join]
      | [b], _, ha => simp [place, hl, join, ha b (by simp), free]
    · match bs, hb, ha with
      | [], _, _ => simp [place, hl, join]
      | [b], _, ha => simp [place, hl, join, ha b (by simp), free]

/-- A member has one build. -/
theorem split_once {n : String} {before before' : List Build} {b b' : Build} {after after' : List Build} (hnd : (flat (before ++ b :: after)).Nodup)
    (he : before ++ b :: after = before' ++ b' :: after') (hn : n ∈ b.members) (hn' : n ∈ b'.members) : before = before' ∧ b = b' := by
  induction before generalizing before' with
  | nil =>
    cases before' with
    | nil => simp only [List.nil_append, List.cons.injEq] at he; exact ⟨rfl, he.1⟩
    | cons c rest =>
      simp only [List.nil_append, List.cons_append, List.cons.injEq] at he
      obtain ⟨rfl, rfl⟩ := he
      simp only [flat, List.nil_append, List.flatMap_cons] at hnd
      exact absurd rfl ((List.nodup_append.mp hnd).2.2 n hn n (List.mem_flatMap.mpr ⟨b', by simp, hn'⟩))
  | cons c rest ih =>
    cases before' with
    | nil =>
      simp only [List.nil_append, List.cons_append, List.cons.injEq] at he
      obtain ⟨rfl, rfl⟩ := he
      simp only [flat, List.cons_append, List.flatMap_cons] at hnd
      exact absurd rfl ((List.nodup_append.mp hnd).2.2 n hn' n (List.mem_flatMap.mpr ⟨b, by simp, hn⟩))
    | cons c' rest' =>
      simp only [List.cons_append, List.cons.injEq] at he
      obtain ⟨rfl, he⟩ := he
      simp only [flat, List.cons_append, List.flatMap_cons] at hnd
      obtain ⟨h1, h2⟩ := ih (List.nodup_append.mp hnd).2.1 he
      exact ⟨by rw [h1], h2⟩

/-! ## The laws -/

/-- The type of what says the builds. -/
abbrev Plan := List Member → List Build

/-- Each member that is wanted has one build, and nothing else has any. -/
@[lungo_spec "lungo.state"]
def EachOnce (f : Plan) : Prop :=
  ∀ ms, WellFormed ms → (flat (f ms)).Nodup ∧ ∀ n, n ∈ flat (f ms) ↔ ∃ m ∈ ms, wanted m = true ∧ m.name = n

@[lungo_claim "lungo.law" subject builds spec EachOnce]
theorem builds_each_once : EachOnce builds := by
  intro ms hw
  have hp := foldl_perm (ms.filter wanted) []
  simp only [flat, List.flatMap_nil, List.append_nil] at hp
  refine ⟨(hp.nodup_iff).mpr (ordered_filter hw wanted).1, fun n => ?_⟩
  rw [show flat (builds ms) = (List.foldl place [] (ms.filter wanted)).flatMap (·.members) from rfl, hp.mem_iff]
  simp only [names, List.mem_map, List.mem_filter]
  constructor
  · rintro ⟨m, ⟨hm, hw⟩, hn⟩; exact ⟨m, hm, hw, hn⟩
  · rintro ⟨m, hm, hw, hn⟩; exact ⟨m, ⟨hm, hw⟩, hn⟩

/-- The build of a large member is for no other. -/
@[lungo_spec "lungo.state"]
def LargeAlone (f : Plan) : Prop :=
  ∀ ms, WellFormed ms → ∀ b ∈ f ms, ∀ m ∈ ms, m.large = true → m.name ∈ b.members → b.members = [m.name]

@[lungo_claim "lungo.law" subject builds spec LargeAlone]
theorem builds_large_alone : LargeAlone builds := by
  intro ms hw b hb m hm hl hn
  have hs := foldl_sorted (all := ms) (ms.filter wanted) (fun x hx => (List.mem_filter.mp hx).1) (bs := []) (by intro b hb; cases hb) b hb
  cases ha : b.alone with
  | true =>
    obtain ⟨o, -, -, he⟩ := hs.1 ha
    rw [he] at hn ⊢
    simp only [List.mem_singleton] at hn
    rw [hn]
  | false =>
    obtain ⟨o, ho, hol, hon⟩ := hs.2 ha _ hn
    have : o = m := ordered_filter.eq_of_name hw.1 ho hm hon
    subst this
    simp [hl] at hol

/-- `n` has a build, and `d` has one before it, or shares it where neither is large. -/
@[lungo_spec "lungo.state"]
def AfterWhatItUses (f : Plan) : Prop :=
  ∀ ms, WellFormed ms → ∀ m ∈ ms, wanted m = true → ∀ o ∈ ms, wanted o = true → o.name ∈ m.uses →
    ∃ before b after, f ms = before ++ b :: after ∧ m.name ∈ b.members ∧
      (o.name ∈ flat before ∨ (o.name ∈ b.members ∧ m.large = false ∧ o.large = false))

@[lungo_claim "lungo.law" subject builds spec AfterWhatItUses]
theorem builds_after_what_it_uses : AfterWhatItUses builds := by
  intro ms hw m hm hwm o ho hwo hu
  have hf := follows_all (ordered_filter hw wanted) m (List.mem_filter.mpr ⟨hm, hwm⟩) o.name hu (List.mem_map.mpr ⟨o, List.mem_filter.mpr ⟨ho, hwo⟩, rfl⟩)
  obtain ⟨before, b, after, he, hn, hd⟩ := hf
  refine ⟨before, b, after, he, hn, ?_⟩
  rcases hd with hd | ⟨hd, ha⟩
  · exact Or.inl hd
  · right
    have hb : b ∈ builds ms := by show b ∈ List.foldl place [] _; rw [he]; simp
    have hs := foldl_sorted (all := ms) (ms.filter wanted) (fun x hx => (List.mem_filter.mp hx).1) (bs := []) (by intro b hb; cases hb) b hb
    have small : ∀ x ∈ ms, x.name ∈ b.members → x.large = false := by
      intro x hx hxn
      obtain ⟨y, hy, hyl, hyn⟩ := hs.2 ha _ hxn
      rw [← ordered_filter.eq_of_name hw.1 hy hx hyn]
      exact hyl
    exact ⟨hd, small m hm hn, small o ho hd⟩

/-- Where a large member uses `o` and `m` uses the large one, no build is for both. -/
@[lungo_spec "lungo.state"]
def ApartAroundLarge (f : Plan) : Prop :=
  ∀ ms, WellFormed ms → ∀ o ∈ ms, ∀ l ∈ ms, ∀ m ∈ ms, wanted o = true → wanted l = true → wanted m = true → l.large = true →
    o.name ∈ l.uses → l.name ∈ m.uses → ∀ b ∈ f ms, ¬(o.name ∈ b.members ∧ m.name ∈ b.members)

@[lungo_claim "lungo.law" subject builds spec ApartAroundLarge]
theorem builds_apart_around_large : ApartAroundLarge builds := by
  intro ms hw o ho l hl m hm hwo hwl hwm hlarge hol hlm c hc ⟨hoc, hmc⟩
  have hnd := (builds_each_once ms hw).1
  obtain ⟨p, b, q, he, hmb, hlb⟩ := builds_after_what_it_uses ms hw m hm hwm l hl hwl hlm
  obtain ⟨p', b', q', he', hlb', hob'⟩ := builds_after_what_it_uses ms hw l hl hwl o ho hwo hol
  obtain ⟨x, y, hxy⟩ := List.append_of_mem hc
  have hlp : l.name ∈ flat p := by
    rcases hlb with h | h
    · exact h
    · simp [hlarge] at h
  have hop : o.name ∈ flat p' := by
    rcases hob' with h | h
    · exact h
    · simp [hlarge] at h
  -- The build of both is that of `m`.
  obtain ⟨rfl, rfl⟩ := split_once (hxy ▸ hnd) (hxy.symm.trans he) hmc hmb
  -- The large one's lies before it.
  obtain ⟨d, hd, hld⟩ := List.mem_flatMap.mp hlp
  obtain ⟨u, v, rfl⟩ := List.append_of_mem hd
  have hs : builds ms = u ++ d :: (v ++ c :: y) := by rw [hxy]; simp
  obtain ⟨rfl, rfl⟩ := split_once (hs ▸ hnd) (hs.symm.trans he') hld hlb'
  rw [hs] at hnd
  simp only [flat, List.flatMap_append] at hnd
  exact (List.nodup_append.mp hnd).2.2 _ hop _ (List.mem_flatMap.mpr ⟨c, by simp, hoc⟩) rfl

/-- A workspace with no large member is built at once. -/
@[lungo_spec "lungo.state"]
def OneWhereNoneIsLarge (f : Plan) : Prop :=
  ∀ ms, (∀ m ∈ ms, m.large = false) → (f ms).length ≤ 1

@[lungo_claim "lungo.law" subject builds spec OneWhereNoneIsLarge]
theorem builds_one_where_none_is_large : OneWhereNoneIsLarge builds := by
  intro ms h
  exact one_build (fun m hm => h m (List.mem_filter.mp hm).1) [] (by simp) (by simp)

/-- The type of what says which members count as built. -/
abbrev Counted := List Build → Nat → List String

/-- What counts as built rests on nothing that was to be built and does not count. -/
@[lungo_spec "lungo.state"]
def CountsOnlyWhatRestsOnBuilt (f : Counted) : Prop :=
  ∀ ms, WellFormed ms → ∀ passed, ∀ m ∈ ms, wanted m = true → m.name ∈ f (builds ms) passed →
    ∀ o ∈ ms, wanted o = true → o.name ∈ m.uses → o.name ∈ f (builds ms) passed

@[lungo_claim "lungo.law" subject built spec CountsOnlyWhatRestsOnBuilt]
theorem built_counts_only_what_rests_on_built : CountsOnlyWhatRestsOnBuilt built := by
  intro ms hw passed m hm hwm hb o ho hwo hu
  obtain ⟨before, b, after, he, hn, hd⟩ := builds_after_what_it_uses ms hw m hm hwm o ho hwo hu
  have hnd := (builds_each_once ms hw).1
  have hlen : before.length < passed := by
    apply Nat.lt_of_not_le
    intro hle
    have hb' : m.name ∈ flat before := by
      simp only [built, he] at hb
      rw [List.take_append_of_le_length hle] at hb
      obtain ⟨c, hc, hcm⟩ := List.mem_flatMap.mp hb
      exact List.mem_flatMap.mpr ⟨c, List.mem_of_mem_take hc, hcm⟩
    rw [he] at hnd
    simp only [flat, List.flatMap_append, List.flatMap_cons] at hnd
    exact (List.nodup_append.mp hnd).2.2 _ hb' _ (by simp [hn]) rfl
  have htake : (builds ms).take passed = before ++ b :: after.take (passed - before.length - 1) := by
    rw [he, List.take_append]
    rw [List.take_of_length_le (Nat.le_of_lt hlen)]
    obtain ⟨k, hk⟩ : ∃ k, passed - before.length = k + 1 := ⟨passed - before.length - 1, by omega⟩
    rw [hk]
    simp
  simp only [built, htake, List.flatMap_append, List.flatMap_cons, List.mem_append]
  rcases hd with hd | hd
  · exact Or.inl hd
  · exact Or.inr (Or.inl hd.1)

/-- A build that does not pass counts for none of its members. -/
@[lungo_spec "lungo.state"]
def FailedCountsForNone (f : Counted) : Prop :=
  ∀ ms, WellFormed ms → ∀ before b after, builds ms = before ++ b :: after → ∀ n ∈ flat (b :: after), n ∉ f (builds ms) before.length

@[lungo_claim "lungo.law" subject built spec FailedCountsForNone]
theorem built_failed_counts_for_none : FailedCountsForNone built := by
  intro ms hw before b after he n hn hb
  have hnd := (builds_each_once ms hw).1
  simp only [built, he, List.take_left] at hb
  rw [he] at hnd
  simp only [flat, List.flatMap_append] at hnd
  exact (List.nodup_append.mp hnd).2.2 _ hb _ hn rfl

end Rack.Builds
