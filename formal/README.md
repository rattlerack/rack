# The formal model

A Lake project holding the decisions rack makes that a state machine or a
policy governs, written and proved in Lean, with lungo's Lean library.

| Module | Contents |
|---|---|
| `RackFormal/Catalog.lean` | The catalog-acceptance decision of specification sections 7.4 and 12 (S03), `decide` and `step`, the use policy for yanked and revoked records (F15), `usable`; and `old`, whether a catalog is old enough to tell its user, which decides nothing. |
| `RackFormal/CatalogLaws.lean` | Their laws, proved and registered as lungo claims. Its namesake section lists each. |
| `RackFormal/Ledger.lean` | The registry's catalog state of sections 7.3, 7.4, 8.5 and 9 (F14, F15): the ledger of toolchains, releases and owners, and `apply`, the step each maintainer's event takes: add, yank, restore or revoke a toolchain or release, publish, add a checked toolchain to a release, and transfer an owner. |
| `RackFormal/LedgerLaws.lean` | Its laws, proved and registered as lungo claims: every accepted event keeps the ledger well formed and breaks nothing a client checks of a newer catalog (`Rack.Catalog.preservationBreak`), no version is published twice, only a can's owner publishes it, a registry that asks for a second person's review takes no release without one, a publication needs an active toolchain and usable dependencies, and the ledger stays within 500 releases. |
| `RackFormal/Platforms.lean` | The platform list of section 7.4, the second signed list beside the catalog: `decide`, whether a client takes one with the catalog it has accepted; `fileUse`, whether a platform's file of a toolchain may be used; and `apply`, the registry's step for each event that changes the list. |
| `RackFormal/PlatformsLaws.lean` | Their laws, proved and registered as lungo claims: an accepted list is signed, is the one made with the accepted catalog and names only what that lists; it is never older than the one before, chains to it, and keeps every file and proof of every platform, a revoked file revoked; a file is used only where its toolchain may be too; and no event takes a record away or adds a platform that the registry does not publish for. |
| `RackFormal/ToolchainStore.lean` | The toolchain store's decisions of sections 7.6, 8.2 and 9 (F04): `install`, `remove` and `setDefault`, with `decideInstall`, `decideRemove` and `decideDefault`. |
| `RackFormal/ToolchainStoreLaws.lean` | Their laws, proved and registered as lungo claims: every step keeps the default toolchain installed, no install gives an installed id another archive, a refused or failed step changes nothing, and no removal touches the default, a toolchain in use, or any other toolchain. |
| `RackFormal/Project.lean` | A project's or a workspace's decisions of sections 7.5, 8.2 and 8.3 (F07, F09): `decideFresh`, whether a frozen operation may use the lock of these members; `decideGenerated`, what rack lock does with their generated files; and `wanted`, minimal version selection's choice for a can, which rack checks Bazel's graph against. |
| `RackFormal/ProjectLaws.lean` | Their laws, proved and registered as lungo claims: a lock is fresh exactly when everything it pins matches, a hand edit is reported as one, the member a verdict names is at fault, rack lock never overwrites a hand-edited file unless told to and then keeps a copy, and the version picked for a can is a requested one no smaller than any request. |
| `RackFormal/SelfUpdate.lean` | rack's decisions about its own releases of sections 8.7 and 9 (F20): `start`, when a command starts a check for a newer rack; `tell`, when one tells what a check found; and `decideUpdate`, whether an update replaces the rack that runs. |
| `RackFormal/SelfUpdateLaws.lean` | Their laws, proved and registered as lungo claims: a check starts, and a newer release is told, at most once a day, and only by a released rack outside CI with the check on; what is told is newer than the rack that runs; and an update installs exactly the newer releases. |
| `RackFormal/Check.lean` | `rack check`'s decisions of sections 7.6 and 8.2 (F21). About the state it keeps: `decidePart`, whether a part is used, made, or made again and why; and `decide`, for the four parts. About its two trials, with the crate's tests and without: `goesOn`, whether the second follows the first; and `say`, what the check says of their answers. |
| `RackFormal/CheckLaws.lean` | Their laws, proved and registered as lungo claims: a part is used exactly when it is finished, for this check and undamaged; one that is there and cannot be used is replaced with a reason; nothing about a project's own parts remakes the one that every project shares; and a check says that no goal is open only when the crate as it ships was checked and its tests were too, or have nothing to prove, and never on an answer that rack does not know. |
| `RackFormal/Workspace.lean` | What a workspace is, of sections 7.1, 8.2 and 8.4 (F22): `decide`, whether a list of members is one, with an order that has dependencies first, or why not; and `unpublished`, the members that a member's publication waits for. |
| `RackFormal/WorkspaceLaws.lean` | Their laws, proved and registered as lungo claims: an accepted workspace's order holds each member once, after all it depends on, so none is in a cycle; its folders and names differ, its toolchain is one, and what a member asks of another is given; what a refusal says is so, a cycle's path included; and a publication waits for exactly the members it uses that are not published. |
| `RackFormal/Terminal.lean` | How a command speaks and to whom, of section 8.1: `canAsk`, whether a person is there to answer; `form`, whether its progress is a live view, lines, records or nothing, or which flags cannot be followed; `settle`, what is done about a value the command line leaves out; `worthTelling`, when a step's progress is told again; `colour`, whether a stream is coloured; `interrupt`, what Ctrl-C does; and `outcome`, whether the command then succeeded, failed or was cancelled. |
| `RackFormal/TerminalLaws.lean` | Their laws, proved and registered as lungo claims: only a person at a terminal is asked, never with `--json` or `--no-input`, in CI or in the background; a live view is drawn only where one can be; `--json` gives records or the answer, and nothing else does; only the one way there is, where it may be, is taken unasked; a step is told of no more often than it may be, unless `-v` asks for each thing it works on, and never goes silent for longer; what a program reads is never coloured; the first interrupt cancels and every later one ends rack at once; and only interrupted, unfinished work is reported cancelled. |
| `RackFormal/Proofs.lean` | rack's decisions about reusing proof results, of sections 7.6 and 12 (S05, F24): `reuse`, which runs may take kept results and which may add to them; `decideRecord`, what becomes of a record in the store; `decideImport`, whether a file's results are taken; and `budget` and `kept`, how much the store holds and what gives way. |
| `RackFormal/ProofsLaws.lean` | Their laws, proved and registered as lungo claims: `rack verify` and the check of a release take no result; a run in which a project's code runs adds none; a run is given only records that are whole, unharmed and under their own key; an import is taken only when every record in it is good, and a refusal names one that is not; and the store leaves the room that rack needs, and drops nothing that had room. |

