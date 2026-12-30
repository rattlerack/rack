/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a recipe's can is guaranteed to hold, proved, and registered with lungo as
claims about `take`: the packaging is never the author's, a build script of the
recipe's is the can's only one, a repository's root
gives only licence files and a NOTICE that the library's folder lacks, all that is the
library's own is there, each file once, and a recipe is refused exactly where
the author packages the library himself, both have a build script, no licence
file is found or a text is lacking; the licence files it takes are as any can's have to be, and no file that
may hold a condition of the author's is left out unless it is named.

And what is guaranteed of `next`: it brings only the greatest release that is
tagged, or the greatest pre-release where the newest listed is one and no release is new, newer than all that are listed, at the one commit of its tag;
only where the author is known to tag this can by its number, a recipe packages
its newest version, no pull request has the version and nobody said stop; and
where it brings none, the reason it gives is so.
-/
import Lungo
import RackFormal.LicencesLaws
import RackFormal.ProjectLaws
import RackFormal.Recipe

namespace Rack.Recipe

open Rack.Project (Version)

/-! ## Lemmas -/

theorem pick_some {folder top : List Name} {n : Name} {o : Origin} (h : pick folder top n = some o) :
    (o = .folder ∧ n ∈ folder) ∨ (o = .top ∧ n ∉ folder ∧ n ∈ top) := by
  unfold pick at h
  split at h
  next hf => injection h with h; exact Or.inl ⟨h.symm, by simpa using hf⟩
  next hf =>
    split at h
    next ht => injection h with h; exact Or.inr ⟨h.symm, by simpa using hf, by simpa using ht⟩
    · cases h

theorem pick_none {folder top : List Name} {n : Name} : pick folder top n = none ↔ n ∉ folder ∧ n ∉ top := by
  unfold pick
  split
  next hf => simp at hf; simp [hf]
  next hf => split <;> simp_all

/-- What a can that is taken is made of. -/
theorem take_taken {script : Bool} {t : Licences.Table} {e : Licences.Expr} {lv : List (Origin × String)} {folder top : List Name} {ft tt : List Licences.File}
    {fs : List (Name × Origin)} {ts : List Terms} (h : take script t e lv folder top ft tt = .taken fs ts) :
    Name.manifest ∉ folder ∧
    (script = true → Name.script ∉ folder) ∧
    unsaid lv ft tt = none ∧
    ts = terms (Licences.isFirst e) (Licences.texts t e) (found ft tt) ∧
    Licences.lacking (Licences.texts t e) (named ts) = [] ∧
      ∀ n o, (n, o) ∈ fs ↔ (n = .manifest ∧ o = .recipe) ∨ (n = .module ∧ o = .generated) ∨ (n = .build ∧ o = .generated) ∨
        (script = true ∧ n = .script ∧ o = .recipe) ∨ (n = .notice ∧ pick folder top .notice = some o) ∨ (own n = true ∧ n ∈ folder ∧ o = .folder) := by
  unfold take at h
  split at h
  · cases h
  next hm =>
  split at h
  · cases h
  next hs =>
  split at h
  · cases h
  split at h
  · cases h
  next hu =>
  simp only at h
  split at h
  next hl =>
    injection h with h ht
    subst h
    subst ht
    refine ⟨by simpa using hm, by simpa using hs, hu, rfl, List.isEmpty_iff.mp hl, fun n o => ?_⟩
    simp only [List.mem_append, List.mem_cons, List.not_mem_nil, or_false, List.mem_map, List.mem_filter, Option.mem_toList,
      List.mem_ite_nil_right, Prod.mk.injEq]
    constructor
    · rintro ((h | h | h) | ⟨h, a, b⟩ | ⟨a, ha, rfl, rfl⟩ | ⟨a, ⟨ha, ho⟩, rfl, rfl⟩)
      · exact Or.inl h
      · exact Or.inr (Or.inl h)
      · exact Or.inr (Or.inr (Or.inl h))
      · exact Or.inr (Or.inr (Or.inr (Or.inl ⟨h, a, b⟩)))
      · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, ha⟩))))
      · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr ⟨ho, ha, rfl⟩))))
    · rintro (h | h | h | ⟨h, a, b⟩ | ⟨rfl, h⟩ | ⟨ho, hn, rfl⟩)
      · exact Or.inl (Or.inl h)
      · exact Or.inl (Or.inr (Or.inl h))
      · exact Or.inl (Or.inr (Or.inr h))
      · exact Or.inr (Or.inl ⟨h, a, b⟩)
      · exact Or.inr (Or.inr (Or.inl ⟨o, h, rfl, rfl⟩))
      · exact Or.inr (Or.inr (Or.inr ⟨n, ⟨hn, ho⟩, rfl, rfl⟩))
  · cases h

