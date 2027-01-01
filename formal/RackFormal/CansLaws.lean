/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What is guaranteed of the list of cans beside the catalog, proved, and registered with lungo as claims
about `namesTerms`, `split`, `decide` and `whole`: a rack that reads the catalog alone finds all that is asked for by what
the catalog lists, under licences and with files of terms that it takes, and resolves it as a rack that reads
both; each release has one place, for good; and a list that a client takes is its catalog's, names nothing
that the catalog does, and takes nothing back.
-/
import Lungo
import RackFormal.Cans
import RackFormal.CatalogLaws
import RackFormal.DependenciesLaws
import RackFormal.ProjectLaws

namespace Rack.Cans

open Rack.Catalog (Snapshot CanRec canBreak)
open Rack.Dependencies (Crate Reached release forCans asks reads)
open Rack.Project (Request Version)

/-! ## The place of a release -/

/-- The crates of some releases, as a resolution reads them. -/
def crates (rs : List Release) : List Crate := rs.map (·.crate)

/-- Whether some releases have the one that a request names. -/
def Has (rs : List Release) (q : Request) : Prop := (release (crates rs) q).isSome = true

/-- What the crates at hand ask for themselves and for their tests, but for one another. -/
def Asked (own : List Crate) : List Request := forCans own (own.flatMap (asks .folder))

/-- No version of a can is published twice. -/
def Once (rs : List Release) : Prop :=
  (crates rs).Pairwise (fun a b => ¬(a.name = b.name ∧ a.version = b.version))

theorem release_append {a b : List Crate} {q : Request} :
    release (a ++ b) q = (release a q).or (release b q) := by
  simp [release, List.find?_append]

theorem has_append {a b : List Release} {q : Request} (h : Has a q) : Has (a ++ b) q := by
  unfold Has crates at *
  rw [List.map_append, release_append]
  cases hr : release (a.map (·.crate)) q with
  | none => simp [hr] at h
  | some c => simp

theorem early_iff {cs : List Release} {r : Release} :
    early cs r = true ↔ (Licences.isFirst r.licence = true ∧ namesTerms r.licence r.terms = false ∧ r.readable = true) ∧ ∀ d ∈ Dependencies.always r.crate, Has cs d := by
  simp [early, asks, Dependencies.withTests, Has, crates, and_assoc]

/-- What holds of the catalog's part, however far the releases are placed. -/
def Sound (p : Places) : Prop :=
  ∀ r ∈ p.catalog, (Licences.isFirst r.licence = true ∧ namesTerms r.licence r.terms = false ∧ r.readable = true) ∧ ∀ d ∈ Dependencies.always r.crate, Has p.catalog d

theorem place_sound {p : Places} {r : Release} (h : Sound p) : Sound (place p r) := by
  unfold place
  split
  next he =>
    have he := early_iff.mp he
    intro x hx
    rcases List.mem_append.mp hx with hx | hx
    · exact ⟨(h x hx).1, fun d hd => has_append ((h x hx).2 d hd)⟩
    · have : x = r := by simpa using hx
      subst this
      exact ⟨he.1, fun d hd => has_append (he.2 d hd)⟩
  next => exact h

theorem foldl_sound : ∀ (rs : List Release) (p : Places), Sound p → Sound (rs.foldl place p)
  | [], _, h => h
  | _ :: rs, _, h => foldl_sound rs _ (place_sound h)

theorem split_sound (rs : List Release) : Sound (split rs) :=
  foldl_sound rs _ (fun _ h => by cases h)

theorem foldl_grows : ∀ (rs : List Release) (p : Places),
    ∃ x y, (rs.foldl place p).catalog = p.catalog ++ x ∧ (rs.foldl place p).beside = p.beside ++ y
  | [], p => ⟨[], [], by simp, by simp⟩
  | r :: rs, p => by
    obtain ⟨x, y, hx, hy⟩ := foldl_grows rs (place p r)
    simp only [List.foldl_cons, hx, hy]
    unfold place
    split
    · exact ⟨r :: x, y, by simp, rfl⟩
    · exact ⟨x, _ :: y, rfl, by simp only [List.append_assoc, List.singleton_append]; rfl⟩