| `RackFormal/Index.lean` | The index of cans of sections 8.4 and 8.5: `plan`, what a run does so that the registry has what the index says, its recipes among it. |
| `RackFormal/IndexLaws.lean` | Their laws, proved and registered as lungo claims: doing a plan makes the registry agree with the index, one that agrees has nothing done to it, a published version keeps its source, its recipe or its having none among it, and stays revoked once it is, each recipe is the one that its version names, and only what is new is published and as its owner's. |
| `RackFormal/Recipe.lean` | What a can is made of when the registry packages it, of section 8.4: `take`, which files a recipe's can has and from where, or why the recipe is refused. |
| `RackFormal/RecipeLaws.lean` | Their laws, proved and registered as lungo claims: the packaging is the recipe's and rack's, never the author's; the root of the repository gives only a LICENSE or a NOTICE that the library's folder lacks; nothing of the library's own is lost; each file is from one place; and a recipe is refused exactly where the author has a rack.toml or there is no LICENSE. |
| `RackFormal/Editor.lean` | `rack lsp`'s decisions about the checks of a project: `step`, when one starts and whether another follows it; `shown`, what a file shows once one ends; `panel`, what the goal panel says of a function; and `start`, whether the start of a proof is written into proofs/, and how. |
| `RackFormal/EditorLaws.lean` | Their laws, proved and registered as lungo claims: one check runs at a time, and the last request is met by a check that began no earlier, however saves and checks fall together; a file is shown free of faults only when its very text was checked and none was found in it; a file that rack could not check, or did not get to, says so, and no other does; faults are put only on the text they were found in; a check that passes leaves none on a text it read; the panel says that no goal is open exactly after a pass of texts that nobody edited since, and shows every goal that the check listed; and the start of a proof is written only where the goal has no answer, never above declarations that would change with it, and as a new file only where there is none. |
| `RackFormal/Names.lean` | What a name in a Rattle source leads to when only the source is read: `nearer`, what a place and those beyond it have together; `beside`, what two places have of which neither comes first; `imported` and `brought`, what an import and a `use …::*` bring; `ifThere`, what is under a condition; `told`, the item that is shown; and `there` and `eitherThere`, whether a place, or either of two, has something for a name, whichever item that is. |
| `RackFormal/NamesLaws.lean` | Their laws, proved and registered as lungo claims: whatever macros and conditions come to, the item that the compiler takes fits what is said; an import whose path leads nowhere may bring any item, so that nothing is looked for beyond it; two places are unclear only if they may have two different items; an item is told exactly when no other may be meant; and a name is said to be there only if something surely has it, for which one of two places is enough. |
| `RackFormal/Types.lean` | `rack lsp`'s decisions about rattle-names, the program of a toolchain that knows the types in a file as it is being typed: `shown`, what hover and go to definition show of its answer beside what rack reads of the names by itself; `offered`, whether a name is offered where one is being typed; `whole`, whether the editor is told that a list is whole; `turn`, what becomes of a question when its answer, a newer list or a cancel comes; `step`, when the program is left alone and when it comes back; and `asks`, whether a question is put to it. |
| `RackFormal/TypesLaws.lean` | Their laws, proved and registered as lungo claims: nothing of the program's is shown unless it is of the lock's toolchain and its answer is about the text that the editor has; what rests on headers from before an error is shown with those words, and not at all if it read what has changed since; an item that the names settle is always the one shown, a type beside it only if the two agree, and the log says where they do not; without the program hover shows just what the names say; where its list may be used, no name is offered that it does not have, but for macros, and else just what the source settles; what lacks a `mut`, or rests on headers from before an error, is offered with those words, and nothing else is; a list is called whole only if the program's is and nothing was cut from it; the editor is told one thing for each question, however answers, newer lists and cancels fall together, and only the program's own answer takes a question from the line; the log is told once each time that the program is left alone, and a save brings it back; and it is never asked about a text that ended it. |
| `RackFormal/Skills.lean` | What `rack skills` does with the files of an AI agent's skills: `file`, what is done at one path, and `plan`, what is done at them all. |
| `RackFormal/SkillsLaws.lean` | Their laws, proved and registered as lungo claims: a file that rack did not write, or that somebody changed since, is neither written over nor removed, and only such a file holds rack back; where there is one, nothing is done at any path, and the refusal names exactly those; and what rack does leaves at each path this rack's file, or none where it has none. |
| `RackFormal/Run.lean` | `rack run`'s decision of sections 7.6 and 8.3: `decide`, whether it starts the program that the last build left, or builds first and why. |
| `RackFormal/RunLaws.lean` | Its laws, proved and registered as lungo claims: a program is started as built exactly when there is a record of its build, every input is the one it was built from, the imported proof results that it took are still kept and what was built is unchanged; and the reason given for a build is true. |

