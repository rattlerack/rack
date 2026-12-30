/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a recipe's can is guaranteed to hold, proved, and registered with lungo as
claims about `take`: the packaging is never the author's, a build script of the
recipe's is the can's only one, a repository's root
gives only a LICENSE or NOTICE that the library's folder lacks, all that is the
library's own is there, each file once, and a recipe is refused exactly where
the author packages the library himself, both have a build script, or no licence
is found.

And what is guaranteed of `next`: it brings only the greatest stable version
that is tagged, newer than all that are listed, at the one commit of its tag;
only where the author is known to tag this can by its number, a recipe packages
its newest version, no pull request has the version and nobody said stop; and
where it brings none, the reason it gives is so.
-/
import Lungo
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
theorem take_taken {script : Bool} {folder top : List Name} {fs : List (Name × Origin)} (h : take script folder top = .taken fs) :
    Name.manifest ∉ folder ∧ (script = true → Name.script ∉ folder) ∧ ∃ l, pick folder top .license = some l ∧
      ∀ n o, (n, o) ∈ fs ↔ (n = .manifest ∧ o = .recipe) ∨ (n = .module ∧ o = .generated) ∨ (n = .build ∧ o = .generated) ∨
        (n = .license ∧ o = l) ∨ (script = true ∧ n = .script ∧ o = .recipe) ∨ (n = .notice ∧ pick folder top .notice = some o) ∨
        (own n = true ∧ n ∈ folder ∧ o = .folder) := by
  unfold take at h
  split at h
  · cases h
  next hm =>
  split at h
  · cases h
  next hs =>
  split at h
  · cases h
  next l hl =>
  injection h with h
  subst h
  refine ⟨by simpa using hm, by simpa using hs, l, hl, fun n o => ?_⟩
  simp only [List.mem_append, List.mem_cons, List.not_mem_nil, or_false, List.mem_map, List.mem_filter, Option.mem_toList,
    List.mem_ite_nil_right, Prod.mk.injEq]
  constructor
  · rintro ((h | h | h | h) | ⟨h, a, b⟩ | ⟨a, ha, rfl, rfl⟩ | ⟨a, ⟨ha, ho⟩, rfl, rfl⟩)
    · exact Or.inl h
    · exact Or.inr (Or.inl h)
    · exact Or.inr (Or.inr (Or.inl h))
    · exact Or.inr (Or.inr (Or.inr (Or.inl h)))
    · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨h, a, b⟩))))
    · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, ha⟩)))))
    · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr (Or.inr ⟨ho, ha, rfl⟩)))))
  · rintro (h | h | h | h | ⟨h, a, b⟩ | ⟨rfl, h⟩ | ⟨ho, hn, rfl⟩)
    · exact Or.inl (Or.inl h)
    · exact Or.inl (Or.inr (Or.inl h))
    · exact Or.inl (Or.inr (Or.inr (Or.inl h)))
    · exact Or.inl (Or.inr (Or.inr (Or.inr h)))
    · exact Or.inr (Or.inl ⟨h, a, b⟩)
    · exact Or.inr (Or.inr (Or.inl ⟨o, h, rfl, rfl⟩))
    · exact Or.inr (Or.inr (Or.inr ⟨n, ⟨hn, ho⟩, rfl, rfl⟩))

/-! ## The laws -/

/-- The type of the decision. -/
abbrev Taker := Bool → List Name → List Name → Verdict

/-- A can has its rack.toml from the recipe and both Bazel files from rack, and
none of the three from its author's repository. A build script that the recipe
has is the can's, and no other is; without one, a script is the author's. -/
@[lungo_spec "lungo.state"]
def PackagingIsTheRegistrys (d : Taker) : Prop :=
  ∀ script folder top fs, d script folder top = .taken fs → ∀ o,
    ((.manifest, o) ∈ fs ↔ o = .recipe) ∧ ((.module, o) ∈ fs ↔ o = .generated) ∧ ((.build, o) ∈ fs ↔ o = .generated) ∧
    ((.script, o) ∈ fs ↔ if script then o = .recipe else .script ∈ folder ∧ o = .folder)

/-- The repository's root gives a LICENSE or a NOTICE and nothing else, and only
one that it has and the library's folder has not. -/
@[lungo_spec "lungo.state"]
def RootGivesOnlyWhatIsLacking (d : Taker) : Prop :=
  ∀ script folder top fs, d script folder top = .taken fs → ∀ n, (n, .top) ∈ fs →
    (n = .license ∨ n = .notice) ∧ n ∉ folder ∧ n ∈ top

