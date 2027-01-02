/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of the cans that a project gets, proved, and registered with
lungo as claims about `select`: each that is needed, once, and nothing else; each
in the largest version asked for, which gives every request; nothing that was
yanked, revoked or not checked with the toolchain, whoever asks for it; no
circle; and that a refusal names what is so.
-/
import Lungo
import RackFormal.Selection
import RackFormal.ProjectLaws

namespace Rack.Selection

open Rack.Catalog (UseVerdict)
open Rack.Project (Request Version wanted unmet)

/-- A request that a resolution meets: one of the crates at hand, or one of a
release that such a request names. -/
inductive Read (rs : List Release) (own : List Own) : Request → Prop where
  | asked {q : Request} : q ∈ asked own → Read rs own q
  | used {q p : Request} {r : Release} : Read rs own q → ownOf own q.name = none → release rs q = some r →
      p ∈ r.dependencies → Read rs own p

/-- What the crates at hand and these cans need, by name. -/
inductive Needed (own : List Own) (cans : List Release) : String → Prop where
  | asked {q : Request} : q ∈ asked own → Needed own cans q.name
  | used {r : Release} {q : Request} : r ∈ cans → Needed own cans r.name → q ∈ r.dependencies → Needed own cans q.name

/-- What minimal version selection gives, before its size and its order are looked at. -/
structure Selected (rs : List Release) (own : List Own) (cans : List Release) : Prop where
  /-- Each can is a release of the catalog, and none is a crate at hand. -/
  listed : ∀ r ∈ cans, r ∈ rs ∧ ownOf own r.name = none
  /-- Each is there in one version. -/
  once : (cans.map (·.name)).Nodup
  /-- Every release asked for is listed and may be used, and was checked with the
  toolchain, also where a larger version is taken. -/
  usable : ∀ q, Read rs own q → ownOf own q.name = none →
    ∃ r, release rs q = some r ∧ (r.use = .allow ∨ r.use = .allowWithWarning) ∧ r.fits = true
  /-- A member of the workspace stands for its name, and gives what is asked of it. -/
  members : ∀ q, Read rs own q → ∀ o, ownOf own q.name = some o → o.isMember = true ∧ o.version.gives q.version = true
  /-- Whatever a crate at hand or a can needs is there. -/
  whole : ∀ q, (q ∈ asked own ∨ ∃ r ∈ cans, q ∈ r.dependencies) → ownOf own q.name = none → ∃ r ∈ cans, r.name = q.name
  /-- Nothing else is. -/
  needed : ∀ r ∈ cans, Needed own cans r.name
  /-- Each has a version that was asked for, and it gives every request. -/
  largest : ∀ r ∈ cans, Read rs own ⟨r.name, r.version⟩ ∧
    ∀ q, Read rs own q → q.name = r.name → q.version.le r.version = true ∧ r.version.gives q.version = true

/-- Each crate comes after those that it needs. -/
def Ordered (done : List String) : List Node → Prop
  | [] => True
  | n :: rest => (∀ b ∈ n.needs, b ∈ done) ∧ Ordered (n.name :: done) rest

/-- What is so where a selection is refused. -/
def Cause (rs : List Release) (own : List Own) : Refusal → Prop
  | .onProject q => Read rs own q ∧ ∃ o, ownOf own q.name = some o ∧ o.isMember = false
  | .memberNotGiven q => Read rs own q ∧ ∃ o, ownOf own q.name = some o ∧ o.isMember = true ∧ o.version.gives q.version = false
  | .unknown q => Read rs own q ∧ ownOf own q.name = none ∧ ∀ r ∈ rs, ¬(r.name = q.name ∧ r.version = q.version)
  | .notUsable q => Read rs own q ∧ ownOf own q.name = none ∧ ∃ r, release rs q = some r ∧
      (r.use = .rejectUnknown ∨ r.use = .rejectYanked ∨ r.use = .rejectRevoked)
  | .doesNotFit q => Read rs own q ∧ ownOf own q.name = none ∧ ∃ r, release rs q = some r ∧ r.fits = false
  | .readsTooMany => ∃ some : List Release, some.Nodup ∧ some.length > mostRead ∧
      ∀ r ∈ some, ∃ q, Read rs own q ∧ ownOf own q.name = none ∧ release rs q = .some r
  | .twoMajors p q => Read rs own p ∧ Read rs own q ∧ ownOf own q.name = none ∧ p.name = q.name ∧ p.version.major ≠ q.version.major
  | .notGiven q => Read rs own q ∧ ownOf own q.name = none ∧ ∃ p, Read rs own p ∧ p.name = q.name ∧
      (∀ o, Read rs own o → o.name = q.name → o.version.le p.version = true) ∧ p.version.gives q.version = false
  | .circle names => ∃ cans, Selected rs own cans ∧ names ≠ [] ∧
      ∀ n ∈ names, ∃ d ∈ nodes own cans, d.name = n ∧ ∃ b ∈ d.needs, b ∈ names
  | .tooMany => ∃ cans, Selected rs own cans ∧ cans.length > mostLocked

