/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a can is guaranteed to hold, proved, and registered with lungo as claims. Of `given`: a can has every
file of terms that the library's folder has, every one at the repository's root whose name the folder
lacks, and every one that its rack.toml names, and no other. Of `take`: the packaging is never the author's, a build script of the
recipe's is the can's only one, a repository's root gives only files of terms that the library's folder lacks,
all that is the library's own is there, each file once, and a recipe is refused exactly where
the author packages the library himself or both have a build script.

And what is guaranteed of `next`: it brings only the greatest release that is
tagged, or the greatest pre-release where the newest listed is one and no release is new, newer than all that are listed, at the one commit of its tag;
only where the author is known to tag this can by its number, a recipe packages
its newest version, no pull request has the version and nobody said stop; and
where it brings none, the reason it gives is so.
-/
import Lungo
import RackFormal.ProjectLaws
import RackFormal.Recipe

namespace Rack.Recipe

open Rack.Project (Version)

/-! ## The laws -/

/-- The type of the decision. -/
abbrev Taker := Bool → List Name → List Name → List String → Verdict

/-- A can has the files of terms that the library's folder has, and those at the repository's root whose names the
folder lacks, those that its rack.toml names, and no other. -/
@[lungo_spec "lungo.property"]
def TermsAreGiven (g : List Name → List Name → List String → List (Name × Origin)) : Prop :=
  ∀ folder top named n o, (n, o) ∈ g folder top named ↔
    (isTerms n = true ∧ ((o = .folder ∧ n ∈ folder) ∨ (o = .top ∧ n ∈ top ∧ n ∉ folder))) ∨
      (∃ p ∈ named, n = .named p ∧ o = .repository)

/-- Where each file is named once, and the folder and the root have each name once, a can has each file of terms once. -/
@[lungo_spec "lungo.property"]
def TermsAreGivenOnce (g : List Name → List Name → List String → List (Name × Origin)) : Prop :=
  ∀ folder top named, folder.Nodup → top.Nodup → named.Nodup → ((g folder top named).map (·.1)).Nodup

/-- What a rack.toml names is all that it changes: every other file is the can's, and from the same place, as if it named none. -/
@[lungo_spec "lungo.state"]
def NamingChangesNothingElse (d : Taker) : Prop :=
  ∀ script folder top named fs, d script folder top named = .taken fs →
    ∃ plain, d script folder top [] = .taken plain ∧
      ∀ n o, (n, o) ∈ fs ↔ (n, o) ∈ plain ∨ ∃ p ∈ named, n = .named p ∧ o = .repository

/-- A can has its rack.toml from the recipe and both Bazel files from rack, and
none of the three from its author's repository. A build script that the recipe
has is the can's, and no other is; without one, a script is the author's. -/
@[lungo_spec "lungo.state"]
def PackagingIsTheRegistrys (d : Taker) : Prop :=
  ∀ script folder top named fs, d script folder top named = .taken fs → ∀ o,
    ((.manifest, o) ∈ fs ↔ o = .recipe) ∧ ((.module, o) ∈ fs ↔ o = .generated) ∧ ((.build, o) ∈ fs ↔ o = .generated) ∧
      ((.script, o) ∈ fs ↔ if script then o = .recipe else .script ∈ folder ∧ o = .folder)

/-- The repository's root gives files of terms and nothing else, and only
what it has and the library's folder has not. -/
@[lungo_spec "lungo.state"]
def RootGivesOnlyWhatIsLacking (d : Taker) : Prop :=
  ∀ script folder top named fs, d script folder top named = .taken fs →
    ∀ n, (n, .top) ∈ fs → isTerms n = true ∧ n ∉ folder ∧ n ∈ top

/-- The can has all that is the library's own, and every file of terms that the folder has, or the root where the
folder lacks it; what is said to be from the folder is there. -/
@[lungo_spec "lungo.state"]
def NothingIsLost (d : Taker) : Prop :=
  ∀ script folder top named fs, d script folder top named = .taken fs →
    (∀ n ∈ folder, own n = true ∨ isTerms n = true → (n, .folder) ∈ fs) ∧
    (∀ n ∈ top, isTerms n = true → n ∉ folder → (n, .top) ∈ fs) ∧
    (∀ n, (n, .folder) ∈ fs → n ∈ folder)

/-- No file is taken from two places. -/
@[lungo_spec "lungo.state"]
def EachFromOnePlace (d : Taker) : Prop :=
  ∀ script folder top named fs, d script folder top named = .taken fs → ∀ n a b, (n, a) ∈ fs → (n, b) ∈ fs → a = b