theorem foldl_perm : ∀ (rs : List Release) (p : Places),
    ((rs.foldl place p).catalog ++ (rs.foldl place p).beside.map (·.1)).Perm (p.catalog ++ p.beside.map (·.1) ++ rs)
  | [], p => by simp
  | r :: rs, p => by
    refine (foldl_perm rs (place p r)).trans ?_
    unfold place
    split
    · simp only [List.append_assoc]
      refine List.Perm.append_left _ ?_
      simp only [List.singleton_append]
      exact (List.perm_middle (a := r) (l₁ := p.beside.map (·.1)) (l₂ := rs)).symm
    · simp

/-! ## The laws of the place -/

/-- The type of the decision. -/
abbrev Splitter := List Release → Places

/-- Every release is in the catalog or beside it, and in one of the two alone. -/
@[lungo_spec "lungo.property"]
def EachHasOnePlace (f : Splitter) : Prop :=
  ∀ rs, ((f rs).catalog ++ (f rs).beside.map (·.1)).Perm rs

/-- A release stays where it is, whatever is published after it: nothing leaves the catalog or the list, which
every client would refuse, and what is new comes after what was there. -/
@[lungo_spec "lungo.state"]
def StaysInPlace (f : Splitter) : Prop :=
  ∀ rs more, ∃ x y, (f (rs ++ more)).catalog = (f rs).catalog ++ x ∧ (f (rs ++ more)).beside = (f rs).beside ++ y

/-- A release whose record does not name the kind `terms` has no file that a rack which knows the list would refuse, and
under one of the first licences by itself none that a rack from before the list would. -/
@[lungo_spec "lungo.property"]
def TermsAreTold (f : Licences.Expr → List TermsFile → Bool) : Prop :=
  ∀ e files, f e files = false ↔ ∀ x ∈ files, x ≠ .later ∧ (x = .withTheList → Licences.isFirst e = false)

/-- The files of every can that the catalog lists are ones that a rack from before the list takes: its
licence is one that such a rack knows, and it has LICENSE and NOTICE alone of the files of terms. -/
@[lungo_spec "lungo.property"]
def OldRacksTakeTheFiles (f : Splitter) : Prop :=
  ∀ rs, ∀ r ∈ (f rs).catalog, Licences.isFirst r.licence = true ∧ ∀ x ∈ r.terms, x = .always

/-- A rack from before the list reads every version that the catalog names: one that it could not would make it
refuse the whole catalog. -/
@[lungo_spec "lungo.property"]
def OldRacksReadTheVersions (f : Splitter) : Prop :=
  ∀ rs, ∀ r ∈ (f rs).catalog, r.readable = true

/-- A rack that reads the catalog alone finds every release that a resolution comes to, when the catalog has
those that the project itself asks for. Whatever such a rack can pick, it can resolve. -/
@[lungo_spec "lungo.property"]
def OldRacksResolve (f : Splitter) : Prop :=
  ∀ rs own, (∀ q ∈ Asked own, Has (f rs).catalog q) →
    ∀ q ∈ reads (crates (f rs).catalog) own, Has (f rs).catalog q

/-- And it comes to the same releases as a rack that reads the list too, so both lock the same. -/
@[lungo_spec "lungo.property"]
def OldAndNewAgree (f : Splitter) : Prop :=
  ∀ rs own, Once rs → (∀ q ∈ Asked own, Has (f rs).catalog q) →
    ∀ q, (q ∈ reads (crates (f rs).catalog) own ↔ q ∈ reads (crates rs) own) ∧
      (q ∈ reads (crates rs) own → release (crates (f rs).catalog) q = release (crates rs) q)

/-- No release is kept from older racks without need: one whose versions they read, under a licence that they know and with files of terms that they take, whose dependencies
the catalog has, is in the catalog. -/
@[lungo_spec "lungo.property"]
def NoneIsKeptBack (f : Splitter) : Prop :=
  ∀ rs r, Licences.isFirst r.licence = true → (∀ x ∈ r.terms, x = .always) → r.readable = true → (∀ d ∈ Dependencies.always r.crate, Has (f rs).catalog d) →
    r ∈ (f (rs ++ [r])).catalog