/-! ## Lemmas: reading -/

theorem isNamed_iff {r : Release} {q : Request} : r.isNamed q = true ↔ q = ⟨r.name, r.version⟩ := by
  cases q
  simp only [Release.isNamed, Bool.and_eq_true, beq_iff_eq, Request.mk.injEq]
  exact ⟨fun h => ⟨h.1.symm, h.2.symm⟩, fun h => ⟨h.1.symm, h.2.symm⟩⟩

theorem release_named {rs : List Release} {q : Request} {r : Release} (h : release rs q = some r) :
    r ∈ rs ∧ q = ⟨r.name, r.version⟩ := by
  unfold release at h
  exact ⟨List.mem_of_find?_eq_some h, isNamed_iff.mp (by simpa using List.find?_some h)⟩

theorem allowed {u : UseVerdict} : UseVerdict.isAllowed u = true ↔ u = .allow ∨ u = .allowWithWarning := by
  cases u <;> simp [UseVerdict.isAllowed]

theorem not_allowed {u : UseVerdict} : UseVerdict.isAllowed u = false ↔ u = .rejectUnknown ∨ u = .rejectYanked ∨ u = .rejectRevoked := by
  cases u <;> simp [UseVerdict.isAllowed]

theorem fault_none {r : Release} {q : Request} (h : r.fault q = none) :
    UseVerdict.isAllowed r.use = true ∧ r.fits = true := by
  unfold Release.fault at h
  cases ha : UseVerdict.isAllowed r.use <;> cases hf : r.fits <;> simp_all

/-- A request that was dealt with: a member gives it, or it is noted. -/
def Settled (own : List Own) (f : Found) (q : Request) : Prop :=
  (∃ o, ownOf own q.name = some o ∧ o.isMember = true ∧ o.version.gives q.version = true) ∨ q ∈ f.requests

structure Walked (rs : List Release) (own : List Own) (queue : List Request) (f : Found) : Prop where
  queued : ∀ q ∈ queue, Read rs own q
  noted : ∀ q ∈ f.requests, Read rs own q ∧ ownOf own q.name = none
  named : ∀ r ∈ f.releases, (⟨r.name, r.version⟩ : Request) ∈ f.requests ∧ release rs ⟨r.name, r.version⟩ = some r ∧
    UseVerdict.isAllowed r.use = true ∧ r.fits = true
  has : ∀ q ∈ f.requests, ∃ r ∈ f.releases, q = ⟨r.name, r.version⟩
  closed : ∀ q, (q ∈ asked own ∨ ∃ r ∈ f.releases, q ∈ r.dependencies) → q ∈ queue ∨ Settled own f q
  distinct : f.releases.Nodup

theorem settled_more {own : List Own} {f : Found} {q p : Request} {l : List Release} (h : Settled own f q) :
    Settled own ⟨f.requests ++ [p], l⟩ q := by
  rcases h with h | h
  · exact .inl h
  · exact .inr (List.mem_append_left _ h)