/-- A recipe is refused for the author's own packaging exactly when the folder
has his rack.toml, for a second build script exactly when both have one, and for nothing else: no file of terms, and
no want of one, refuses a can. -/
@[lungo_spec "lungo.state"]
def RefusedOnlyWithCause (d : Taker) : Prop :=
  ∀ script folder top named,
    (d script folder top named = .refused .packagedByAuthor ↔ .manifest ∈ folder) ∧
    (d script folder top named = .refused .scriptByAuthor ↔ .manifest ∉ folder ∧ script = true ∧ .script ∈ folder) ∧
    ((∃ fs, d script folder top named = .taken fs) ↔ .manifest ∉ folder ∧ ¬(script = true ∧ .script ∈ folder))

/-! ## Proofs -/

@[lungo_claim "lungo.law" subject given spec TermsAreGiven]
theorem given_terms_are_given : TermsAreGiven given := by
  intro folder top named n o
  simp only [given, List.mem_append, List.mem_map, List.mem_filter, Prod.mk.injEq, Bool.and_eq_true, Bool.not_eq_true',
    List.contains_eq_mem, decide_eq_false_iff_not]
  constructor
  · rintro (⟨a, ⟨ha, ht⟩, rfl, rfl⟩ | ⟨a, ⟨ha, ht, hf⟩, rfl, rfl⟩ | ⟨p, hp, rfl, rfl⟩)
    · exact .inl ⟨ht, .inl ⟨rfl, ha⟩⟩
    · exact .inl ⟨ht, .inr ⟨rfl, ha, hf⟩⟩
    · exact .inr ⟨p, hp, rfl, rfl⟩
  · rintro (⟨ht, ⟨rfl, ha⟩ | ⟨rfl, ha, hf⟩⟩ | ⟨p, hp, rfl, rfl⟩)
    · exact .inl ⟨n, ⟨ha, ht⟩, rfl, rfl⟩
    · exact .inr (.inl ⟨n, ⟨ha, ht, hf⟩, rfl, rfl⟩)
    · exact .inr (.inr ⟨p, hp, rfl, rfl⟩)

