/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What rack writes into a crate's build file, and what it says of one that an author
wrote (specification sections 7.1 and 8.2). rack's crates/project follows these
definitions; a defect is fixed here first.

`ask` finds the toolchain's libraries that a crate needs. The compiler is asked: it is
any function here, from the libraries that a crate is given, and whether its tests are
built too, to an answer. rack starts with none, gives what the compiler misses, and
asks again, first for the crate alone and then with its tests. `std` and `core` are
given to every crate and are no part of this. How an answer is read from the
compiler's messages is outside the model.

`verdict` settles what an author's own build file says. Each thing that is said has a
fate, which a table outside the model gives it, and `verdict` says whether rack may
write its own file in place of that one, once the author has named what may be left out.
-/
namespace Rack.BuildFile

/-- What the compiler says of a crate that is given some libraries. -/
inductive Answer where
  | compiles
  /-- These are missing. -/
  | asks (missing : List String)
  /-- It does not compile, for another reason. -/
  | fails
  deriving DecidableEq, Repr

/-- One run of the compiler: what the crate is given, and whether its tests are built too. -/
structure Run where
  libs : List String
  tests : Bool
  deriving DecidableEq, Repr

/-- The compiler. -/
abbrev Compiler := List String → Bool → Answer

/-- What the compiler misses of the toolchain's libraries, `all`, that is not given yet. -/
def lacking (all libs missing : List String) : List String :=
  all.filter (fun l => missing.contains l && !libs.contains l)

/-- The toolchain's libraries that are not given. -/
def left (all libs : List String) : List String :=
  all.filter (fun l => !libs.contains l)

/-- To give what is lacking leaves fewer. -/
theorem left_lt {all libs missing : List String} (h : lacking all libs missing ≠ []) :
    (left all (libs ++ lacking all libs missing)).length < (left all libs).length := by
  obtain ⟨l, hl⟩ := List.exists_mem_of_ne_nil _ h
  have hl' := hl
  simp only [lacking, List.mem_filter, Bool.and_eq_true, Bool.not_eq_true'] at hl'
  have e : left all (libs ++ lacking all libs missing)
      = (left all libs).filter (fun x => !(lacking all libs missing).contains x) := by
    simp only [left, List.filter_filter]
    congr 1
    funext x
    simp [Bool.and_comm]
  rw [e]
  refine List.length_filter_lt_length_iff_exists.mpr ⟨l, ?_, by simpa using hl⟩
  simp only [left, List.mem_filter]
  exact ⟨hl'.1, by simpa using hl'.2.2⟩

/-- Where the asking ended. -/
structure End where
  libs : List String
  /-- Whether the compiler was content with exactly these. -/
  content : Bool
  /-- What was run, in order. -/
  runs : List Run
  deriving DecidableEq, Repr

/-- Gives what the compiler misses until it is content, or misses nothing that is not
given yet. -/
def climb (all : List String) (say : Compiler) (tests : Bool) (libs : List String) : End :=
  match say libs tests with
  | .compiles => { libs := libs, content := true, runs := [{ libs := libs, tests := tests }] }
  | .fails => { libs := libs, content := false, runs := [{ libs := libs, tests := tests }] }
  | .asks missing =>
    if lacking all libs missing = [] then
      { libs := libs, content := false, runs := [{ libs := libs, tests := tests }] }
    else
      let e := climb all say tests (libs ++ lacking all libs missing)
      { e with runs := { libs := libs, tests := tests } :: e.runs }
termination_by (left all libs).length
decreasing_by exact left_lt ‹_›

/-- What a crate is given, by who names it. -/
structure Asked where
  own : List String
  tests : List String
  /-- Whether the compiler was content in the end, with the crate and with its tests. -/
  compiles : Bool
  /-- What was run, in order. -/
  runs : List Run
  deriving DecidableEq, Repr

/-- The libraries of `ls` that are not in `others`. -/
def without (ls others : List String) : List String :=
  ls.filter (fun l => !others.contains l)

/-- Asks for the crate alone, and where it compiles, with its tests. A crate that does
not compile alone is not run with its tests: they are built from the same source, so
the compiler would not be content, and what it missed could be the crate's own. `had` is
what the build file gives now, to the crate and to its tests: it stays where the
compiler is not content, or where `mayDrop` is false. -/
def ask (all : List String) (had : List String × List String) (mayDrop : Bool) (say : Compiler) : Asked :=
  let alone := climb all say false []
  let both := if alone.content then climb all say true alone.libs else { alone with runs := [] }
  let tests := without both.libs alone.libs
  let runs := alone.runs ++ both.runs
  if both.content && mayDrop then
    { own := alone.libs, tests := tests, compiles := true, runs := runs }
  else
    let own := alone.libs ++ without had.1 alone.libs
    { own := own, tests := without (tests ++ without had.2 tests) own, compiles := both.content, runs := runs }

/-- What becomes of a thing that an author's own build file says. -/
inductive Fate where
  /-- rack writes it, or a key of rack.toml has it. -/
  | taken
  /-- It must be written in rack.toml first. -/
  | key
  /-- It is lost, and the author has to name it. -/
  | named
  /-- rack cannot take such a crate. -/
  | refused
  /-- It is lost, and rack says so. -/
  | note
  /-- It is lost, and concerns nobody. -/
  | silent
  deriving DecidableEq, Repr

/-- A thing that is said, with its fate. A file may say one more than once. -/
structure Said where
  name : String
  fate : Fate
  deriving DecidableEq, Repr

/-- Whether rack may write its own file in place of the author's. -/
inductive Verdict where
  /-- It may, and tells of these. -/
  | go (notes : List String)
  /-- It may not: these are not settled, and these were named and are not said. -/
  | refuse (unsettled unknown : List String)
  deriving DecidableEq, Repr

/-- Each once, where it first stands. -/
def once : List String → List String
  | [] => []
  | n :: ns => n :: (once ns).filter (fun m => m ≠ n)

/-- Whether a thing that is said keeps rack from writing its own file. -/
def Said.open (s : Said) (leftOut : List String) : Bool :=
  match s.fate with
  | .key | .refused => true
  | .named => !leftOut.contains s.name
  | .taken | .note | .silent => false

/-- What to do about an author's file that says `said`, where the author named
`leftOut` as what may be lost. -/
def verdict (said : List Said) (leftOut : List String) : Verdict :=
  let unsettled := once ((said.filter (fun s => s.open leftOut)).map Said.name)
  let unknown := once (leftOut.filter (fun n => !(said.map Said.name).contains n))
  if unsettled = [] ∧ unknown = [] then
    .go (once ((said.filter (fun s => s.fate = .note)).map Said.name))
  else
    .refuse unsettled unknown

end Rack.BuildFile