rack follows the model by hand, definition by definition, in the same order of
checks: `crates/trust` mirrors `decide`, `step`, `usable` and `old`, and the platform list's `decide` and `fileUse`, `crates/publish`'s
`step` the ledger's `apply`, its `step_platforms` the platform list's, its `plan` the index's and its `take` the recipe's, `crates/toolchain` the store's steps, `crates/project`
`decideFresh`, `decideGenerated`, the check's `decide`, `goesOn` and `say`, the decisions about proof results, the workspace's `decide` and `unpublished` and those about an agent's skills, `crates/registry` `wanted`, and `crates/release` `start`, `tell` and
`decideUpdate`, `crates/terminal` the decisions about showing a command, `crates/lsp` the language server's, and `crates/source` those about names. A defect is
fixed in the model first, then in the Rust that follows it. The `rack` executable
links no Lean code and no lungo runtime.

`tests/model` holds the proof that the two agree. Its build script compiles this
project and has lungo generate a Rust package from it, refusing a decision that no
proved claim covers. The tests run `crates/trust` and the model on every T02 case
and on 20,000 generated cases, `crates/publish` and the model on every refusal, at
the 500-release capacity and on 2,000 random sequences of 40 ledger events,
`crates/trust` and the model on 20,000 generated platform lists, `crates/publish` and the model on 2,000 random sequences of 30 events of that list,
`crates/publish` and the model on 20,000 random pairs of an index and a registry, with the index's recipes, and on every combination of the files that a library's folder and its repository's root may have,
`crates/toolchain` and the model on 2,000 random sequences of installs, removals and
default changes from random stores, `crates/project` and the model on every
combination of a lock's facts with two members', of the generated files' states, of the facts of a check's parts, of the answers of its trials, of the last build of a program and of a kept or imported proof result,
and on 6,000 random lists of members, and on every list of up to three files of an agent's skills,
`crates/registry` and the model on 3,000 random lists of requested versions, and
`crates/release` and the model under every setting on 300 random states, times and
versions each, `crates/terminal` and the model on every combination of flags and of what a stream is, `crates/lsp` and the model on every state, event, answer and what is known of a file, and
`crates/source` and the model on every two finds of a name.

## Building

The toolchain is the one `lean-toolchain` names (Lean 4.35.0), through elan;
lungo's library is pinned in `lake-manifest.json` at lungo 1.132.0.

```sh
lake resolve-deps                   # once: fetch lungo's library, as the manifest pins it
lake build                          # elaborate the model and check every proof
```

## Checking rack against the model

From the repository's root, once the dependencies are resolved:

```sh
qrust test -p rack-model            # rack's decisions against the model's
```