/-- Each licence file that the can takes is one that is there and is made of the texts needed; it has its
own name, or is the only one and has the name LICENSE. -/
theorem mem_terms {alone : Bool} {needed : List String} {there : List Terms} {x : Terms}
    (h : x ∈ terms alone needed there) :
    ∃ y ∈ there, x.file = y.file ∧ x.origin = y.origin ∧ Licences.fits needed y.file = true ∧
      (alone = true → x.name = Licences.licenseFile ∧ terms alone needed there = [x]) ∧ (alone = false → x = y) := by
  unfold terms at h ⊢
  cases alone with
  | false =>
    simp only [Bool.false_eq_true, ite_false, List.mem_filter] at h
    exact ⟨x, h.1, rfl, rfl, h.2, by simp, by simp⟩
  | true =>
    simp only [ite_true] at h ⊢
    split at h
    next y hy =>
      have hx : x = y := by simpa using h
      subst hx
      have hm := List.mem_filter.mp (List.mem_of_find?_eq_some hy)
      have hn : x.name = Licences.licenseFile := by simpa using List.find?_some hy
      exact ⟨x, hm.1, rfl, rfl, hm.2, fun _ => ⟨hn, by simp⟩, by simp⟩
    next hy =>
      cases hf : there.filter (fun x => Licences.fits needed x.file) with
      | nil => simp [hf] at h
      | cons y rest =>
        have hm : y ∈ there.filter (fun x => Licences.fits needed x.file) := by simp [hf]
        have hm := List.mem_filter.mp hm
        simp only [hf, List.take_succ_cons, List.take_zero, List.map_cons, List.map_nil, List.mem_singleton] at h ⊢
        subst h
        exact ⟨y, hm.1, rfl, rfl, hm.2, fun _ => ⟨rfl, rfl⟩, by simp⟩

theorem mem_found {ft tt : List Licences.File} {x : Terms} :
    x ∈ found ft tt ↔ x.name = x.file.name ∧
      ((x.origin = .folder ∧ x.file ∈ ft) ∨ (x.origin = .top ∧ x.file ∈ tt ∧ ∀ g ∈ ft, g.name ≠ x.file.name)) := by
  obtain ⟨n, f, o⟩ := x
  simp only [found, List.mem_append, List.mem_map, List.mem_filter, Terms.mk.injEq, Bool.not_eq_true', List.any_eq_false,
    beq_iff_eq]
  constructor
  · rintro (⟨a, ha, rfl, rfl, rfl⟩ | ⟨a, ⟨ha, hb⟩, rfl, rfl, rfl⟩)
    · exact ⟨rfl, .inl ⟨rfl, ha⟩⟩
    · exact ⟨rfl, .inr ⟨rfl, ha, hb⟩⟩
  · rintro ⟨rfl, ⟨rfl, ha⟩ | ⟨rfl, ha, hb⟩⟩
    · exact .inl ⟨f, ha, rfl, rfl, rfl⟩
    · exact .inr ⟨f, ⟨ha, hb⟩, rfl, rfl, rfl⟩

/-! ## The laws -/

/-- The type of the decision. -/
abbrev Taker := Bool → Licences.Table → Licences.Expr → List (Origin × String) → List Name → List Name → List Licences.File → List Licences.File → Verdict