/-- A release that comes into the list needs a rack no older than what it itself has needs, nor than any release of the
list that it asks for: a rack that can use it can use those too. -/
@[lungo_spec "lungo.property"]
def NeedsWhatItUses (f : Splitter) : Prop :=
  ∀ rs r, (f (rs ++ [r])).beside = (f rs).beside ∨
    ∃ v, (f (rs ++ [r])).beside = (f rs).beside ++ [(r, v)] ∧ r.needs.le v = true ∧
      ∀ d ∈ Dependencies.always r.crate, ∀ x, besideOf (f rs).beside d = some x → x.2.le v = true

theorem needsOf_le {beside : List (Release × Version)} {v : Version} : ∀ {ds : List Request}, v.le (needsOf beside v ds) = true ∧
    ∀ d ∈ ds, ∀ x, besideOf beside d = some x → x.2.le (needsOf beside v ds) = true
  | [] => ⟨Version.le_refl _, fun d hd => by cases hd⟩
  | d :: rest => by
    obtain ⟨hv, hr⟩ := needsOf_le (beside := beside) (v := v) (ds := rest)
    unfold needsOf
    cases hb : besideOf beside d with
    | none =>
      refine ⟨hv, fun e he x hx => ?_⟩
      rcases List.mem_cons.mp he with rfl | he
      · rw [hb] at hx; cases hx
      · exact hr e he x hx
    | some y =>
      refine ⟨Version.le_trans hv (Version.le_max_right _ _), fun e he x hx => ?_⟩
      rcases List.mem_cons.mp he with rfl | he
      · rw [hb] at hx; injection hx with hx; subst hx; exact Version.le_max_left _ _
      · exact Version.le_trans (hr e he x hx) (Version.le_max_right _ _)

@[lungo_claim "lungo.law" subject split spec NeedsWhatItUses]
theorem split_needs_what_it_uses : NeedsWhatItUses split := by
  intro rs r
  have : split (rs ++ [r]) = place (split rs) r := by simp [split, List.foldl_append]
  rw [this]
  unfold place
  split
  · exact .inl rfl
  · refine .inr ⟨_, rfl, needsOf_le.1, fun d hd => needsOf_le.2 d ?_⟩
    simpa [asks, Dependencies.withTests] using hd

theorem split_perm (rs : List Release) : ((split rs).catalog ++ (split rs).beside.map (·.1)).Perm rs := by
  simpa [split] using foldl_perm rs ⟨[], []⟩

@[lungo_claim "lungo.law" subject split spec EachHasOnePlace]
theorem split_each_has_one_place : EachHasOnePlace split := split_perm

@[lungo_claim "lungo.law" subject split spec StaysInPlace]
theorem split_stays_in_place : StaysInPlace split := by
  intro rs more
  unfold split
  rw [List.foldl_append]
  exact foldl_grows more _

@[lungo_claim "lungo.law" subject namesTerms spec TermsAreTold]
theorem namesTerms_terms_are_told : TermsAreTold namesTerms := by
  intro e files
  simp only [namesTerms, List.any_eq_false]
  constructor
  · intro h x hx
    have := h x hx
    cases x <;> simp_all
  · intro h x hx
    have := h x hx
    cases x <;> simp_all

@[lungo_claim "lungo.law" subject split spec OldRacksTakeTheFiles]
theorem split_old_racks_take_the_files : OldRacksTakeTheFiles split := by
  intro rs r hr
  obtain ⟨hf, ht, _⟩ := (split_sound rs r hr).1
  refine ⟨hf, fun x hx => ?_⟩
  have := (namesTerms_terms_are_told r.licence r.terms).mp ht x hx
  cases x with
  | always => rfl
  | withTheList => simp [hf] at this
  | later => simp at this

@[lungo_claim "lungo.law" subject split spec OldRacksReadTheVersions]
theorem split_old_racks_read_the_versions : OldRacksReadTheVersions split :=
  fun rs r hr => (split_sound rs r hr).1.2.2