/-- The can has all that is the library's own, and the LICENSE and NOTICE that
the folder or the root has; what is said to be from the folder is there. -/
@[lungo_spec "lungo.state"]
def NothingIsLost (d : Taker) : Prop :=
  ∀ script folder top fs, d script folder top = .taken fs →
    (∀ n ∈ folder, own n = true ∨ n = .license ∨ n = .notice → (n, .folder) ∈ fs) ∧
    (∀ n ∈ top, n ∉ folder → n = .license ∨ n = .notice → (n, .top) ∈ fs) ∧
    (∀ n, (n, .folder) ∈ fs → n ∈ folder) ∧
    (∃ o, (.license, o) ∈ fs)

/-- No file is taken from two places. -/
@[lungo_spec "lungo.state"]
def EachFromOnePlace (d : Taker) : Prop :=
  ∀ script folder top fs, d script folder top = .taken fs → ∀ n a b, (n, a) ∈ fs → (n, b) ∈ fs → a = b

/-- A recipe is refused for the author's own packaging exactly when the folder
has his rack.toml, for a second build script exactly when both have one, and for
want of a licence exactly when neither place has one. -/
@[lungo_spec "lungo.state"]
def RefusedOnlyWithCause (d : Taker) : Prop :=
  ∀ script folder top,
    (d script folder top = .refused .packagedByAuthor ↔ .manifest ∈ folder) ∧
    (d script folder top = .refused .scriptByAuthor ↔ .manifest ∉ folder ∧ script = true ∧ .script ∈ folder) ∧
    (d script folder top = .refused .noLicense ↔
      .manifest ∉ folder ∧ ¬(script = true ∧ .script ∈ folder) ∧ .license ∉ folder ∧ .license ∉ top)

@[lungo_claim "lungo.law" subject take spec PackagingIsTheRegistrys]
theorem take_packaging_is_the_registrys : PackagingIsTheRegistrys take := by
  intro script folder top fs h o
  obtain ⟨_, hs, l, _, hm⟩ := take_taken h
  cases script <;> simp_all [own]

@[lungo_claim "lungo.law" subject take spec RootGivesOnlyWhatIsLacking]
theorem take_root_gives_only_what_is_lacking : RootGivesOnlyWhatIsLacking take := by
  intro script folder top fs h n hn
  obtain ⟨_, _, l, hl, hm⟩ := take_taken h
  rcases (hm n .top).mp hn with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩ | ⟨rfl, rfl⟩ | ⟨_, _, e⟩ | ⟨rfl, hp⟩ | ⟨_, _, e⟩
  · cases e
  · cases e
  · cases e
  · rcases pick_some hl with ⟨e, _⟩ | ⟨_, a, b⟩
    · cases e
    · exact ⟨Or.inl rfl, a, b⟩
  · cases e
  · rcases pick_some hp with ⟨e, _⟩ | ⟨_, a, b⟩
    · cases e
    · exact ⟨Or.inr rfl, a, b⟩
  · cases e

@[lungo_claim "lungo.law" subject take spec NothingIsLost]
theorem take_nothing_is_lost : NothingIsLost take := by
  intro script folder top fs h
  obtain ⟨_, _, l, hl, hm⟩ := take_taken h
  refine ⟨fun n hn hk => ?_, fun n ht hf hk => ?_, fun n hn => ?_, l, by simp [hm]⟩
  · rcases hk with hk | rfl | rfl
    · simp [hm, hk, hn]
    · have : l = .folder := by simp [pick, hn] at hl; exact hl.symm
      simp [hm, this]
    · simp [hm, pick, hn]
  · rcases hk with rfl | rfl
    · have : l = .top := by simp [pick, hf, ht] at hl; exact hl.symm
      simp [hm, this]
    · simp [hm, pick, hf, ht]
  · rcases (hm n .folder).mp hn with ⟨_, e⟩ | ⟨_, e⟩ | ⟨_, e⟩ | ⟨rfl, rfl⟩ | ⟨_, _, e⟩ | ⟨rfl, hp⟩ | ⟨_, hf, _⟩
    · cases e
    · cases e
    · cases e
    · rcases pick_some hl with ⟨_, a⟩ | ⟨e, _⟩
      · exact a
      · cases e
    · cases e
    · rcases pick_some hp with ⟨_, a⟩ | ⟨e, _⟩
      · exact a
      · cases e
    · exact hf

@[lungo_claim "lungo.law" subject take spec EachFromOnePlace]
theorem take_each_from_one_place : EachFromOnePlace take := by
  intro script folder top fs h n a b ha hb
  obtain ⟨_, hs, l, _, hm⟩ := take_taken h
  have ha := (hm n a).mp ha
  have hb := (hm n b).mp hb
  cases n <;> simp_all [own]
  rcases ha with ⟨x, rfl⟩ | ⟨x, rfl⟩ <;> rcases hb with ⟨y, rfl⟩ | ⟨y, rfl⟩ <;> first | rfl | (exact absurd ‹Name.script ∈ folder› (hs ‹_›))

