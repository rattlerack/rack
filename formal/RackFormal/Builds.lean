/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

In which builds rack takes the members of a workspace, of sections 8.2 and 8.3
(F22). rack's crates/project follows these definitions; a defect is fixed here
first.

A build counts for its members only when all of it passed. So a member that is
large by its rack.toml, whose proofs take long, has a build of its own, after
all that it uses, and a failure elsewhere loses none of them; those that are
not large share one wherever they can. What a build proved is
given to those after it. Which members there are, their order and what each
uses are read outside the model (`Rack.Workspace.decide` gives the order).
-/

namespace Rack.Builds

/-- One of the members asked for, or one below them. -/
structure Member where
  name : String
  /-- Its rack.toml says that it is large. -/
  large : Bool
  /-- The command is for it: its tests are part of the work. -/
  asked : Bool
  /-- Every result of its own proofs is at hand. -/
  proved : Bool
  /-- All members that it uses, however far below; with those of its tests
  where they are part of the work. -/
  uses : List String
  deriving DecidableEq, Repr

/-- One build: the members that it is for. What they use is proved in it too,
or taken from those before. -/
structure Build where
  /-- It is for a large member, which shares it with no other. -/
  alone : Bool
  members : List String
  deriving DecidableEq, Repr

/-- Whether a build is for this member: each that is asked for, and each large
one below them that is still to be proved. Any other below is proved in the
first build that uses it. -/
def wanted (m : Member) : Bool :=
  m.asked || (m.large && !m.proved)

/-- Whether none of these builds is for a member that `m` uses. -/
def free (m : Member) (bs : List Build) : Bool :=
  bs.all (fun b => b.members.all (fun n => !m.uses.contains n))

/-- Puts a member that is not large in the first shared build after which none
is for a member that it uses, or in a new one at the end. -/
def join (m : Member) : List Build → List Build
  | [] => [{ alone := false, members := [m.name] }]
  | b :: rest =>
    if !b.alone && free m rest then { b with members := b.members ++ [m.name] } :: rest
    else b :: join m rest

def place (bs : List Build) (m : Member) : List Build :=
  if m.large then bs ++ [{ alone := true, members := [m.name] }] else join m bs

/-- The builds, one after another, for these members, each of which comes
after those that it uses. -/
def builds (ms : List Member) : List Build :=
  (ms.filter wanted).foldl place []

/-- The members that count as built when the first `passed` builds passed and
the next one did not, or there is none: a build that fails counts for none of
its members, and ends the command. -/
def built (bs : List Build) (passed : Nat) : List String :=
  (bs.take passed).flatMap (·.members)

end Rack.Builds