theorem reached_has {cs : List Release} {own : List Crate}
    (hs : ∀ r ∈ cs, ∀ d ∈ Dependencies.always r.crate, Has cs d) (ha : ∀ q ∈ Asked own, Has cs q) {q : Request}
    (h : Reached (crates cs) own q) : Has cs q := by
  induction h with
  | asked hc hr ho =>
    refine ha _ (Dependencies.mem_forCans.mpr ⟨List.mem_flatMap.mpr ⟨_, hc, ?_⟩, ho⟩)
    simpa [asks, Dependencies.withTests] using hr
  | used _ hc hd _ _ =>
    obtain ⟨r, hr, rfl⟩ := List.mem_map.mp (List.mem_of_find?_eq_some hc)
    exact hs r hr _ hd

@[lungo_claim "lungo.law" subject split spec OldRacksResolve]
theorem split_old_racks_resolve : OldRacksResolve split := by
  intro rs own ha q hq
  exact reached_has (fun r hr => (split_sound rs r hr).2) ha (Dependencies.mem_reads.mp hq)

/-- In releases that are each there once, a request names one of them. -/
theorem release_unique {rs : List Release} (h : Once rs) {q : Request} {c : Crate} (hc : c ∈ crates rs)
    (hn : c.name = q.name) (hv : c.version = q.version) : release (crates rs) q = some c := by
  unfold Once at h
  generalize crates rs = l at *
  unfold release
  induction l with
  | nil => cases hc
  | cons a l ih =>
    rw [List.pairwise_cons] at h
    by_cases ha : a.name = q.name ∧ a.version = q.version
    · rcases List.mem_cons.mp hc with rfl | hm
      · simp [ha.1, ha.2]
      · exact absurd ⟨ha.1.trans hn.symm, ha.2.trans hv.symm⟩ (h.1 c hm)
    · rcases List.mem_cons.mp hc with rfl | hm
      · exact absurd ⟨hn, hv⟩ ha
      · rw [List.find?_cons_of_neg (by simpa using ha)]
        exact ih h.2 hm

theorem release_named {cs : List Crate} {q : Request} {c : Crate} (h : release cs q = some c) :
    c ∈ cs ∧ c.name = q.name ∧ c.version = q.version :=
  ⟨List.mem_of_find?_eq_some h, by simpa using List.find?_some h⟩

/-- What the catalog's part has of a release is what all the releases have of it. -/
theorem release_same {rs : List Release} (ho : Once rs) {q : Request} (h : Has (split rs).catalog q) :
    release (crates (split rs).catalog) q = release (crates rs) q := by
  unfold Has at h
  cases hc : release (crates (split rs).catalog) q with
  | none => simp [hc] at h
  | some c =>
    obtain ⟨hm, hn, hv⟩ := release_named hc
    obtain ⟨r, hr, rfl⟩ := List.mem_map.mp hm
    have : r ∈ rs := (split_perm rs).mem_iff.mp (List.mem_append_left _ hr)
    exact (release_unique ho (List.mem_map_of_mem this) hn hv).symm

@[lungo_claim "lungo.law" subject split spec OldAndNewAgree]
theorem split_old_and_new_agree : OldAndNewAgree split := by
  intro rs own ho ha q
  have hs : ∀ r ∈ (split rs).catalog, ∀ d ∈ Dependencies.always r.crate, Has (split rs).catalog d := fun r hr => (split_sound rs r hr).2
  have down : ∀ {q}, Reached (crates (split rs).catalog) own q → Reached (crates rs) own q := by
    intro q h
    induction h with
    | asked hc hr hn => exact .asked hc hr hn
    | used hq hc hd hn ih => exact .used ih (release_same ho (reached_has hs ha hq) ▸ hc) hd hn
  have up : ∀ {q}, Reached (crates rs) own q → Reached (crates (split rs).catalog) own q := by
    intro q h
    induction h with
    | asked hc hr hn => exact .asked hc hr hn
    | used _ hc hd hn ih => exact .used ih ((release_same ho (reached_has hs ha ih)).symm ▸ hc) hd hn
  rw [Dependencies.mem_reads, Dependencies.mem_reads]
  exact ⟨⟨down, up⟩, fun h => release_same ho (reached_has hs ha (up h))⟩