@[lungo_claim "lungo.law" subject take spec RefusedOnlyWithCause]
theorem take_refused_only_with_cause : RefusedOnlyWithCause take := by
  intro script folder top
  unfold take
  split
  next hm => simp at hm; simp [hm]
  next hm =>
    simp at hm
    split
    next hs => simp at hs; simp [hm, hs]
    next hs =>
      simp only [Bool.and_eq_true, List.contains_eq_mem, decide_eq_true_eq] at hs
      split
      next hl => have := pick_none.mp hl; simp [hm, hs, this]
      next l hl =>
        have : ¬(Name.license ∉ folder ∧ Name.license ∉ top) := fun e => by
          rw [pick_none.mpr e] at hl; cases hl
        refine ⟨by simp [hm], ?_, ?_⟩
        · constructor
          · intro e; cases e
          · intro e; exact absurd e.2 hs
        · constructor
          · intro e; cases e
          · intro e; exact absurd e.2.2 this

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

/-- `l` is a listed version with the greatest number. -/
def Newest (c : Can) (l : Listed) : Prop :=
  l ∈ c.listed ∧ ∀ m ∈ c.listed, m.version.le l.version = true

/-- `t` is a stable tag that is newer than all that is listed. -/
def New (c : Can) (t : Tag) : Prop :=
  t ∈ c.tags ∧ t.pre = false ∧ ∀ l ∈ c.listed, t.version.le l.version = false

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
  /-- `v` is the greatest number among the new tags. -/
  Greatest (c : Can) (v : Version) : Prop :=
    (∃ t, New c t ∧ t.version = v) ∧ ∀ t, New c t → t.version.le v = true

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
  have isNew : ∀ t, t ∈ c.tags.filter (fun t => !t.pre && !t.version.le l.version) ↔ New c t := by
    intro t
    simp only [List.mem_filter, Bool.and_eq_true, Bool.not_eq_true', New]
    constructor
    · rintro ⟨ht, hp, hv⟩
      refine ⟨ht, hp, fun m hm => ?_⟩
      cases h : t.version.le m.version with
      | false => rfl
      | true => rw [Version.le_trans h (hl.2 m hm)] at hv; cases hv
    · rintro ⟨ht, hp, hv⟩
      exact ⟨ht, hp, hv l hl.1⟩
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
    rw [latest_none hx] at this
    cases this
  next t hx =>
  obtain ⟨htm, hmax⟩ := latest_some hx
  have ht := (isNew t).mp htm
  have hg : Cause.Greatest c t.version := ⟨⟨t, ht, rfl⟩, fun u hu => hmax u ((isNew u).mpr hu)⟩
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

/-- A version that is brought is a stable tag's, newer than every version listed,
withdrawn ones too, and made from that tag's commit. -/
@[lungo_spec "lungo.state"]
def BringsOnlyANewStableTag (d : Chooser) : Prop :=
  ∀ c v k, d c = .bring v k →
    (∃ t ∈ c.tags, t.version = v ∧ t.commit = k ∧ t.pre = false) ∧ ∀ l ∈ c.listed, v.le l.version = false

/-- No stable tag is newer than the version that is brought, and none of its
number is at another commit: an older one never takes its place. -/
@[lungo_spec "lungo.state"]
def BringsTheGreatest (d : Chooser) : Prop :=
  ∀ c v k, d c = .bring v k → ∀ t ∈ c.tags, t.pre = false → t.version.le v = true ∧ (t.version = v → t.commit = k)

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

@[lungo_claim "lungo.law" subject next spec BringsOnlyANewStableTag]
theorem next_brings_only_a_new_stable_tag : BringsOnlyANewStableTag next := by
  intro c v k h
  have := next_cause c
  rw [h] at this
  obtain ⟨_, _, _, ⟨t, ht, rfl⟩, hk⟩ := this
  exact ⟨⟨t, ht.1, rfl, hk t ht rfl, ht.2.1⟩, ht.2.2⟩

@[lungo_claim "lungo.law" subject next spec BringsTheGreatest]
theorem next_brings_the_greatest : BringsTheGreatest next := by
  intro c v k h t ht hp
  have := next_cause c
  rw [h] at this
  obtain ⟨_, _, ⟨_, hmax⟩, ⟨u, hu, hv⟩, hk⟩ := this
  by_cases hn : New c t
  · exact ⟨hmax t hn, hk t hn⟩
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