theorem walk_sound {rs : List Release} {own : List Own} {room : Nat} {queue : List Request} {f : Found}
    (inv : Walked rs own queue f) (full : f.releases.length + room = mostRead) :
    match walk rs own room queue f with
    | .read g => Walked rs own [] g
    | .refused why => Cause rs own why := by
  fun_induction walk rs own room queue f with
  | case1 => exact inv
  | case2 room f q rest o ho hm =>
    exact ⟨inv.queued q (List.mem_cons_self ..), o, ho, by simpa using hm⟩
  | case3 room f q rest o ho hm hg ih =>
    refine ih ⟨fun p hp => inv.queued p (List.mem_cons_of_mem _ hp), inv.noted, inv.named, inv.has, fun p hp => ?_, inv.distinct⟩ full
    rcases inv.closed p hp with h | h
    · rcases List.mem_cons.mp h with rfl | h
      · exact .inr (.inl ⟨o, ho, by simpa using hm, hg⟩)
      · exact .inl h
    · exact .inr h
  | case4 room f q rest o ho hm hg =>
    exact ⟨inv.queued q (List.mem_cons_self ..), o, ho, by simpa using hm, by simpa using hg⟩
  | case5 room f q rest ho p hp =>
    have h := List.find?_some hp
    simp only [Bool.and_eq_true, beq_iff_eq, bne_iff_ne, ne_eq] at h
    exact ⟨(inv.noted p (List.mem_of_find?_eq_some hp)).1, inv.queued q (List.mem_cons_self ..), ho, h.1, h.2⟩
  | case6 room f q rest ho hp hr ih =>
    obtain ⟨r, hr, hn⟩ := List.any_eq_true.mp hr
    refine ih ⟨fun p hp => inv.queued p (List.mem_cons_of_mem _ hp), fun p hp => ?_, fun r hr => ?_, fun p hp => ?_, fun p hp => ?_, inv.distinct⟩ full
    · rcases List.mem_append.mp hp with h | h
      · exact inv.noted p h
      · rw [List.mem_singleton.mp h]
        exact ⟨inv.queued q (List.mem_cons_self ..), ho⟩
    · have := inv.named r hr
      exact ⟨List.mem_append_left _ this.1, this.2⟩
    · rcases List.mem_append.mp hp with h | h
      · exact inv.has p h
      · rw [List.mem_singleton.mp h]
        exact ⟨r, hr, isNamed_iff.mp hn⟩
    · rcases inv.closed p hp with h | h
      · rcases List.mem_cons.mp h with rfl | h
        · exact .inr (.inr (by simp))
        · exact .inl h
      · exact .inr (settled_more h)
  | case7 room f q rest ho hp hr hn =>
    refine ⟨inv.queued q (List.mem_cons_self ..), ho, fun r hr => ?_⟩
    have := List.find?_eq_none.mp hn r hr
    rintro ⟨h1, h2⟩
    exact this (isNamed_iff.mpr (by cases q; simp_all))
  | case8 room f q rest ho hp hr r hn why hf =>
    have hq := inv.queued q (List.mem_cons_self ..)
    unfold Release.fault at hf
    split at hf
    · cases hf
      exact ⟨hq, ho, r, hn, not_allowed.mp (by simp_all)⟩
    · split at hf
      · cases hf
        exact ⟨hq, ho, r, hn, by simp_all⟩
      · cases hf
  | case9 f q rest ho hp hr r hn hf =>
    have hq := inv.queued q (List.mem_cons_self ..)
    have hx := release_named hn
    have fresh : r ∉ f.releases := fun h => hr (List.any_eq_true.mpr ⟨r, h, isNamed_iff.mpr hx.2⟩)
    refine ⟨f.releases ++ [r], ?_, ?_, fun s hs => ?_⟩
    · exact List.nodup_append.mpr ⟨inv.distinct, by simp, fun a ha b hb e => fresh (by simp at hb; rw [← hb, ← e]; exact ha)⟩
    · simp only [List.length_append, List.length_singleton]
      omega
    · rcases List.mem_append.mp hs with h | h
      · have := inv.named s h
        exact ⟨_, (inv.noted _ this.1).1, (inv.noted _ this.1).2, this.2.1⟩
      · rw [List.mem_singleton.mp h]
        exact ⟨q, hq, ho, hn⟩
  | case10 f q rest ho hp hr r hn hf room ih =>
    have hq := inv.queued q (List.mem_cons_self ..)
    have hx := release_named hn
    have fresh : r ∉ f.releases := fun h => hr (List.any_eq_true.mpr ⟨r, h, isNamed_iff.mpr hx.2⟩)
    refine ih ⟨fun p hp => ?_, fun p hp => ?_, fun s hs => ?_, fun p hp => ?_, fun p hp => ?_, ?_⟩ ?_
    · rcases List.mem_append.mp hp with h | h
      · exact inv.queued p (List.mem_cons_of_mem _ h)
      · exact .used hq ho hn h
    · rcases List.mem_append.mp hp with h | h
      · exact inv.noted p h
      · rw [List.mem_singleton.mp h]
        exact ⟨hq, ho⟩
    · rcases List.mem_append.mp hs with h | h
      · have := inv.named s h
        exact ⟨List.mem_append_left _ this.1, this.2⟩
      · rw [List.mem_singleton.mp h]
        refine ⟨List.mem_append_right _ (by simp [← hx.2]), by rw [← hx.2]; exact hn, fault_none hf⟩
    · rcases List.mem_append.mp hp with h | h
      · obtain ⟨s, hs, e⟩ := inv.has p h
        exact ⟨s, List.mem_append_left _ hs, e⟩
      · rw [List.mem_singleton.mp h]
        exact ⟨r, by simp, hx.2⟩
    · have old : (p ∈ asked own ∨ ∃ r ∈ f.releases, p ∈ r.dependencies) →
          p ∈ rest ++ r.dependencies ∨ Settled own ⟨f.requests ++ [q], f.releases ++ [r]⟩ p := by
        intro h
        rcases inv.closed p h with h | h
        · rcases List.mem_cons.mp h with rfl | h
          · exact .inr (.inr (by simp))
          · exact .inl (List.mem_append_left _ h)
        · exact .inr (settled_more h)
      rcases hp with h | ⟨s, hs, hd⟩
      · exact old (.inl h)
      · rcases List.mem_append.mp hs with h | h
        · exact old (.inr ⟨s, h, hd⟩)
        · rw [List.mem_singleton.mp h] at hd
          exact .inl (List.mem_append_right _ hd)
    · exact List.nodup_append.mpr ⟨inv.distinct, by simp, fun a ha b hb e => fresh (by simp at hb; rw [← hb, ← e]; exact ha)⟩
    · simp only [List.length_append, List.length_singleton]
      omega