/-- A can has its rack.toml from the recipe and both Bazel files from rack, and
none of the three from its author's repository. A build script that the recipe
has is the can's, and no other is; without one, a script is the author's. -/
@[lungo_spec "lungo.state"]
def PackagingIsTheRegistrys (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt fs ts, d script t e lv folder top ft tt = .taken fs ts → ∀ o,
    ((.manifest, o) ∈ fs ↔ o = .recipe) ∧ ((.module, o) ∈ fs ↔ o = .generated) ∧ ((.build, o) ∈ fs ↔ o = .generated) ∧
      ((.script, o) ∈ fs ↔ if script then o = .recipe else .script ∈ folder ∧ o = .folder)

/-- The repository's root gives licence files and a NOTICE and nothing else, and only
what it has and the library's folder has not. -/
@[lungo_spec "lungo.state"]
def RootGivesOnlyWhatIsLacking (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt fs ts, d script t e lv folder top ft tt = .taken fs ts →
    (∀ n, (n, .top) ∈ fs → n = .notice ∧ n ∉ folder ∧ n ∈ top) ∧
    (∀ x ∈ ts, x.origin = .top → x.file ∈ tt ∧ ∀ g ∈ ft, g.name ≠ x.file.name)

/-- The can has all that is the library's own, and the NOTICE that the folder or
the root has; what is said to be from the folder is there. -/
@[lungo_spec "lungo.state"]
def NothingIsLost (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt fs ts, d script t e lv folder top ft tt = .taken fs ts →
    (∀ n ∈ folder, own n = true ∨ n = .notice → (n, .folder) ∈ fs) ∧
    (.notice ∈ top → .notice ∉ folder → (.notice, .top) ∈ fs) ∧
    (∀ n, (n, .folder) ∈ fs → n ∈ folder) ∧
    (∀ x ∈ ts, x.origin = .folder → x.file ∈ ft)

/-- The licence files of a recipe's can are the author's, and are as any can's have to be: they have the text
of every licence that the recipe declares and no other, and one of the first licences by itself stands in
LICENSE alone. -/
@[lungo_spec "lungo.state"]
def LicencesStand (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt fs ts, d script t e lv folder top ft tt = .taken fs ts →
    Licences.fault t e (named ts) = none ∧ ∀ x ∈ ts, x.file ∈ ft ∨ x.file ∈ tt

/-- No file is taken from two places. -/
@[lungo_spec "lungo.state"]
def EachFromOnePlace (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt fs ts, d script t e lv folder top ft tt = .taken fs ts →
    (∀ n a b, (n, a) ∈ fs → (n, b) ∈ fs → a = b) ∧
    (∀ x ∈ ts, ∀ y ∈ ts, x.name = y.name → x.origin = y.origin)

/-- A recipe is refused for the author's own packaging exactly when the folder
has his rack.toml, for a second build script exactly when both have one, and for
want of a licence file exactly when neither place has one; the texts that a refusal names are those that the recipe's licence needs and
that no file taken has. -/
@[lungo_spec "lungo.state"]
def RefusedOnlyWithCause (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt,
    (d script t e lv folder top ft tt = .refused .packagedByAuthor ↔ .manifest ∈ folder) ∧
    (d script t e lv folder top ft tt = .refused .scriptByAuthor ↔ .manifest ∉ folder ∧ script = true ∧ .script ∈ folder) ∧
      (d script t e lv folder top ft tt = .refused .noLicense ↔ .manifest ∉ folder ∧ ¬(script = true ∧ .script ∈ folder) ∧ ft = [] ∧ tt = []) ∧
    (∀ xs, d script t e lv folder top ft tt = .refused (.lacking xs) →
      xs ≠ [] ∧ ∀ x ∈ xs, x ∈ Licences.texts t e ∧
        (Licences.isFirst e = false → ∀ f ∈ found ft tt, Licences.fits (Licences.texts t e) f.file = true → x ∉ f.file.holds))

/-- That every licence file that is not made of known texts alone is named as left out. -/
def AllSaid (leave : List (Origin × String)) (folder top : List Licences.File) : Prop :=
  (∀ f ∈ folder, f.holds = [] → (.folder, f.name) ∈ leave) ∧ (∀ f ∈ top, f.holds = [] → (.top, f.name) ∈ leave)

/-- No can is made whose repository holds, in the crate's folder or at its root, a licence file that is neither
known nor named as left out: a condition that an author wrote there is not dropped unseen. -/
@[lungo_spec "lungo.state"]
def NoTermsAreDroppedUnseen (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt fs ts, d script t e lv folder top ft tt = .taken fs ts → AllSaid lv ft tt

/-- A refusal for such a file names one that is there and that nobody named, and one for a name that is left out
names one that no such file has. -/
@[lungo_spec "lungo.state"]
def UnsaidIsSo (d : Taker) : Prop :=
  ∀ script t e lv folder top ft tt,
    (∀ o n, d script t e lv folder top ft tt = .refused (.unknownTerms o n) → (o, n) ∉ lv ∧ ∃ f, f.name = n ∧ f.holds = [] ∧ (f ∈ ft ∨ f ∈ tt)) ∧
    (∀ o n, d script t e lv folder top ft tt = .refused (.nothingToLeave o n) → (o, n) ∈ lv ∧
      (o = .folder → ∀ f ∈ ft, f.name = n → f.holds ≠ []) ∧ (o = .top → ∀ f ∈ tt, f.name = n → f.holds ≠ []))

/-- The same of a crate that its author packages: its licence files are his, are as any can's have to be, and
none beside them is dropped unseen. -/
@[lungo_spec "lungo.property"]
def PackedStand (p : Licences.Table → Licences.Expr → List (Origin × String) → List Licences.File → Except Refusal (List Licences.File)) : Prop :=
  ∀ t e lv there fs, p t e lv there = .ok fs →
    (∀ f ∈ fs, f ∈ there) ∧ Licences.fault t e fs = none ∧ AllSaid lv there []

theorem unsaid_none {lv : List (Origin × String)} {ft tt : List Licences.File} (h : unsaid lv ft tt = none) : AllSaid lv ft tt := by
  unfold unsaid at h
  split at h
  · cases h
  next hf =>
    split at h
    · cases h
    next ht =>
      constructor
      · intro f hm he
        have := List.find?_eq_none.mp hf f hm
        simpa [unknown, he] using this
      · intro f hm he
        have := List.find?_eq_none.mp ht f hm
        simpa [unknown, he] using this

theorem unsaid_some {lv : List (Origin × String)} {ft tt : List Licences.File} {r : Refusal} (h : unsaid lv ft tt = some r) :
    (∃ o n, r = .unknownTerms o n ∧ (o, n) ∉ lv ∧ ∃ f, f.name = n ∧ f.holds = [] ∧ (f ∈ ft ∨ f ∈ tt)) ∨
    (∃ o n, r = .nothingToLeave o n ∧ (o, n) ∈ lv ∧
      (o = .folder → ∀ f ∈ ft, f.name = n → f.holds ≠ []) ∧ (o = .top → ∀ f ∈ tt, f.name = n → f.holds ≠ [])) := by
  unfold unsaid at h
  split at h
  next f hf =>
    injection h with h
    have hp := List.find?_some hf
    simp only [unknown, Bool.and_eq_true, List.isEmpty_iff, Bool.not_eq_true', List.contains_eq_mem, decide_eq_false_iff_not] at hp
    exact .inl ⟨_, _, h.symm, hp.2, f, rfl, hp.1, .inl (List.mem_of_find?_eq_some hf)⟩
  next =>
    split at h
    next f hf =>
      injection h with h
      have hp := List.find?_some hf
      simp only [unknown, Bool.and_eq_true, List.isEmpty_iff, Bool.not_eq_true', List.contains_eq_mem, decide_eq_false_iff_not] at hp
      exact .inl ⟨_, _, h.symm, hp.2, f, rfl, hp.1, .inr (List.mem_of_find?_eq_some hf)⟩
    next =>
      split at h
      next l hl =>
        injection h with h
        obtain ⟨o, n⟩ := l
        have hp := List.find?_some hl
        simp only [unknown, Bool.not_eq_true', Bool.or_eq_false_iff, List.any_eq_false, Bool.and_eq_true, List.isEmpty_iff,
          beq_iff_eq, Prod.mk.injEq, not_and] at hp
        refine .inr ⟨o, n, h.symm, List.mem_of_find?_eq_some hl, ?_, ?_⟩
        · exact fun ho f hf hn he => hp.1 f hf he ho hn.symm
        · exact fun ho f hf hn he => hp.2 f hf he ho hn.symm
      · cases h

@[lungo_claim "lungo.law" subject take spec NoTermsAreDroppedUnseen]
theorem take_no_terms_are_dropped_unseen : NoTermsAreDroppedUnseen take := by
  intro script t e lv folder top ft tt fs ts h
  exact unsaid_none (take_taken h).2.2.1

@[lungo_claim "lungo.law" subject take spec UnsaidIsSo]
theorem take_unsaid_is_so : UnsaidIsSo take := by
  intro script t e lv folder top ft tt
  unfold take
  split
  · simp
  split
  · simp
  split
  · simp
  split
  next r hr =>
    rcases unsaid_some hr with ⟨o, n, rfl, h⟩ | ⟨o, n, rfl, h⟩
    · refine ⟨fun o' n' he => ?_, fun o' n' he => ?_⟩
      · injection he with he; injection he with h1 h2; subst h1; subst h2; exact h
      · injection he with he; cases he
    · refine ⟨fun o' n' he => ?_, fun o' n' he => ?_⟩
      · injection he with he; cases he
      · injection he with he; injection he with h1 h2; subst h1; subst h2; exact h
  next =>
    simp only
    split <;> simp

@[lungo_claim "lungo.law" subject packed spec PackedStand]
theorem packed_stand : PackedStand packed := by
  intro t e lv there fs h
  unfold packed at h
  split at h
  · cases h
  split at h
  · cases h
  next hu =>
  simp only at h
  split at h
  next hl =>
    injection h with h
    refine ⟨fun f hf => ?_, (Licences.fault_faultless_when_whole t e fs).mpr ⟨fun hi f hf => ?_, fun f hf => ?_, fun y hy => ?_⟩, unsaid_none hu⟩
    · rw [← h] at hf; exact (List.mem_filter.mp hf).1
    · rw [← h] at hf
      have hp := (List.mem_filter.mp hf).2
      simp only [hi, Bool.not_true, Bool.false_or, Bool.and_eq_true, beq_iff_eq] at hp
      exact hp.2
    · rw [← h] at hf
      exact Licences.fits_iff.mp (Bool.and_eq_true _ _ ▸ (List.mem_filter.mp hf).2).1
    · rw [h] at hl
      apply Classical.byContradiction
      intro hc
      have : y ∈ Licences.lacking (Licences.texts t e) fs := Licences.mem_lacking.mpr ⟨hy, fun x hx hh => hc ⟨x, hx, hh⟩⟩
      rw [List.isEmpty_iff.mp hl] at this
      cases this
  · cases h

@[lungo_claim "lungo.law" subject take spec PackagingIsTheRegistrys]
theorem take_packaging_is_the_registrys : PackagingIsTheRegistrys take := by
  intro script t e lv folder top ft tt fs ts h o
  obtain ⟨_, hs, _, _, _, hm⟩ := take_taken h
  cases script <;> simp_all [own]

@[lungo_claim "lungo.law" subject take spec RootGivesOnlyWhatIsLacking]
theorem take_root_gives_only_what_is_lacking : RootGivesOnlyWhatIsLacking take := by
  intro script t e lv folder top ft tt fs ts h
  obtain ⟨_, hs, _, ht, _, hm⟩ := take_taken h
  refine ⟨fun n hn => ?_, fun x hx ho => ?_⟩
  · rcases (hm n .top).mp hn with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, _, e⟩ | ⟨rfl, hp⟩ | ⟨_, _, e⟩
    · cases e
    · cases e
    · cases e
    · cases e
    · rcases pick_some hp with ⟨e, _⟩ | ⟨_, a, b⟩
      · cases e
      · exact ⟨rfl, a, b⟩
    · cases e
  · subst ht
    obtain ⟨y, hy, hf, hoy, _⟩ := mem_terms hx
    rcases (mem_found.mp hy).2 with ⟨a, _⟩ | ⟨_, a, b⟩
    · rw [← hoy, ho] at a; cases a
    · rw [hf]; exact ⟨a, b⟩

@[lungo_claim "lungo.law" subject take spec NothingIsLost]
theorem take_nothing_is_lost : NothingIsLost take := by
  intro script t e lv folder top ft tt fs ts h
  obtain ⟨_, hs, _, ht, _, hm⟩ := take_taken h
  refine ⟨fun n hn hk => ?_, fun ht hf => ?_, fun n hn => ?_, fun x hx ho => ?_⟩
  · rcases hk with hk | rfl
    · simp [hm, hk, hn]
    · simp [hm, pick, hn]
  · simp [hm, pick, hf, ht]
  · rcases (hm n .folder).mp hn with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, _, e⟩ | ⟨rfl, hp⟩ | ⟨_, hf, _⟩
    · cases e
    · cases e
    · cases e
    · cases e
    · rcases pick_some hp with ⟨_, a⟩ | ⟨e, _⟩
      · exact a
      · cases e
    · exact hf
  · subst ht
    obtain ⟨y, hy, hf, hoy, _⟩ := mem_terms hx
    rcases (mem_found.mp hy).2 with ⟨_, a⟩ | ⟨a, _⟩
    · rw [hf]; exact a
    · rw [← hoy, ho] at a; cases a

@[lungo_claim "lungo.law" subject take spec LicencesStand]
theorem take_licences_stand : LicencesStand take := by
  intro script t e lv folder top ft tt fs ts h
  obtain ⟨_, _, _, ht, hl, _⟩ := take_taken h
  subst ht
  constructor
  · unfold Licences.fault
    rw [List.find?_eq_none.mpr, List.find?_eq_none.mpr]
    · simp [hl]
    · intro f hf
      obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hf
      obtain ⟨y, _, hy, _, hfit, _⟩ := mem_terms hx
      have : Licences.fits (Licences.texts t e) ⟨x.name, x.file.holds⟩ = true := by rw [hy]; exact hfit
      simp [this]
    · intro f hf
      obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hf
      obtain ⟨y, _, _, _, _, ha, _⟩ := mem_terms hx
      cases hi : Licences.isFirst e
      · simp
      · simp [(ha hi).1]
  · intro x hx
    obtain ⟨y, hy, hf, _⟩ := mem_terms hx
    rw [hf]
    rcases (mem_found.mp hy).2 with ⟨_, a⟩ | ⟨_, a, _⟩
    · exact .inl a
    · exact .inr a

@[lungo_claim "lungo.law" subject take spec EachFromOnePlace]
theorem take_each_from_one_place : EachFromOnePlace take := by
  intro script t e lv folder top ft tt fs ts h
  obtain ⟨_, hs, _, ht, _, hm⟩ := take_taken h
  constructor
  · intro n a b ha hb
    have ha := (hm n a).mp ha
    have hb := (hm n b).mp hb
    cases script <;> cases n <;> simp_all [own]
  · intro x hx y hy hn
    subst ht
    obtain ⟨x', hx', _, _, _, hxa, hxn⟩ := mem_terms hx
    obtain ⟨y', hy', _, _, _, hya, hyn⟩ := mem_terms hy
    cases hi : Licences.isFirst e with
    | true =>
      have := (hxa hi).2
      rw [(hya hi).2] at this
      injection this with this
      rw [this]
    | false =>
      have hx := mem_found.mp (hxn hi ▸ hx')
      have hy := mem_found.mp (hyn hi ▸ hy')
      rw [hx.1, hy.1] at hn
      rcases hx.2 with ⟨a, b⟩ | ⟨a, _, b⟩ <;> rcases hy.2 with ⟨c, d⟩ | ⟨c, _, d⟩
      · rw [a, c]
      · exact absurd hn (d _ b)
      · exact absurd hn.symm (b _ d)
      · rw [a, c]

theorem found_nil {ft tt : List Licences.File} : found ft tt = [] ↔ ft = [] ∧ tt = [] := by
  constructor
  · intro h
    simp only [found, List.append_eq_nil_iff, List.map_eq_nil_iff] at h
    obtain ⟨rfl, h⟩ := h
    exact ⟨rfl, List.eq_nil_iff_forall_not_mem.mpr (by simpa using h)⟩
  · rintro ⟨rfl, rfl⟩; rfl

@[lungo_claim "lungo.law" subject take spec RefusedOnlyWithCause]
theorem take_refused_only_with_cause : RefusedOnlyWithCause take := by
  intro script t e lv folder top ft tt
  unfold take
  split
  next hm => simp at hm; simp [hm]
  next hm =>
    simp at hm
    split
    next hs => simp at hs; simp [hm, hs]
    next hs =>
    have hs : ¬(script = true ∧ Name.script ∈ folder) := by simpa using hs
    split
    next hl =>
      have := found_nil.mp (List.isEmpty_iff.mp hl)
      exact ⟨by simp [hm], by simpa [hm] using hs, by simpa [hm, this] using hs, by simp⟩
    next hl =>
      have hne : ¬(ft = [] ∧ tt = []) := fun h => hl (List.isEmpty_iff.mpr (found_nil.mpr h))
      split
      next r hr =>
        have hrs : r ≠ .packagedByAuthor ∧ r ≠ .scriptByAuthor ∧ r ≠ .noLicense ∧ ∀ xs, r ≠ .lacking xs := by
          rcases unsaid_some hr with ⟨o, n, rfl, _⟩ | ⟨o, n, rfl, _⟩ <;> simp
        refine ⟨by simp [hm, hrs.1], ⟨fun h => ?_, fun h => absurd h.2 hs⟩, ⟨fun h => ?_, fun h => absurd h.2.2 hne⟩, fun xs h => ?_⟩
        · injection h with h; exact absurd h hrs.2.1
        · injection h with h; exact absurd h hrs.2.2.1
        · injection h with h; exact absurd h (hrs.2.2.2 xs)
      simp only
      split
      · exact ⟨by simp [hm], ⟨by simp, fun h => absurd h.2 hs⟩, ⟨by simp, fun h => absurd h.2.2 hne⟩, by simp⟩
      next hk =>
        refine ⟨by simp [hm], ⟨by simp, fun h => absurd h.2 hs⟩, ⟨by simp, fun h => absurd h.2.2 hne⟩, ?_⟩
        intro xs hx
        injection hx with hx
        injection hx with hx
        subst hx
        refine ⟨fun h => hk (List.isEmpty_iff.mpr h), fun x hx => ?_⟩
        simp only [Licences.lacking, List.mem_filter, Bool.not_eq_true', List.any_eq_false] at hx
        refine ⟨hx.1, fun hi f hf hfit hh => ?_⟩
        refine hx.2 ⟨f.name, f.file.holds⟩ (List.mem_map.mpr ⟨f, ?_, rfl⟩) (by simpa using hh)
        simp [terms, hi, hf, hfit]

/-! ## The next version -/

theorem newest_none {ls : List Listed} (h : newest ls = none) : ls = [] := by
  cases ls with
  | nil => rfl
  | cons l rest =>
    unfold newest at h
    split at h
    · cases h
    · split at h <;> cases h

theorem newest_some {ls : List Listed} {n : Listed} (h : newest ls = some n) :
    n ∈ ls ∧ ∀ l ∈ ls, l.version.le n.version = true := by
  induction ls generalizing n with
  | nil => cases h
  | cons l rest ih =>
    unfold newest at h
    split at h
    next hr =>
      injection h with h
      subst h
      simp [newest_none hr, Version.le_refl]
    next m hr =>
      obtain ⟨hm, hall⟩ := ih hr
      split at h
      next hle =>
        injection h with h
        subst h
        refine ⟨List.mem_cons_self .., fun x hx => ?_⟩
        rcases List.mem_cons.mp hx with rfl | hx
        · exact Version.le_refl _
        · exact Version.le_trans (hall x hx) hle
      next hle =>
        injection h with h
        subst h
        refine ⟨List.mem_cons_of_mem _ hm, fun x hx => ?_⟩
        rcases List.mem_cons.mp hx with rfl | hx
        · exact Version.le_total (by simpa using hle)
        · exact hall x hx

theorem latest_none {ts : List Tag} (h : latest ts = none) : ts = [] := by
  cases ts with
  | nil => rfl
  | cons t rest =>
    unfold latest at h
    split at h
    · cases h
    · split at h <;> cases h

theorem latest_some {ts : List Tag} {n : Tag} (h : latest ts = some n) :
    n ∈ ts ∧ ∀ t ∈ ts, t.version.le n.version = true := by
  induction ts generalizing n with
  | nil => cases h
  | cons t rest ih =>
    unfold latest at h
    split at h
    next hr =>
      injection h with h
      subst h
      simp [latest_none hr, Version.le_refl]
    next m hr =>
      obtain ⟨hm, hall⟩ := ih hr
      split at h
      next hle =>
        injection h with h
        subst h
        refine ⟨List.mem_cons_self .., fun x hx => ?_⟩
        rcases List.mem_cons.mp hx with rfl | hx
        · exact Version.le_refl _
        · exact Version.le_trans (hall x hx) hle
      next hle =>
        injection h with h
        subst h
        refine ⟨List.mem_cons_of_mem _ hm, fun x hx => ?_⟩
        rcases List.mem_cons.mp hx with rfl | hx
        · exact Version.le_total (by simpa using hle)
        · exact hall x hx

theorem first_none {ts : List Tag} (h : first ts = none) : ts = [] := by
  unfold first at h
  split at h
  · cases h
  · exact latest_none h

theorem first_some {ts : List Tag} {n : Tag} (h : first ts = some n) :
    n ∈ ts ∧ (∀ t ∈ ts, t.version.isRelease = true → n.version.isRelease = true ∧ t.version.le n.version = true) ∧
      (n.version.isRelease = false → ∀ t ∈ ts, t.version.isRelease = false ∧ t.version.le n.version = true) := by
  unfold first at h
  split at h
  next x hx =>
    injection h with h; subst h
    obtain ⟨hm, hall⟩ := latest_some hx
    obtain ⟨hm, hr⟩ := List.mem_filter.mp hm
    refine ⟨hm, fun t ht r => ⟨hr, hall t (List.mem_filter.mpr ⟨ht, r⟩)⟩, fun p => ?_⟩
    rw [hr] at p; cases p
  next hx =>
    obtain ⟨hm, hall⟩ := latest_some h
    have none : ∀ t ∈ ts, t.version.isRelease = false := by
      intro t ht
      cases r : t.version.isRelease with
      | false => rfl
      | true =>
        have : t ∈ ts.filter (·.version.isRelease) := List.mem_filter.mpr ⟨ht, r⟩
        rw [latest_none hx] at this; cases this
    refine ⟨hm, fun t ht r => ?_, fun _ t ht => ⟨none t ht, hall t ht⟩⟩
    rw [none t ht] at r; cases r

/-- `l` is a listed version with the greatest number. -/
def Newest (c : Can) (l : Listed) : Prop :=
  l ∈ c.listed ∧ ∀ m ∈ c.listed, m.version.le l.version = true

/-- A tag is one to bring by what it is: a release that is not marked as a pre-release, or a pre-release where the
newest version listed is one too. -/
def Fit (c : Can) (t : Tag) : Prop :=
  (t.version.isRelease = true → t.pre = false) ∧
    (t.version.isRelease = false → ∃ l, Newest c l ∧ l.version.isRelease = false)

/-- `t` is such a tag, newer than all that is listed. -/
def New (c : Can) (t : Tag) : Prop :=
  t ∈ c.tags ∧ Fit c t ∧ ∀ l ∈ c.listed, t.version.le l.version = false

/-- What each answer rests on. -/
def Cause (c : Can) : Next → Prop
  | .stopped => c.stopped = true
  | .unlisted => c.stopped = false ∧ c.listed = []
  | .byAuthor => c.stopped = false ∧ ∃ l, Newest c l ∧ l.recipe = false
  | .untagged v => c.stopped = false ∧ ∃ l, Newest c l ∧ l.recipe = true ∧ l.version = v ∧ ∀ t ∈ c.tags, t.version ≠ v
  | .moved v => c.stopped = false ∧ ∃ l, Newest c l ∧ l.recipe = true ∧ l.version = v ∧
      (∃ t ∈ c.tags, t.version = v) ∧ ∀ t ∈ c.tags, t.version = v → t.commit ≠ l.commit
  | .current => Follows c ∧ ∀ t, ¬New c t
  | .asked v => Follows c ∧ v ∈ c.pulls ∧ Greatest c v
  | .unclear v => Follows c ∧ v ∉ c.pulls ∧ Greatest c v ∧
      ∃ t u, New c t ∧ New c u ∧ t.version = v ∧ u.version = v ∧ t.commit ≠ u.commit
  | .bring v k => Follows c ∧ v ∉ c.pulls ∧ Greatest c v ∧
      (∃ t, New c t ∧ t.version = v) ∧ ∀ t, New c t → t.version = v → t.commit = k
where
  /-- New versions of the can are looked for: nobody said stop, a recipe
  packages its newest version, and that one is at the tag of its number. -/
  Follows (c : Can) : Prop :=
    c.stopped = false ∧ ∃ l, Newest c l ∧ l.recipe = true ∧ ∃ t ∈ c.tags, t.version = l.version ∧ t.commit = l.commit
  /-- `v` is the greatest release among the new tags, or their greatest pre-release where no release is new. -/
  Greatest (c : Can) (v : Version) : Prop :=
    (∃ t, New c t ∧ t.version = v) ∧ ∀ t, New c t → (t.version.isRelease = true ∨ v.isRelease = false) →
      v.isRelease = t.version.isRelease ∧ t.version.le v = true

theorem next_cause (c : Can) : Cause c (next c) := by
  unfold next
  split
  next hs => exact hs
  next hs =>
  have hs : c.stopped = false := by simpa using hs
  split
  next hn => exact ⟨hs, newest_none hn⟩
  next l hn =>
  have hl : Newest c l := newest_some hn
  have isNew : ∀ t, t ∈ c.tags.filter (isNew l) ↔ New c t := by
    intro t
    have alone : ∀ m, Newest c m → m.version = l.version := fun m hm => Version.le_antisymm (hl.2 m hm.1) (hm.2 l hl.1)
    simp only [List.mem_filter, isNew, Bool.and_eq_true, Bool.not_eq_true', New, Fit]
    constructor
    · rintro ⟨ht, hv, hp⟩
      refine ⟨ht, ⟨fun r => by simpa [r] using hp, fun r => ⟨l, hl, by simpa [r] using hp⟩⟩, fun m hm => ?_⟩
      cases h : t.version.le m.version with
      | false => rfl
      | true => rw [Version.le_trans h (hl.2 m hm)] at hv; cases hv
    · rintro ⟨ht, ⟨hr, hp⟩, hv⟩
      refine ⟨ht, hv l hl.1, ?_⟩
      cases r : t.version.isRelease with
      | true => simpa using hr r
      | false =>
        obtain ⟨m, hm, q⟩ := hp r
        rw [alone m hm] at q
        simpa using q
  dsimp only
  split
  next hr => exact ⟨hs, l, hl, by simpa using hr⟩
  next hr =>
  have hr : l.recipe = true := by simpa using hr
  split
  next ho =>
    refine ⟨hs, l, hl, hr, rfl, fun t ht hv => ?_⟩
    simp only [List.isEmpty_iff, List.filter_eq_nil_iff, decide_eq_true_eq] at ho
    exact ho t ht hv
  next ho =>
  split
  next ha =>
    refine ⟨hs, l, hl, hr, rfl, ?_, fun t ht hv hk => ?_⟩
    · simpa [List.filter_eq_nil_iff] using ho
    · simp only [Bool.not_eq_true', List.any_eq_false, List.mem_filter, decide_eq_true_eq] at ha
      exact ha t ⟨ht, hv⟩ hk
  next ha =>
  have hf : Cause.Follows c := by
    simp only [Bool.not_eq_true', Bool.not_eq_false, List.any_eq_true, List.mem_filter, decide_eq_true_eq] at ha
    obtain ⟨t, ⟨ht, hv⟩, hk⟩ := ha
    exact ⟨hs, l, hl, hr, t, ht, hv, hk⟩
  split
  next hx =>
    refine ⟨hf, fun t ht => ?_⟩
    have := (isNew t).mpr ht
    rw [first_none hx] at this
    cases this
  next t hx =>
  obtain ⟨htm, hrel, hpre⟩ := first_some hx
  have ht := (isNew t).mp htm
  have hg : Cause.Greatest c t.version := by
    refine ⟨⟨t, ht, rfl⟩, fun u hu h => ?_⟩
    have hu := (isNew u).mpr hu
    cases r : u.version.isRelease with
    | true => exact hrel u hu r
    | false =>
      have p : t.version.isRelease = false := h.resolve_left (by simp [r])
      exact ⟨p, (hpre p u hu).2⟩
  split
  next hp => exact ⟨hf, by simpa using hp, hg⟩
  next hp =>
  have hp : t.version ∉ c.pulls := by simpa using hp
  split
  next he =>
    refine ⟨hf, hp, hg, ⟨t, ht, rfl⟩, fun u hu hv => ?_⟩
    have := List.all_eq_true.mp he u ((isNew u).mpr hu)
    simpa [hv] using this
  next he =>
    refine ⟨hf, hp, hg, ?_⟩
    have : ∃ u, New c u ∧ u.version = t.version ∧ u.commit ≠ t.commit := by
      apply Classical.byContradiction
      intro hno
      apply he
      rw [List.all_eq_true]
      intro u hu
      by_cases hv : u.version = t.version
      · by_cases hk : u.commit = t.commit
        · simp [hk]
        · exact absurd ⟨u, (isNew u).mp hu, hv, hk⟩ hno
      · simp [hv]
    obtain ⟨u, hu, hv, hk⟩ := this
    exact ⟨u, t, hu, ht, hv, rfl, hk⟩

/-- The type of the decision. -/
abbrev Chooser := Can → Next

/-- A version that is brought is that of a tag that is one to bring, newer than every version listed,
withdrawn ones too, and made from that tag's commit: a pre-release only where the newest listed is one. -/
@[lungo_spec "lungo.state"]
def BringsOnlyANewTag (d : Chooser) : Prop :=
  ∀ c v k, d c = .bring v k →
    (∃ t ∈ c.tags, t.version = v ∧ t.commit = k ∧ Fit c t) ∧ ∀ l ∈ c.listed, v.le l.version = false

/-- No tag to bring is newer than the version that is brought, but for a pre-release that is passed over for a
release, and none of its number is at another commit: an older one never takes its place. -/
@[lungo_spec "lungo.state"]
def BringsTheGreatest (d : Chooser) : Prop :=
  ∀ c v k, d c = .bring v k → ∀ t ∈ c.tags, Fit c t → (t.version.isRelease = true ∨ v.isRelease = false) →
    t.version.le v = true ∧ (t.version = v → t.commit = k)

/-- Nothing is brought after a stop, for a version that has a pull request, or
for a can whose newest version its author packages. -/
@[lungo_spec "lungo.state"]
def BringsOnlyWhereWelcome (d : Chooser) : Prop :=
  ∀ c v k, d c = .bring v k → c.stopped = false ∧ v ∉ c.pulls ∧ ∃ l, Newest c l ∧ l.recipe = true

/-- Something is brought only where the newest listed version is made from the
commit of the tag of its number: otherwise the tags may be another library's. -/
@[lungo_spec "lungo.state"]
def BringsOnlyByTheCansOwnTags (d : Chooser) : Prop :=
  ∀ c v k, d c = .bring v k → ∃ l, Newest c l ∧ ∃ t ∈ c.tags, t.version = l.version ∧ t.commit = l.commit

/-- Whatever is answered, its cause is there: no new version is passed over
without the reason that is given, and a tag that is at another commit than its
listed version is told from one that is missing. -/
@[lungo_spec "lungo.state"]
def AnswersOnlyWithCause (d : Chooser) : Prop :=
  ∀ c, Cause c (d c)

@[lungo_claim "lungo.law" subject next spec BringsOnlyANewTag]
theorem next_brings_only_a_new_tag : BringsOnlyANewTag next := by
  intro c v k h
  have := next_cause c
  rw [h] at this
  obtain ⟨_, _, _, ⟨t, ht, rfl⟩, hk⟩ := this
  exact ⟨⟨t, ht.1, rfl, hk t ht rfl, ht.2.1⟩, ht.2.2⟩

@[lungo_claim "lungo.law" subject next spec BringsTheGreatest]
theorem next_brings_the_greatest : BringsTheGreatest next := by
  intro c v k h t ht hp hr
  have := next_cause c
  rw [h] at this
  obtain ⟨_, _, ⟨_, hmax⟩, ⟨u, hu, hv⟩, hk⟩ := this
  by_cases hn : New c t
  · exact ⟨(hmax t hn hr).2, hk t hn⟩
  · have : ∃ l ∈ c.listed, t.version.le l.version = true := by
      apply Classical.byContradiction
      intro hno
      exact hn ⟨ht, hp, fun l hl => by
        cases h : t.version.le l.version with
        | false => rfl
        | true => exact absurd ⟨l, hl, h⟩ hno⟩
    obtain ⟨l, hl, hle⟩ := this
    have hul := hu.2.2 l hl
    rw [hv] at hul
    refine ⟨Version.le_trans hle (Version.le_total hul), fun e => ?_⟩
    rw [e, hul] at hle
    cases hle

@[lungo_claim "lungo.law" subject next spec BringsOnlyWhereWelcome]
theorem next_brings_only_where_welcome : BringsOnlyWhereWelcome next := by
  intro c v k h
  have := next_cause c
  rw [h] at this
  obtain ⟨⟨hs, l, hl, hr, _⟩, hp, _⟩ := this
  exact ⟨hs, hp, l, hl, hr⟩

@[lungo_claim "lungo.law" subject next spec BringsOnlyByTheCansOwnTags]
theorem next_brings_only_by_the_cans_own_tags : BringsOnlyByTheCansOwnTags next := by
  intro c v k h
  have := next_cause c
  rw [h] at this
  obtain ⟨⟨_, l, hl, _, ht⟩, _⟩ := this
  exact ⟨l, hl, ht⟩

@[lungo_claim "lungo.law" subject next spec AnswersOnlyWithCause]
theorem next_answers_only_with_cause : AnswersOnlyWithCause next := next_cause

end Rack.Recipe
