/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The licence of a can (specification sections 5 and 8.4): which SPDX expressions a can may be under,
which texts it then has to hold and in which files, and what its licence asks of whoever passes on a
program made with it. rack's crates/licenses follows these definitions; a defect is fixed here first.

An expression is read, and a file is compared with the licences' texts, outside the model. Here a text is
a key, and what is known of each identifier is a table, which rack makes from the SPDX licence list.
-/
namespace Rack.Licences

/-- One licence of an expression, `ID` or `ID WITH EXCEPTION`. -/
structure Term where
  licence : String
  exception : Option String
  deriving DecidableEq, Repr

/-- An SPDX licence expression. -/
inductive Expr where
  | term (t : Term)
  /-- `a AND b`: both hold. -/
  | both (a b : Expr)
  /-- `a OR b`: whoever uses the can chooses. -/
  | either (a b : Expr)
  deriving DecidableEq, Repr

/-- What the table says of a licence's identifier. -/
inductive Standing where
  /-- It is an open-source licence: the texts that a can under it holds, more than one where the licence
  is built on another, and whether it asks something of whoever passes on a program made with it. -/
  | taken (texts : List String) (asks : Bool)
  /-- SPDX has withdrawn it: it does not say which of these is meant, or, when there are none, has another
  name now. -/
  | unclear (choices : List String)
  /-- None of the lists that say so has it as open source. -/
  | notOpen
  deriving DecidableEq, Repr

/-- What rack knows of the SPDX licence list. -/
structure Table where
  licences : List (String × Standing)
  /-- Each exception and its text. -/
  exceptions : List (String × String)
  deriving DecidableEq, Repr

/-- Why an expression is refused. -/
inductive Refusal where
  | unknownLicence (id : String)
  | unclearLicence (id : String) (choices : List String)
  | notOpen (id : String)
  | unknownException (id : String)
  deriving DecidableEq, Repr

/-- What the table says of an identifier. -/
def standing (t : Table) (id : String) : Option Standing :=
  (t.licences.find? (fun l => l.1 == id)).map (·.2)

/-- The text of an exception. -/
def exceptionText (t : Table) (id : String) : Option String :=
  (t.exceptions.find? (fun e => e.1 == id)).map (·.2)

/-- Why one licence of an expression is refused, if it is. -/
def refuseTerm (t : Table) (x : Term) : Option Refusal :=
  match standing t x.licence with
  | none => some (.unknownLicence x.licence)
  | some (.unclear choices) => some (.unclearLicence x.licence choices)
  | some .notOpen => some (.notOpen x.licence)
  | some (.taken _ _) =>
    match x.exception with
    | none => none
    | some e => if (exceptionText t e).isSome then none else some (.unknownException e)

/-- Why no can is taken under an expression, by its first licence that is refused. -/
def refuse (t : Table) : Expr → Option Refusal
  | .term x => refuseTerm t x
  | .both a b => (refuse t a).or (refuse t b)
  | .either a b => (refuse t a).or (refuse t b)

/-- The texts of one licence. -/
def termTexts (t : Table) (x : Term) : List String :=
  (match standing t x.licence with
  | some (.taken texts _) => texts
  | _ => []) ++
  (match x.exception with
  | none => []
  | some e => (exceptionText t e).toList)

/-- The texts that a can under an expression holds: that of every licence it names, also of one that is
offered as a choice, since the choice is its user's. -/
def texts (t : Table) : Expr → List String
  | .term x => termTexts t x
  | .both a b => texts t a ++ texts t b
  | .either a b => texts t a ++ texts t b

/-! ## The files -/

/-- The licences that every released rack knows, one of which a can had to be under before there was a
list of cans beside the catalog. -/
def first : List String := ["Apache-2.0", "MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib"]

/-- Whether an expression is one of those licences by itself. -/
def isFirst : Expr → Bool
  | .term ⟨id, none⟩ => first.contains id
  | _ => false

/-- The one licence file that every released rack takes in a can. -/
def licenseFile : String := "LICENSE"

/-- A can's licence file. `holds` are the texts it is made of, one after another, or none when it is not
made of licence texts alone. -/
structure File where
  name : String
  holds : List String
  deriving DecidableEq, Repr

/-- What is wrong with a can's licence files. -/
inductive Fault where
  /-- The can's licence is one of the first by itself, so its text stands in LICENSE alone. -/
  | notInLicense (file : String)
  /-- A file is something else than texts of the licences that rack.toml declares. -/
  | otherText (file : String)
  /-- No file has these texts. -/
  | missing (texts : List String)
  deriving DecidableEq, Repr

/-- Whether a file is made of the texts needed and of nothing else. -/
def fits (needed : List String) (f : File) : Bool :=
  !f.holds.isEmpty && f.holds.all needed.contains

/-- The texts needed that no file has. -/
def lacking (needed : List String) (files : List File) : List String :=
  needed.filter (fun x => !files.any (fun f => f.holds.contains x))

/-- What is wrong with a can's licence files, if anything is. -/
def fault (t : Table) (e : Expr) (files : List File) : Option Fault :=
  match files.find? (fun f => isFirst e && f.name != licenseFile) with
  | some f => some (.notInLicense f.name)
  | none =>
    match files.find? (fun f => !fits (texts t e) f) with
    | some f => some (.otherText f.name)
    | none => if (lacking (texts t e) files).isEmpty then none else some (.missing (lacking (texts t e) files))

/-- The choices that an expression gives and whose texts are all there: when another text is missing,
each of these may be declared alone. -/
def offers (t : Table) (there : List String) : Expr → List Expr
  | .either a b =>
    (if (texts t a).all there.contains then [a] else offers t there a) ++
    (if (texts t b).all there.contains then [b] else offers t there b)
  | _ => []

/-! ## What a licence asks -/

/-- What a can's licence asks of whoever passes on a program made with it: the licences that ask something,
and those that rack does not know. Both are empty when it asks nothing. -/
structure Asks where
  asking : List String
  unknown : List String
  deriving DecidableEq, Repr

def nothing : Asks := ⟨[], []⟩

/-- What an expression asks. Its choice is free, so it asks nothing if one of its choices does. A licence that
rack does not know is said to be unknown, since a newer registry may take more. -/
def asks (t : Table) : Expr → Asks
  | .term x =>
    match standing t x.licence with
    | some (.taken _ true) => ⟨[x.licence], []⟩
    | some (.taken _ false) => nothing
    | _ => ⟨[], [x.licence]⟩
  | .both a b => ⟨(asks t a).asking ++ (asks t b).asking, (asks t a).unknown ++ (asks t b).unknown⟩
  | .either a b =>
    if asks t a = nothing ∨ asks t b = nothing then nothing
    else ⟨(asks t a).asking ++ (asks t b).asking, (asks t a).unknown ++ (asks t b).unknown⟩

end Rack.Licences