theorem settled_of_read {rs : List Release} {own : List Own} {f : Found} (inv : Walked rs own [] f) {q : Request}
    (h : Read rs own q) : Settled own f q := by
  induction h with
  | asked h => exact (inv.closed _ (.inl h)).resolve_left (by simp)
  | used _ ho hn hd ih =>
    rcases ih with ⟨o, h, _⟩ | h
    · rw [ho] at h
      cases h
    · obtain ⟨s, hs, e⟩ := inv.has _ h
      have := (inv.named s hs).2.1
      rw [← e, hn] at this
      cases this
      exact (inv.closed _ (.inr ⟨_, hs, hd⟩)).resolve_left (by simp)

/-! ## Lemmas: choosing -/

theorem mem_chosen {f : Found} {r : Release} : r ∈ chosen f ↔ r ∈ f.releases ∧ wanted f.requests r.name = some r.version := by
  simp [chosen]

/-- Of the releases read each can has one chosen. -/
theorem chosen_once {rs : List Release} {own : List Own} {f : Found} (inv : Walked rs own [] f) :
    ((chosen f).map (·.name)).Nodup := by
  have hd : (chosen f).Nodup := inv.distinct.sublist List.filter_sublist
  refine List.pairwise_map.mpr (List.Pairwise.imp_of_mem (fun {a b} ha hb hne e => hne ?_) hd)
  obtain ⟨ha, wa⟩ := mem_chosen.mp ha
  obtain ⟨hb, wb⟩ := mem_chosen.mp hb
  have na := (inv.named a ha).2.1
  have nb := (inv.named b hb).2.1
  rw [e, wb] at wa
  injection wa with v
  rw [e, ← v, nb] at na
  injection na with h
  exact h.symm