@[lungo_claim "lungo.law" subject split spec NoneIsKeptBack]
theorem split_none_is_kept_back : NoneIsKeptBack split := by
  intro rs r hf ht hp hd
  have ht : namesTerms r.licence r.terms = false :=
    (namesTerms_terms_are_told r.licence r.terms).mpr fun x hx => by simp [ht x hx]
  have he : early (split rs).catalog r = true := early_iff.mpr ⟨⟨hf, ht, hp⟩, hd⟩
  have : split (rs ++ [r]) = place (split rs) r := by simp [split, List.foldl_append]
  rw [this]
  simp [place, he]

/-! ## What a rack reads of a list -/

/-- The type of the reading. -/
abbrev Reader := Version → List Entry → Option (List CanRec)

/-- What a record holds that needs a later rack is nothing to this one: whatever is there, it reads the same of the
list. -/
@[lungo_spec "lungo.property"]
def PassesWhatIsLater (f : Reader) : Prop :=
  ∀ own es, f own es = f own (es.map (fun e => if e.need.later own then { e with can := none } else e))

/-- It reads each record that it can use, and nothing else. -/
@[lungo_spec "lungo.property"]
def ReadsWhatItCanUse (f : Reader) : Prop :=
  ∀ own es cs, f own es = some cs →
    (∀ c ∈ cs, ∃ e ∈ es, e.need.later own = false ∧ e.can = some c) ∧
    (∀ e ∈ es, e.need.later own = false → ∃ c ∈ cs, e.can = some c)

@[lungo_claim "lungo.law" subject read spec PassesWhatIsLater]
theorem read_passes_what_is_later : PassesWhatIsLater read := by
  intro own es
  induction es with
  | nil => rfl
  | cons e rest ih =>
    simp only [List.map_cons, read]
    cases h : e.need.later own with
    | true => simpa [h] using ih
    | false => simp only [Bool.false_eq_true, ite_false, h, ← ih]

@[lungo_claim "lungo.law" subject read spec ReadsWhatItCanUse]
theorem read_reads_what_it_can_use : ReadsWhatItCanUse read := by
  intro own es
  induction es with
  | nil => intro cs h; injection h with h; subst h; simp
  | cons e rest ih =>
    intro cs h
    unfold read at h
    cases hl : e.need.later own with
    | true =>
      rw [hl] at h
      obtain ⟨a, b⟩ := ih cs (by simpa using h)
      refine ⟨fun c hc => ?_, fun x hx hn => ?_⟩
      · obtain ⟨x, hx, k⟩ := a c hc; exact ⟨x, List.mem_cons_of_mem _ hx, k⟩
      · rcases List.mem_cons.mp hx with rfl | hx
        · rw [hl] at hn; cases hn
        · exact b x hx hn
    | false =>
      rw [hl] at h
      simp only [Bool.false_eq_true, ite_false] at h
      split at h
      next c cs' hc hr =>
        injection h with h; subst h
        obtain ⟨a, b⟩ := ih cs' hr
        refine ⟨fun d hd => ?_, fun x hx hn => ?_⟩
        · rcases List.mem_cons.mp hd with rfl | hd
          · exact ⟨e, List.mem_cons_self .., hl, hc⟩
          · obtain ⟨x, hx, k⟩ := a d hd; exact ⟨x, List.mem_cons_of_mem _ hx, k⟩
        · rcases List.mem_cons.mp hx with rfl | hx
          · exact ⟨c, List.mem_cons_self .., hc⟩
          · obtain ⟨d, hd, k⟩ := b x hx hn; exact ⟨d, List.mem_cons_of_mem _ hd, k⟩
      next => cases h

/-! ## Whether a client takes a list -/

/-- What `decide` asks of a list beside its catalog, whatever was taken before. -/
def Beside (s : Snapshot) (owners : List (String × String)) (files : List Platforms.File) (c : Candidate) : Prop :=
  (c.listing.sequence = s.sequence ∧ c.listing.catalogHash = s.payloadHash) ∧
  (c.reviewOptional || c.listing.cans.all (·.reviewed)) = true ∧
  c.listing.needs.any (fun n => s.cans.any n.takes) = false ∧
  agree c.listing.owners owners = true ∧
  c.listing.cans.all (fun r => r.supported.all (fun id => s.toolchains.any (fun t => t.id == id))) = true ∧
  c.listing.proofs.all (proofListed c.listing.cans files) = true

