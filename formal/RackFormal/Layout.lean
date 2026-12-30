/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

What a program of several programs and files is (specification section 7.1):
`decide`, whether the table `files` of a rack.toml lays out a folder that can be
installed, or why not; and `stands`, whether a program that the table `programs`
names is there to be a part of it. rack's crates/schema and crates/project follow
these definitions; a defect is fixed here first.

A path is the list of its parts, as a disk that does not tell upper from lower
case has them. What a source holds, a file or a folder, is only known once it is
built or fetched, and outside the model; that no path lies inside another keeps
the folders apart whatever they hold.
-/
import RackFormal.Project

namespace Rack.Layout

open Rack.Project (Version)

abbrev Path := List String

/-- Where an installed file or folder is from. -/
inductive Source where
  /-- The executable of a program, the project's own or one that it names. -/
  | program (name : String)
  /-- What the build script wrote. -/
  | script
  /-- A download that the project names. -/
  | download (name : String)
  /-- The project's own folder. -/
  | own
  deriving DecidableEq, Repr

/-- One line of the table `files`. -/
structure Entry where
  path : Path
  source : Source
  deriving DecidableEq, Repr

/-- What a rack.toml says of the folder that is installed. -/
structure Project where
  name : String
  /-- The other programs that it names. -/
  programs : List String
  downloads : List String
  files : List Entry
  deriving DecidableEq, Repr

/-- Why nothing can be installed of it. -/
inductive Why where
  /-- No file has the project's name, which is its command's. -/
  | noCommand
  /-- One path is the other, or lies inside it. -/
  | inside (outer inner : Path)
  /-- A file is of a program that is neither the project's own nor named. -/
  | unknownProgram (name : String)
  /-- A file is of a download that is not named. -/
  | unknownDownload (name : String)
  /-- A program, the project's own or one that it names, is no file's. -/
  | unplaced (name : String)
  deriving DecidableEq, Repr

inductive Verdict where
  | laid
  | refused (why : Why)
  deriving DecidableEq, Repr

/-- The project's programs, its own first. -/
def all (p : Project) : List String := p.name :: p.programs

/-- The first of some entries that shares its place with `e`, the outer path
first. -/
def meets (e : Entry) : List Entry → Option (Path × Path)
  | [] => none
  | f :: rest =>
    if e.path.isPrefixOf f.path then some (e.path, f.path)
    else if f.path.isPrefixOf e.path then some (f.path, e.path)
    else meets e rest

/-- The first two entries that share a place. -/
def clash : List Entry → Option (Path × Path)
  | [] => none
  | e :: rest =>
    match meets e rest with
    | some c => some c
    | none => clash rest

/-- What is unknown of an entry's source. -/
def unknown (p : Project) (e : Entry) : Option Why :=
  match e.source with
  | .program n => if (all p).contains n then none else some (.unknownProgram n)
  | .download n => if p.downloads.contains n then none else some (.unknownDownload n)
  | .script | .own => none

/-- Whether a file is the executable of the program `n`. -/
def placed (p : Project) (n : String) : Bool :=
  p.files.any (fun e => e.source == .program n)

/-- Whether the project's files make a folder to install. -/
def decide (p : Project) : Verdict :=
  match clash p.files with
  | some (outer, inner) => .refused (.inside outer inner)
  | none =>
    match p.files.findSome? (unknown p) with
    | some why => .refused why
    | none =>
      if !p.files.any (fun e => e.path == [p.name]) then .refused .noCommand
      else
        match (all p).find? (fun n => !placed p n) with
        | some n => .refused (.unplaced n)
        | none => .laid

/-- What the workspace has by the name of a program. -/
structure Beside where
  isProgram : Bool
  version : Version
  /-- It is one of several programs and files itself. -/
  several : Bool
  deriving DecidableEq, Repr

inductive Stands where
  | fits
  /-- The workspace has nothing of that name. -/
  | notThere
  | aLibrary
  | otherVersion
  /-- It is of several programs itself, and its executable alone does not run. -/
  | ofSeveral
  deriving DecidableEq, Repr

/-- Whether a program that is named at a version, exactly that, is there. -/
def stands (asked : Version) : Option Beside → Stands
  | none => .notThere
  | some b =>
    if !b.isProgram then .aLibrary
    else if b.version != asked then .otherVersion
    else if b.several then .ofSeveral
    else .fits

end Rack.Layout