theorem chosen_has {rs : List Release} {own : List Own} {f : Found} (inv : Walked rs own [] f) {q : Request} (h : q ∈ f.requests) :
    ∃ r ∈ chosen f, r.name = q.name := by
  have hs := Rack.Project.wanted_isSome h rfl
  obtain ⟨v, hv⟩ := Option.isSome_iff_exists.mp hs
  obtain ⟨p, hp, hn, e⟩ := Rack.Project.wanted_mem hv
  obtain ⟨r, hr, hq⟩ := inv.has p hp
  have n : r.name = q.name := by rw [← hn, hq]
  exact ⟨r, mem_chosen.mpr ⟨hr, by rw [n, hv, ← e, hq]⟩, n⟩

theorem needed_more {own : List Own} {a b : List Release} (h : ∀ r ∈ a, r ∈ b) {n : String} (hn : Needed own a n) : Needed own b n := by
  induction hn with
  | asked h => exact .asked h
  | used hr _ hq ih => exact .used (h _ hr) ih hq

/-- What holds while the cans are taken of those chosen, `all`. -/
structure Picked (own : List Own) (all left : List Release) (queue : List String) (got : List Release) : Prop where
  parts : (got ++ left).Perm all
  queued : ∀ n ∈ queue, Needed own got n
  needed : ∀ r ∈ got, Needed own got r.name
  closed : ∀ q, (q ∈ asked own ∨ ∃ r ∈ got, q ∈ r.dependencies) → q.name ∈ queue ∨ (∃ r ∈ got, r.name = q.name) ∨ ∀ r ∈ all, r.name ≠ q.name

