/-
Copyright 2026 RattleRack contributors
SPDX-License-Identifier: Apache-2.0

How a rack command speaks and to whom (specification section 8.1): the form its
progress takes, whether a person is asked for what the command line leaves out,
when a step's progress is worth telling, whether a stream is coloured, and what
Ctrl-C does. rack's crates/terminal follows these
definitions; a defect is fixed here first.

Reading the flags, the environment and the terminal, and writing, are outside
the model.
-/
namespace Rack.Terminal

/-- Where a command runs, as rack finds it. -/
structure Place where
  stdinTerminal : Bool
  stderrTerminal : Bool
  /-- Another job of the shell has the terminal. -/
  background : Bool
  /-- One of the variables that say so is set. -/
  ci : Bool
  /-- `TERM` is `dumb`, or not set: the cursor cannot be moved. -/
  dumb : Bool
  deriving DecidableEq, Repr

/-- `--progress`. -/
inductive Progress where
  | auto
  | live
  | plain
  | none
  deriving DecidableEq, Repr

/-- The flags that say how a command speaks. -/
structure Asked where
  progress : Progress
  /-- `-q` -/
  quiet : Bool
  /-- `-v` -/
  verbose : Bool
  /-- `--json` -/
  json : Bool
  /-- `--no-input` -/
  noInput : Bool
  deriving DecidableEq, Repr

/-- Whether a live view can be drawn, and its keys read. -/
def canDraw (p : Place) : Bool :=
  p.stdinTerminal && p.stderrTerminal && !p.background && !p.dumb

/-- Whether a person is there to answer a question. -/
def canAsk (p : Place) (a : Asked) : Bool :=
  canDraw p && !p.ci && !a.json && !a.noInput

/-- Flags that cannot be followed. -/
inductive Conflict where
  /-- `-q` with `-v`. -/
  | quietVerbose
  /-- `-q` with `--progress live` or `plain`. -/
  | quietProgress
  /-- `--json` with `--progress live` or `plain`. -/
  | jsonProgress
  /-- `--progress live` where no live view can be drawn. -/
  | cannotDraw
  deriving DecidableEq, Repr

/-- How a command speaks. -/
inductive Form where
  /-- The live view, on stderr. -/
  | live
  /-- A line for each thing worth one, on stderr. -/
  | lines
  /-- No progress. -/
  | silent
  /-- Records on stdout, the answer last. -/
  | records
  /-- The answer alone, a record on stdout. -/
  | answer
  | refused (why : Conflict)
  deriving DecidableEq, Repr

def form (p : Place) (a : Asked) : Form :=
  let shown := a.progress = .live ∨ a.progress = .plain
  if a.quiet && a.verbose then .refused .quietVerbose
  else if a.json then
    if shown then .refused .jsonProgress
    else if a.quiet || a.progress = .none then .answer
    else .records
  else if a.quiet then
    if shown then .refused .quietProgress else .silent
  else
    match a.progress with
    | .none => .silent
    | .plain => .lines
    | .live => if canDraw p then .live else .refused .cannotDraw
    | .auto => if canAsk p a then .live else .lines

/-- What there is to give for a value the command line leaves out. -/
inductive Ways where
  /-- Nothing would do. -/
  | none
  /-- One thing. -/
  | one
  /-- Several, or whatever a person types. -/
  | open
  deriving DecidableEq, Repr

/-- What is done about a value the command line leaves out. -/
inductive Settled where
  | take
  | ask
  /-- Fail, naming what gives it. -/
  | name
  /-- Fail: there is nothing to give. -/
  | nothing
  deriving DecidableEq, Repr

/-- `takes`: the only way may be taken unasked. It may not be where the command
removes something or changes a setting. -/
def settle (asks takes : Bool) (w : Ways) : Settled :=
  match w with
  | .none => .nothing
  | .one => if takes then .take else if asks then .ask else .name
  | .open => if asks then .ask else .name

/-- `--color`. -/
inductive ColorChoice where
  | auto
  | always
  | never
  deriving DecidableEq, Repr

/-- What rack finds of a stream it writes to. -/
structure Stream where
  terminal : Bool
  /-- `TERM` is `dumb`, or not set. -/
  dumb : Bool
  /-- `NO_COLOR` is set to something. -/
  noColor : Bool
  /-- The stream holds a program's result: stdout under `--json`. -/
  machine : Bool
  deriving DecidableEq, Repr

def colour (c : ColorChoice) (s : Stream) : Bool :=
  !s.machine &&
    match c with
    | .always => true
    | .never => false
    | .auto => s.terminal && !s.dumb && !s.noColor

/-- Milliseconds between two lines about one step's progress. -/
def lineEvery : Nat := 10000

/-- Milliseconds between two records about one step's progress. -/
def recordEvery : Nat := 1000

/-- Whether progress of a step at `now` is worth telling, `last` being when the
step was last told of and `every` how often it may be. Its start and its end
always are, and are not asked here. With `-v` so is each new thing it works on. -/
def worthTelling (every : Nat) (verbose new : Bool) (last now : Nat) : Bool :=
  (verbose && new) || decide (last + every ≤ now)

/-- What a command has done about being interrupted. -/
inductive Phase where
  | running
  /-- Told to stop, and putting things in order. -/
  | cancelling
  deriving DecidableEq, Repr

/-- What an interrupt does. -/
inductive Act where
  /-- End what runs, and report the command cancelled. -/
  | cancel
  /-- End rack at once. -/
  | endNow
  deriving DecidableEq, Repr

def interrupt (p : Phase) : Act × Phase :=
  match p with
  | .running => (.cancel, .cancelling)
  | .cancelling => (.endNow, .cancelling)

/-- How a command ended. -/
inductive Outcome where
  | succeeded
  | failed
  | cancelled
  deriving DecidableEq, Repr

/-- A command that was interrupted and did not finish its work was cancelled,
whatever error the interrupt showed as; one that finished it succeeded. -/
def outcome (p : Phase) (finished : Bool) : Outcome :=
  if finished then .succeeded
  else match p with
    | .running => .failed
    | .cancelling => .cancelled

end Rack.Terminal