/-- What `decide` asks of a list against the newest one taken before. -/
def After : Option Listing → Candidate → Prop
  | none, _ => True
  | some t, c =>
    (c.listing.sequence = t.sequence ∧ c.listing.payloadHash = t.payloadHash) ∨
    (t.sequence < c.listing.sequence ∧
      (c.listing.sequence = t.sequence + 1 → c.listing.previousHash = some t.payloadHash) ∧
      preservationBreak t c.listing = none)

/-- A check that did not refuse did not hold, and the next ones decide. -/
theorem passed {b : Prop} [Decidable b] {r : Reason} {x : Verdict} (h : (if b then .reject r else x) = .accept) :
    ¬b ∧ x = .accept := by
  by_cases hb : b
  · rw [ite_eq_left hb] at h; cases h
  · rw [ite_eq_right hb] at h; exact ⟨hb, h⟩

/-- What acceptance means. -/
theorem of_accept {p : Option Listing} {s : Snapshot} {o : List (String × String)} {fs : List Platforms.File} {c : Candidate}
    (h : decide p s o fs c = .accept) :
    (c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true) ∧ Beside s o fs c ∧ After p c := by
  unfold decide at h
  obtain ⟨hk, h⟩ := passed h
  obtain ⟨hs, h⟩ := passed h
  obtain ⟨hr, h⟩ := passed h
  obtain ⟨hc, h⟩ := passed h
  obtain ⟨hv, h⟩ := passed h
  obtain ⟨ht, h⟩ := passed h
  obtain ⟨ho, h⟩ := passed h
  obtain ⟨hl, h⟩ := passed h
  obtain ⟨hp, h⟩ := passed h
  simp only [not_or, Decidable.not_not, ne_eq] at hc
  simp only [Bool.not_eq_true', Bool.not_eq_false] at hk hs hr hv ho hl hp
  refine ⟨⟨hk, hs, hr⟩, ⟨hc, hv, Bool.eq_false_iff.mpr ht, ho, hl, hp⟩, ?_⟩
  cases p with
  | none => trivial
  | some t =>
    simp only at h
    obtain ⟨hlt, h⟩ := passed h
    by_cases heq : c.listing.sequence = t.sequence
    · rw [ite_eq_left heq] at h
      by_cases hh : c.listing.payloadHash = t.payloadHash
      · exact .inl ⟨heq, hh⟩
      · rw [ite_eq_right hh] at h; cases h
    · rw [ite_eq_right heq] at h
      obtain ⟨hc, h⟩ := passed h
      refine .inr ⟨by omega, ?_, ?_⟩
      · intro hn
        by_cases hv : c.listing.previousHash = some t.payloadHash
        · exact hv
        · exact absurd ⟨hn, hv⟩ hc
      · cases hb : preservationBreak t c.listing with
        | none => rfl
        | some r => rw [hb] at h; cases h

/-- The type of a decision on a list of cans. -/
abbrev Decision := Option Listing → Snapshot → List (String × String) → List Platforms.File → Candidate → Verdict

/-- An accepted list carries the embedded key's id, a valid signature, and the embedded registry's id. -/
@[lungo_spec "lungo.property"]
def Authentic (f : Decision) : Prop :=
  ∀ p s o fs c, f p s o fs c = .accept → c.keyMatches = true ∧ c.signatureValid = true ∧ c.registryMatches = true

/-- An accepted list is the one made with the accepted catalog: neither can be turned back, or kept back,
without the other. -/
@[lungo_spec "lungo.property"]
def OfItsCatalog (f : Decision) : Prop :=
  ∀ p s o fs c, f p s o fs c = .accept → c.listing.sequence = s.sequence ∧ c.listing.catalogHash = s.payloadHash

/-- An accepted list has no release that a second person did not review, unless the trust root says that its
registry may. -/
@[lungo_spec "lungo.property"]
def ReviewedUnlessOptional (f : Decision) : Prop :=
  ∀ p s o fs c, f p s o fs c = .accept → c.reviewOptional = false → ∀ r ∈ c.listing.cans, r.reviewed = true

/-- An accepted list has no release that its catalog has, so that no release is told of twice, and gives no can
another owner than the catalog does. -/
@[lungo_spec "lungo.property"]
def AgreesWithTheCatalog (f : Decision) : Prop :=
  ∀ p s o fs c, f p s o fs c = .accept →
    (∀ a ∈ c.listing.needs, ∀ b ∈ s.cans, ¬(a.name = b.name ∧ Catalog.slot a.version = Catalog.slot b.version)) ∧
    (∀ x ∈ c.listing.owners, ∀ y ∈ o, x.1 = y.1 → x.2 = y.2)

/-- An accepted list names only toolchains that its catalog lists, and proofs only of its own releases. -/
@[lungo_spec "lungo.property"]
def NamesWhatIsListed (f : Decision) : Prop :=
  ∀ p s o fs c, f p s o fs c = .accept →
    (∀ r ∈ c.listing.cans, ∀ id ∈ r.supported, ∃ t ∈ s.toolchains, t.id = id) ∧
    (∀ x ∈ c.listing.proofs, (∃ r ∈ c.listing.cans, r.name = x.name ∧ r.version = x.version) ∧
      ∃ f ∈ fs, f.toolchain = x.toolchain ∧ f.platform = x.platform)

/-- An accepted list is never older than the one taken before, and one of the same number is the same. -/
@[lungo_spec "lungo.property"]
def NoRollback (f : Decision) : Prop :=
  ∀ t s o fs c, f (some t) s o fs c = .accept →
    t.sequence ≤ c.listing.sequence ∧ (c.listing.sequence = t.sequence → c.listing.payloadHash = t.payloadHash)

/-- An accepted list one number ahead chains to the one taken before. -/
@[lungo_spec "lungo.property"]
def Chained (f : Decision) : Prop :=
  ∀ t s o fs c, f (some t) s o fs c = .accept → c.listing.sequence = t.sequence + 1 → c.listing.previousHash = some t.payloadHash

/-- That a release is still in `news`: with its immutable fields, a revoked one revoked, and every toolchain
and proof report that it had. -/
def Kept (o : CanRec) (news : List CanRec) : Prop :=
  ∃ n ∈ news, n.name = o.name ∧ n.version = o.version ∧ n.immutable = o.immutable ∧
    (o.state = .revoked → n.state = .revoked) ∧ (∀ s ∈ o.supported, s ∈ n.supported) ∧ (∀ r ∈ o.reports, r ∈ n.reports)

/-- An accepted newer list keeps every release, one that this rack cannot use too, with the rack that it needs, and every proof. -/
@[lungo_spec "lungo.property"]
def Preserves (f : Decision) : Prop :=
  ∀ t s o fs c, f (some t) s o fs c = .accept → t.sequence < c.listing.sequence →
    (∀ r ∈ t.cans, Kept r c.listing.cans) ∧ (∀ x ∈ t.proofs, x ∈ c.listing.proofs) ∧ (∀ n ∈ t.needs, n ∈ c.listing.needs)

/-- What a client has of a newer catalog and the list beside it, both accepted, keeps every release that it had
of the ones before, so a withdrawal cannot be hidden by moving a release or by leaving the list out. -/
@[lungo_spec "lungo.property"]
def WholeIsKept (w : Snapshot → Listing → List CanRec) : Prop :=
  ∀ (s : Snapshot) (l : Listing) (c : Catalog.Candidate) (now : Nat) (o : List (String × String)) (fs : List Platforms.File) (d : Candidate),
    l.sequence = s.sequence → Catalog.decide (some s) c now = .accept → decide (some l) c.snapshot o fs d = .accept →
    s.sequence < c.snapshot.sequence → ∀ r ∈ w s l, Kept r (w c.snapshot d.listing)

@[lungo_claim "lungo.law" subject decide spec Authentic]
theorem decide_authentic : Authentic decide := fun _ _ _ _ _ h => (of_accept h).1

@[lungo_claim "lungo.law" subject decide spec OfItsCatalog]
theorem decide_of_its_catalog : OfItsCatalog decide := fun _ _ _ _ _ h => (of_accept h).2.1.1

@[lungo_claim "lungo.law" subject decide spec ReviewedUnlessOptional]
theorem decide_reviewed_unless_optional : ReviewedUnlessOptional decide := by
  intro p s o fs c h hreq r hr
  have hv := (of_accept h).2.1.2.1
  simp only [hreq, Bool.false_or] at hv
  exact List.all_eq_true.mp hv r hr

@[lungo_claim "lungo.law" subject decide spec AgreesWithTheCatalog]
theorem decide_agrees_with_the_catalog : AgreesWithTheCatalog decide := by
  intro p s o fs c h
  obtain ⟨_, _, ht, ho, _⟩ := (of_accept h).2.1
  constructor
  · intro a ha b hb hab
    have := List.any_eq_false.mp ht a ha
    exact this (List.any_eq_true.mpr ⟨b, hb, by simp [Need.takes, hab.1, hab.2]⟩)
  · intro x hx y hy he
    have := List.all_eq_true.mp (List.all_eq_true.mp ho x hx) y hy
    simpa [he] using this

@[lungo_claim "lungo.law" subject decide spec NamesWhatIsListed]
theorem decide_names_what_is_listed : NamesWhatIsListed decide := by
  intro p s o fs c h
  obtain ⟨_, _, _, _, hl, hp⟩ := (of_accept h).2.1
  constructor
  · intro r hr id hid
    simpa using List.all_eq_true.mp (List.all_eq_true.mp hl r hr) id hid
  · intro x hx
    have := List.all_eq_true.mp hp x hx
    simpa [proofListed, Platforms.isFile] using this

@[lungo_claim "lungo.law" subject decide spec NoRollback]
theorem decide_no_rollback : NoRollback decide := by
  intro t s o fs c h
  rcases (of_accept h).2.2 with ⟨he, hh⟩ | ⟨hlt, _, _⟩
  · exact ⟨by omega, fun _ => hh⟩
  · exact ⟨by omega, fun he => by omega⟩

@[lungo_claim "lungo.law" subject decide spec Chained]
theorem decide_chained : Chained decide := by
  intro t s o fs c h hn
  rcases (of_accept h).2.2 with ⟨he, _⟩ | ⟨_, hc, _⟩
  · omega
  · exact hc hn

@[lungo_claim "lungo.law" subject decide spec Preserves]
theorem decide_preserves : Preserves decide := by
  intro t s o fs c h hlt
  rcases (of_accept h).2.2 with ⟨he, _⟩ | ⟨_, _, hb⟩
  · omega
  unfold preservationBreak at hb
  split at hb; · simp at hb
  rename_i hcans
  split at hb; · simp at hb
  rename_i hneeds
  split at hb
  · rename_i hp
    refine ⟨fun r hr => Catalog.canBreak_eq_none (List.findSome?_eq_none_iff.mp hcans r hr), fun x hx => ?_, fun n hn => ?_⟩
    · simpa using List.all_eq_true.mp hp x hx
    · simp only [Bool.not_eq_true', Bool.not_eq_false] at hneeds
      simpa using List.all_eq_true.mp hneeds n hn
  · simp at hb

@[lungo_claim "lungo.law" subject whole spec WholeIsKept]
theorem whole_is_kept : WholeIsKept whole := by
  intro s l c now o fs d hl hc hd hlt r hr
  have hs := decide_of_its_catalog _ _ _ _ _ hd
  rcases List.mem_append.mp hr with hr | hr
  · obtain ⟨n, hn, k⟩ := Catalog.decide_preserves_cans s c now hc hlt r hr
    exact ⟨n, List.mem_append_left _ hn, k⟩
  · obtain ⟨n, hn, k⟩ := (decide_preserves l _ _ _ d hd (by rw [hl, hs.1]; exact hlt)).1 r hr
    exact ⟨n, List.mem_append_right _ hn, k⟩

end Rack.Cans