theorem pick_sound {own : List Own} {all left : List Release} {queue : List String} {got : List Release}
    (inv : Picked own all left queue got) : ∃ rest, Picked own all rest [] (pick left queue got) := by
  fun_induction pick left queue got with
  | case1 left got => exact ⟨left, inv⟩
  | case2 left got n rest h ih =>
    refine ih ⟨inv.parts, fun m hm => inv.queued m (List.mem_cons_of_mem _ hm), inv.needed, fun q hq => ?_⟩
    rcases inv.closed q hq with h' | h'
    · rcases List.mem_cons.mp h' with e | h'
      · refine .inr ?_
        by_cases hg : ∃ r ∈ got, r.name = q.name
        · exact .inl hg
        · refine .inr (fun r hr hn => ?_)
          rcases List.mem_append.mp (inv.parts.mem_iff.mpr hr) with hr | hr
          · exact hg ⟨r, hr, hn⟩
          · have := List.find?_eq_none.mp h r hr
            simp [hn, e] at this
      · exact .inl h'
    · exact .inr h'
  | case3 left got n rest r h ih =>
    have hm := List.mem_of_find?_eq_some h
    have hn : r.name = n := by simpa using List.find?_some h
    have sub : ∀ s ∈ got, s ∈ got ++ [r] := fun s hs => List.mem_append_left _ hs
    have nr : Needed own (got ++ [r]) r.name := by
      rw [hn]
      exact needed_more sub (inv.queued n (List.mem_cons_self ..))
    refine ih ⟨?_, fun m hm => ?_, fun s hs => ?_, fun q hq => ?_⟩
    · refine List.Perm.trans ?_ inv.parts
      rw [List.append_assoc]
      exact List.Perm.append_left got (List.perm_cons_erase hm).symm
    · rcases List.mem_append.mp hm with h' | h'
      · exact needed_more sub (inv.queued m (List.mem_cons_of_mem _ h'))
      · obtain ⟨q, hq, e⟩ := List.mem_map.mp h'
        rw [← e]
        exact .used (by simp) nr hq
    · rcases List.mem_append.mp hs with h' | h'
      · exact needed_more sub (inv.needed s h')
      · rw [List.mem_singleton.mp h']
        exact nr
    · have old : (q ∈ asked own ∨ ∃ r ∈ got, q ∈ r.dependencies) → q.name ∈ rest ++ r.dependencies.map (·.name) ∨
          (∃ s ∈ got ++ [r], s.name = q.name) ∨ ∀ s ∈ all, s.name ≠ q.name := by
        intro h'
        rcases inv.closed q h' with h' | ⟨s, hs, e⟩ | h'
        · rcases List.mem_cons.mp h' with e | h'
          · exact .inr (.inl ⟨r, by simp, by rw [hn, e]⟩)
          · exact .inl (List.mem_append_left _ h')
        · exact .inr (.inl ⟨s, sub s hs, e⟩)
        · exact .inr (.inr h')
      rcases hq with h' | ⟨s, hs, hd⟩
      · exact old (.inl h')
      · rcases List.mem_append.mp hs with h' | h'
        · exact old (.inr ⟨s, h', hd⟩)
        · rw [List.mem_singleton.mp h'] at hd
          exact .inl (List.mem_append_right _ (List.mem_map.mpr ⟨q, hd, rfl⟩))

theorem firstUnmet_none {qs : List Request} (h : firstUnmet qs = none) {n : String} {v : Version} (hv : wanted qs n = some v)
    {q : Request} (hq : q ∈ qs) (hn : q.name = n) : v.gives q.version = true := by
  have := List.findSome?_eq_none_iff.mp h q hq
  rw [hn] at this
  exact (Rack.Project.unmet_names_what_is_unmet qs n).2 this v hv q hq hn

/-- What is taken of a complete reading is what minimal version selection gives. -/
theorem selected_of {rs : List Release} {own : List Own} {f : Found} (inv : Walked rs own [] f) (met : firstUnmet f.requests = none) :
    Selected rs own (pick (chosen f) ((asked own).map (·.name)) []) := by
  have start : Picked own (chosen f) (chosen f) ((asked own).map (·.name)) [] :=
    ⟨by simp, fun n hn => by
      obtain ⟨q, hq, e⟩ := List.mem_map.mp hn
      rw [← e]
      exact .asked hq, by simp, fun q hq => .inl (by
      rcases hq with h | ⟨_, h, _⟩
      · exact List.mem_map.mpr ⟨q, h, rfl⟩
      · cases h)⟩
  obtain ⟨rest, p⟩ := pick_sound start
  generalize pick (chosen f) ((asked own).map (·.name)) [] = cans at p
  have sub : ∀ r ∈ cans, r ∈ f.releases ∧ wanted f.requests r.name = some r.version := fun r hr =>
    mem_chosen.mp (p.parts.mem_iff.mp (List.mem_append_left _ hr))
  have read_cans : ∀ r ∈ cans, Read rs own ⟨r.name, r.version⟩ ∧ ownOf own r.name = none := fun r hr =>
    inv.noted _ (inv.named r (sub r hr).1).1
  refine ⟨fun r hr => ⟨(release_named (inv.named r (sub r hr).1).2.1).1, (read_cans r hr).2⟩, ?_, fun q hq ho => ?_, fun q hq o ho => ?_,
    fun q hq ho => ?_, p.needed, fun r hr => ⟨(read_cans r hr).1, fun q hq hn => ?_⟩⟩
  · have h := (p.parts.map (·.name)).nodup_iff.mpr (chosen_once inv)
    rw [List.map_append] at h
    exact (List.nodup_append.mp h).1
  · rcases settled_of_read inv hq with ⟨o, h, _⟩ | h
    · rw [ho] at h
      cases h
    · obtain ⟨r, hr, e⟩ := inv.has q h
      have := (inv.named r hr).2
      exact ⟨r, by rw [e]; exact this.1, allowed.mp this.2.1, this.2.2⟩
  · rcases settled_of_read inv hq with ⟨o', h, h'⟩ | h
    · rw [ho] at h
      cases h
      exact h'
    · rw [(inv.noted q h).2] at ho
      cases ho
  · have hq' : Read rs own q := by
      rcases hq with h | ⟨r, hr, hd⟩
      · exact .asked h
      · exact .used (read_cans r hr).1 (read_cans r hr).2 (inv.named r (sub r hr).1).2.1 hd
    rcases settled_of_read inv hq' with ⟨o, h, _⟩ | h
    · rw [ho] at h
      cases h
    · rcases p.closed q hq with h' | h' | h'
      · cases h'
      · exact h'
      · obtain ⟨r, hr, e⟩ := chosen_has inv h
        exact absurd e (h' r hr)
  · have h : q ∈ f.requests := by
      rcases settled_of_read inv hq with ⟨o, h, _⟩ | h
      · rw [hn, (read_cans r hr).2] at h
        cases h
      · exact h
    exact ⟨Rack.Project.wanted_largest (sub r hr).2 q h hn, firstUnmet_none met (sub r hr).2 h hn⟩

/-! ## Lemmas: the order -/

theorem ordered_mono {a b : List String} (h : ∀ n ∈ a, n ∈ b) : ∀ {ns : List Node}, Ordered a ns → Ordered b ns
  | [], _ => trivial
  | _ :: _, ⟨h1, h2⟩ => ⟨fun m hm => h m (h1 m hm), ordered_mono (fun m hm => by
      rcases List.mem_cons.mp hm with rfl | hm
      · exact List.mem_cons_self ..
      · exact List.mem_cons_of_mem _ (h m hm)) h2⟩

theorem peel_sound (done : List String) (left : List Node) :
    ∃ order, (order ++ peel done left).Perm left ∧ Ordered done order ∧
      ∀ n ∈ peel done left, ∃ b ∈ n.needs, b ∉ done ∧ b ∉ order.map (·.name) := by
  fun_induction peel done left with
  | case1 done left h =>
    refine ⟨[], by simp, trivial, fun n hn => ?_⟩
    have := List.find?_eq_none.mp h n hn
    simpa using this
  | case2 done left n h ih =>
    obtain ⟨order, perm, ord, stuck⟩ := ih
    have hm := List.mem_of_find?_eq_some h
    have hr := List.find?_some h
    refine ⟨n :: order, ?_, ⟨by simpa using hr, ord⟩, fun m hm => ?_⟩
    · rw [List.cons_append]
      exact (List.Perm.cons n perm).trans (List.perm_cons_erase hm).symm
    · obtain ⟨b, hb, hd, ho⟩ := stuck m hm
      simp only [List.mem_cons, not_or] at hd
      exact ⟨b, hb, hd.2, by simp only [List.map_cons, List.mem_cons, not_or]; exact ⟨hd.1, ho⟩⟩

/-- Every crate that one of a whole selection needs is among its crates. -/
theorem needs_there {rs : List Release} {own : List Own} {cans : List Release} (s : Selected rs own cans) {d : Node}
    (hd : d ∈ nodes own cans) {b : String} (hb : b ∈ d.needs) : ∃ e ∈ nodes own cans, e.name = b := by
  have key : ∀ q : Request, (q ∈ asked own ∨ ∃ r ∈ cans, q ∈ r.dependencies) → ∃ e ∈ nodes own cans, e.name = q.name := by
    intro q hq
    cases ho : ownOf own q.name with
    | some o =>
      refine ⟨⟨o.name, o.dependencies.map (·.name)⟩, List.mem_append_left _ (List.mem_map.mpr ⟨o, List.mem_of_find?_eq_some ho, rfl⟩), ?_⟩
      simpa using List.find?_some ho
    | none =>
      obtain ⟨r, hr, e⟩ := s.whole q hq ho
      exact ⟨⟨r.name, r.dependencies.map (·.name)⟩, List.mem_append_right _ (List.mem_map.mpr ⟨r, hr, rfl⟩), e⟩
  rcases List.mem_append.mp hd with h | h
  · obtain ⟨o, ho, e⟩ := List.mem_map.mp h
    subst e
    obtain ⟨q, hq, e⟩ := List.mem_map.mp hb
    rw [← e]
    exact key q (.inl (List.mem_flatMap.mpr ⟨o, ho, hq⟩))
  · obtain ⟨r, hr, e⟩ := List.mem_map.mp h
    subst e
    obtain ⟨q, hq, e⟩ := List.mem_map.mp hb
    rw [← e]
    exact key q (.inr ⟨r, hr, hq⟩)

/-! ## Specifications and claims -/

/-- The type of the selection. -/
abbrev Selecting := List Release → List Own → Verdict

/-- What is locked is what minimal version selection gives, whole and nothing
beside it, of releases that may all be used; it is no more than a lock holds, and
there is an order in which every crate comes after those that it needs. -/
@[lungo_spec "lungo.state"]
def LocksWhatIsSelected (f : Selecting) : Prop :=
  ∀ rs own cans, f rs own = .locked cans →
    Selected rs own cans ∧ cans.length ≤ mostLocked ∧ ∃ order, order.Perm (nodes own cans) ∧ Ordered [] order

/-- A refusal says what is so. -/
@[lungo_spec "lungo.state"]
def RefusesForACause (f : Selecting) : Prop :=
  ∀ rs own why, f rs own = .refused why → Cause rs own why

theorem start {rs : List Release} {own : List Own} : Walked rs own (asked own) ⟨[], []⟩ :=
  ⟨fun _ h => .asked h, by simp, by simp, by simp, fun _ h => .inl (by
    rcases h with h | ⟨_, h, _⟩
    · exact h
    · cases h), by simp⟩

@[lungo_claim "lungo.law" subject select spec LocksWhatIsSelected]
theorem select_locks_what_is_selected : LocksWhatIsSelected select := by
  intro rs own cans h
  have w := walk_sound (rs := rs) (own := own) (room := mostRead) start (by simp)
  unfold select at h
  split at h
  · cases h
  · rename_i f hf
    rw [hf] at w
    split at h
    · cases h
    · rename_i hm
      have s := selected_of w hm
      simp only at h
      split at h
      · cases h
      · rename_i hc
        cases h
        unfold faultOf at hc
        split at hc
        · cases hc
        · rename_i hl
          refine ⟨s, by omega, ?_⟩
          obtain ⟨order, perm, ord, _⟩ := peel_sound [] (nodes own (pick (chosen f) ((asked own).map (·.name)) []))
          split at hc
          · rename_i hp
            rw [hp, List.append_nil] at perm
            exact ⟨order, perm, ord⟩
          · cases hc

@[lungo_claim "lungo.law" subject select spec RefusesForACause]
theorem select_refuses_for_a_cause : RefusesForACause select := by
  intro rs own why h
  have w := walk_sound (rs := rs) (own := own) (room := mostRead) start (by simp)
  unfold select at h
  split at h
  · rename_i hf
    rw [hf] at w
    cases h
    exact w
  · rename_i f hf
    rw [hf] at w
    split at h
    · rename_i q hq
      cases h
      obtain ⟨p, _, hu⟩ := List.exists_of_findSome?_eq_some hq
      obtain ⟨hm, hn, v, hv, hg⟩ := (Rack.Project.unmet_names_what_is_unmet f.requests p.name).1 q hu
      obtain ⟨o, ho, on, ov⟩ := Rack.Project.wanted_mem hv
      refine ⟨(w.noted q hm).1, (w.noted q hm).2, o, (w.noted o ho).1, by rw [on, hn], fun x hx xn => ?_, by rw [ov]; exact hg⟩
      rw [ov]
      refine Rack.Project.wanted_largest hv x ?_ (by rw [xn, hn])
      rcases settled_of_read w hx with ⟨y, hy, _⟩ | hx
      · rw [xn, (w.noted q hm).2] at hy
        cases hy
      · exact hx
    · rename_i hm
      have s := selected_of w hm
      simp only at h
      split at h
      · rename_i hc
        cases h
        unfold faultOf at hc
        split at hc
        · cases hc
          exact ⟨_, s, by assumption⟩
        · obtain ⟨order, perm, _, stuck⟩ := peel_sound [] (nodes own (pick (chosen f) ((asked own).map (·.name)) []))
          split at hc
          · cases hc
          · rename_i n rest hp
            cases hc
            rw [hp] at perm stuck
            refine ⟨_, s, by simp, fun m hm => ?_⟩
            obtain ⟨d, hd, e⟩ := List.mem_map.mp hm
            have hd' := perm.mem_iff.mp (List.mem_append_right order hd)
            obtain ⟨b, hb, _, hb'⟩ := stuck d hd
            refine ⟨d, hd', e, b, hb, ?_⟩
            obtain ⟨x, hx, ex⟩ := needs_there s hd' hb
            rcases List.mem_append.mp (perm.mem_iff.mpr hx) with hx | hx
            · exact absurd (List.mem_map.mpr ⟨x, hx, ex⟩) hb'
            · exact List.mem_map.mpr ⟨x, hx, ex⟩
      · cases h

end Rack.Selection
