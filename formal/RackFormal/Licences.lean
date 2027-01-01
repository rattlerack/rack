/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

The licence of a can (specification section 5): which SPDX expressions a can may be under, and what its
licence asks of whoever passes on a program made with it. rack's crates/licenses follows these definitions; a
defect is fixed here first.

The licence is what the author declares. What their licence files say is theirs to answer for, and nothing here
reads them. An expression is read outside the model, and what is known of each identifier is a table, which
rack makes from the SPDX licence list.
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
  /-- It is an open-source licence, and whether it asks something of whoever passes on a program made with
  it. -/
  | taken (asks : Bool)
  /-- SPDX has withdrawn it: it does not say which of these is meant, or, when there are none, has another
  name now. -/
  | unclear (choices : List String)
  /-- None of the lists that say so has it as open source. -/
  | notOpen
  deriving DecidableEq, Repr

/-- What rack knows of the SPDX licence list. -/
structure Table where
  licences : List (String × Standing)
  exceptions : List String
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

/-- Why one licence of an expression is refused, if it is. -/
def refuseTerm (t : Table) (x : Term) : Option Refusal :=
  match standing t x.licence with
  | none => some (.unknownLicence x.licence)
  | some (.unclear choices) => some (.unclearLicence x.licence choices)
  | some .notOpen => some (.notOpen x.licence)
  | some (.taken _) =>
    match x.exception with
    | none => none
    | some e => if t.exceptions.contains e then none else some (.unknownException e)

/-- Why no can is taken under an expression, by its first licence that is refused. -/
def refuse (t : Table) : Expr → Option Refusal
  | .term x => refuseTerm t x
  | .both a b => (refuse t a).or (refuse t b)
  | .either a b => (refuse t a).or (refuse t b)

/-- The licences that every released rack knows, one of which a can had to be under before there was a
list of cans beside the catalog. -/
def first : List String := ["Apache-2.0", "MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib"]

/-- Whether an expression is one of those licences by itself. -/
def isFirst : Expr → Bool
  | .term ⟨id, none⟩ => first.contains id
  | _ => false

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
    | some (.taken true) => ⟨[x.licence], []⟩
    | some (.taken false) => nothing
    | _ => ⟨[], [x.licence]⟩
  | .both a b => ⟨(asks t a).asking ++ (asks t b).asking, (asks t a).unknown ++ (asks t b).unknown⟩
  | .either a b =>
    if asks t a = nothing ∨ asks t b = nothing then nothing
    else ⟨(asks t a).asking ++ (asks t b).asking, (asks t a).unknown ++ (asks t b).unknown⟩

end Rack.Licences