@[lungo_claim "lungo.law" subject given spec TermsAreGivenOnce]
theorem given_terms_are_given_once : TermsAreGivenOnce given := by
  intro folder top named hf ht hn
  simp only [given, List.map_append, List.map_map, Function.comp_def, List.map_id']
  refine List.nodup_append.mpr ⟨hf.filter _, List.nodup_append.mpr ⟨ht.filter _, ?_, ?_⟩, ?_⟩
  · exact List.pairwise_map.mpr (hn.imp (fun h e => h (Name.named.inj e)))
  · intro a ha b hb e
    simp only [List.mem_filter, List.mem_map, Bool.and_eq_true] at ha hb
    obtain ⟨p, _, rfl⟩ := hb
    subst e
    simp [isTerms] at ha
  · intro a ha b hb e
    simp only [List.mem_append, List.mem_filter, List.mem_map, Bool.and_eq_true, Bool.not_eq_true', List.contains_eq_mem,
      decide_eq_false_iff_not] at ha hb
    subst e
    rcases hb with hb | ⟨p, _, rfl⟩
    · exact hb.2.2 ha.1
    · simp [isTerms] at ha

/-- What a can that is taken is made of. -/
theorem take_taken {script : Bool} {folder top : List Name} {named : List String} {fs : List (Name × Origin)}
    (h : take script folder top named = .taken fs) :
    Name.manifest ∉ folder ∧
    (script = true → Name.script ∉ folder) ∧
      ∀ n o, (n, o) ∈ fs ↔ (n = .manifest ∧ o = .recipe) ∨ (n = .module ∧ o = .generated) ∨ (n = .build ∧ o = .generated) ∨
        (script = true ∧ n = .script ∧ o = .recipe) ∨
        ((isTerms n = true ∧ ((o = .folder ∧ n ∈ folder) ∨ (o = .top ∧ n ∈ top ∧ n ∉ folder))) ∨
          (∃ p ∈ named, n = .named p ∧ o = .repository)) ∨
        (own n = true ∧ n ∈ folder ∧ o = .folder) := by
  unfold take at h
  split at h
  · cases h
  next hm =>
  split at h
  · cases h
  next hs =>
  injection h with h
  subst h
  refine ⟨by simpa using hm, by simpa using hs, fun n o => ?_⟩
  simp only [List.mem_append, given_terms_are_given folder top named n o, List.mem_cons, List.not_mem_nil, or_false, List.mem_map,
    List.mem_filter, List.mem_ite_nil_right, Prod.mk.injEq]
  constructor
  · rintro ((h | h | h) | ⟨h, a, b⟩ | h | ⟨a, ⟨ha, ho⟩, rfl, rfl⟩)
    · exact .inl h
    · exact .inr (.inl h)
    · exact .inr (.inr (.inl h))
    · exact .inr (.inr (.inr (.inl ⟨h, a, b⟩)))
    · exact .inr (.inr (.inr (.inr (.inl h))))
    · exact .inr (.inr (.inr (.inr (.inr ⟨ho, ha, rfl⟩))))
  · rintro (h | h | h | ⟨h, a, b⟩ | h | ⟨ho, hn, rfl⟩)
    · exact .inl (.inl h)
    · exact .inl (.inr (.inl h))
    · exact .inl (.inr (.inr h))
    · exact .inr (.inl ⟨h, a, b⟩)
    · exact .inr (.inr (.inl h))
    · exact .inr (.inr (.inr ⟨n, ⟨hn, ho⟩, rfl, rfl⟩))

@[lungo_claim "lungo.law" subject take spec PackagingIsTheRegistrys]
theorem take_packaging_is_the_registrys : PackagingIsTheRegistrys take := by
  intro script folder top named fs h o
  obtain ⟨_, hs, hm⟩ := take_taken h
  cases script <;> simp_all [own, isTerms]

@[lungo_claim "lungo.law" subject take spec RootGivesOnlyWhatIsLacking]
theorem take_root_gives_only_what_is_lacking : RootGivesOnlyWhatIsLacking take := by
  intro script folder top named fs h n hn
  obtain ⟨_, _, hm⟩ := take_taken h
  have := (hm n .top).mp hn
  simp_all

@[lungo_claim "lungo.law" subject take spec NothingIsLost]
theorem take_nothing_is_lost : NothingIsLost take := by
  intro script folder top named fs h
  obtain ⟨_, _, hm⟩ := take_taken h
  refine ⟨fun n hn hk => ?_, fun n hn ht hf => ?_, fun n hn => ?_⟩
  · rcases hk with hk | hk <;> simp [hm, hk, hn]
  · simp [hm, ht, hn, hf]
  · have := (hm n .folder).mp hn
    simp at this
    rcases this with h | h
    · exact h.2
    · exact h.2

@[lungo_claim "lungo.law" subject take spec EachFromOnePlace]
theorem take_each_from_one_place : EachFromOnePlace take := by
  intro script folder top named fs h n a b ha hb
  obtain ⟨_, hs, hm⟩ := take_taken h
  have ha := (hm n a).mp ha
  have hb := (hm n b).mp hb
  cases script <;> cases n <;> simp_all [own, isTerms] <;> grind

@[lungo_claim "lungo.law" subject take spec NamingChangesNothingElse]
theorem take_naming_changes_nothing_else : NamingChangesNothingElse take := by
  intro script folder top named fs h
  obtain ⟨_, _, hm⟩ := take_taken h
  have hp : ∃ plain, take script folder top [] = .taken plain := by
    unfold take at h ⊢
    split at h
    · cases h
    next a =>
    split at h
    · cases h
    next b => exact ⟨_, by rw [ite_eq_right a, ite_eq_right b]⟩
  obtain ⟨plain, hp⟩ := hp
  obtain ⟨_, _, hq⟩ := take_taken hp
  refine ⟨plain, hp, fun n o => ?_⟩
  rw [hm, hq]
  simp only [List.not_mem_nil, false_and, exists_false, or_false]
  grind

@[lungo_claim "lungo.law" subject take spec RefusedOnlyWithCause]
theorem take_refused_only_with_cause : RefusedOnlyWithCause take := by
  intro script folder top named
  unfold take
  split
  next hm => simp at hm; simp [hm]
  next hm =>
    simp at hm
    split
    next hs => simp at hs; simp [hm, hs]
    next hs =>
      have hs : ¬(script = true ∧ Name.script ∈ folder) := by simpa using hs
      exact ⟨by simp [hm], ⟨by simp, fun h => absurd h.2 hs⟩, ⟨fun _ => ⟨hm, hs⟩, fun _ => ⟨_, rfl⟩⟩⟩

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
