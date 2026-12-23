# The formal model

A Lake project holding the decisions rack makes that a state machine or a
policy governs, written and proved in Lean, with lungo's Lean library.

| Module | Contents |
|---|---|
| `RackFormal/Catalog.lean` | The catalog-acceptance decision of specification sections 7.4 and 12 (S03), `decide` and `step`, the use policy for yanked and revoked records (F15), `usable`; and `old`, whether a catalog is old enough to tell its user, which decides nothing. |
| `RackFormal/CatalogLaws.lean` | Their laws, proved and registered as lungo claims. Its namesake section lists each. |
| `RackFormal/Ledger.lean` | The registry's catalog state of sections 7.3, 7.4, 8.5 and 9 (F14, F15): the ledger of SDKs, releases and owners, and `apply`, the step each maintainer's event takes: add, yank, restore or revoke an SDK or release, publish, add a checked SDK to a release, and transfer an owner. |
| `RackFormal/LedgerLaws.lean` | Its laws, proved and registered as lungo claims: every accepted event keeps the ledger well formed and breaks nothing a client checks of a newer catalog (`Rack.Catalog.preservationBreak`), no version is published twice, only a can's owner publishes it, a registry that asks for a second person's review takes no release without one, a publication needs an active SDK and usable dependencies, and the ledger stays within 500 releases. |
| `RackFormal/SdkStore.lean` | The SDK store's decisions of sections 7.6, 8.2 and 9 (F04): `install`, `remove` and `setDefault`, with `decideInstall`, `decideRemove` and `decideDefault`. |
| `RackFormal/SdkStoreLaws.lean` | Their laws, proved and registered as lungo claims: every step keeps the default SDK installed, no install gives an installed id another archive, a refused or failed step changes nothing, and no removal touches the default, an SDK in use, or any other SDK. |
| `RackFormal/Project.lean` | A project's or a workspace's decisions of sections 7.5, 8.2 and 8.3 (F07, F09): `decideFresh`, whether a frozen operation may use the lock of these members; `decideGenerated`, what rack lock does with their generated files; and `wanted`, minimal version selection's choice for a can, which rack checks Bazel's graph against. |
| `RackFormal/ProjectLaws.lean` | Their laws, proved and registered as lungo claims: a lock is fresh exactly when everything it pins matches, a hand edit is reported as one, the member a verdict names is at fault, rack lock never overwrites a hand-edited file unless told to and then keeps a copy, and the version picked for a can is a requested one no smaller than any request. |
| `RackFormal/SelfUpdate.lean` | rack's decisions about its own releases of sections 8.7 and 9 (F20): `start`, when a command starts a check for a newer rack; `tell`, when one tells what a check found; and `decideUpdate`, whether an update replaces the rack that runs. |
| `RackFormal/SelfUpdateLaws.lean` | Their laws, proved and registered as lungo claims: a check starts, and a newer release is told, at most once a day, and only by a released rack outside CI with the check on; what is told is newer than the rack that runs; and an update installs exactly the newer releases. |
| `RackFormal/Check.lean` | `rack check`'s decision of sections 7.6 and 8.2 (F21) about the state it keeps: `decidePart`, whether a part is used, made, or made again and why; and `decide`, for the three parts. |
| `RackFormal/CheckLaws.lean` | Their laws, proved and registered as lungo claims: a part is used exactly when it is finished, for this check and undamaged; one that is there and cannot be used is replaced with a reason; and nothing about a project's own parts remakes the one that every project shares. |
| `RackFormal/Workspace.lean` | What a workspace is, of sections 7.1, 8.2 and 8.4 (F22): `decide`, whether a list of members is one, with an order that has dependencies first, or why not; and `unpublished`, the members that a member's publication waits for. |
| `RackFormal/WorkspaceLaws.lean` | Their laws, proved and registered as lungo claims: an accepted workspace's order holds each member once, after all it depends on, so none is in a cycle; its folders and names differ, its SDK is one, and what a member asks of another is given; what a refusal says is so, a cycle's path included; and a publication waits for exactly the members it uses that are not published. |
| `RackFormal/Terminal.lean` | How a command speaks and to whom, of section 8.1: `canAsk`, whether a person is there to answer; `form`, whether its progress is a live view, lines, records or nothing, or which flags cannot be followed; `settle`, what is done about a value the command line leaves out; `worthTelling`, when a step's progress is told again; `colour`, whether a stream is coloured; `interrupt`, what Ctrl-C does; and `outcome`, whether the command then succeeded, failed or was cancelled. |
| `RackFormal/TerminalLaws.lean` | Their laws, proved and registered as lungo claims: only a person at a terminal is asked, never with `--json` or `--no-input`, in CI or in the background; a live view is drawn only where one can be; `--json` gives records or the answer, and nothing else does; only the one way there is, where it may be, is taken unasked; a step is told of no more often than it may be, unless `-v` asks for each thing it works on, and never goes silent for longer; what a program reads is never coloured; the first interrupt cancels and every later one ends rack at once; and only interrupted, unfinished work is reported cancelled. |
| `RackFormal/Proofs.lean` | rack's decisions about reusing proof results, of sections 7.6 and 12 (S05, F24): `reuse`, which runs may take kept results and which may add to them; `decideRecord`, what becomes of a record in the store; `decideImport`, whether a file's results are taken; and `budget` and `kept`, how much the store holds and what gives way. |
| `RackFormal/ProofsLaws.lean` | Their laws, proved and registered as lungo claims: `rack verify` and the check of a release take no result; a run in which a project's code runs adds none; a run is given only records that are whole, unharmed and under their own key; an import is taken only when every record in it is good, and a refusal names one that is not; and the store leaves the room that rack needs, and drops nothing that had room. |

| `RackFormal/Index.lean` | The index of cans of sections 8.4 and 8.5: `plan`, what a run does so that the registry has what the index says; `permit`, whether a pull request may change a can's entry; and `next`, what is done next about one. |
| `RackFormal/IndexLaws.lean` | Their laws, proved and registered as lungo claims: doing a plan makes the registry agree with the index, one that agrees has nothing done to it, a published version keeps its source and stays revoked once it is, only what is new is published and as its owner's, and nobody changes another's entry except a maintainer who withdraws a version; a can is built only once its entry passed and a maintainer approved it as it stands, and is ready to merge only once built. |


rack follows the model by hand, definition by definition, in the same order of
checks: `crates/trust` mirrors `decide`, `step`, `usable` and `old`, `crates/publish`'s
`step` the ledger's `apply` and its `plan`, `permit` and `next` the index's, `crates/sdk` the store's steps, `crates/project`
`decideFresh`, `decideGenerated`, the check's `decide`, the decisions about proof results and the workspace's `decide` and `unpublished`, `crates/registry` `wanted`, and `crates/release` `start`, `tell` and
`decideUpdate`, and `crates/terminal` the decisions about showing a command. A defect is
fixed in the model first, then in the Rust that follows it. The `rack` executable
links no Lean code and no lungo runtime.

`tests/model` holds the proof that the two agree. Its build script compiles this
project and has lungo generate a Rust package from it, refusing a decision that no
proved claim covers. The tests run `crates/trust` and the model on every T02 case
and on 20,000 generated cases, `crates/publish` and the model on every refusal, at
the 500-release capacity and on 2,000 random sequences of 40 ledger events,
`crates/publish` and the model on 20,000 random pairs of an index and a registry and every combination of a pull request's facts,
`crates/sdk` and the model on 2,000 random sequences of installs, removals and
default changes from random stores, `crates/project` and the model on every
combination of a lock's facts with two members', of the generated files' states, of the facts of a check's parts and of a kept or imported proof result,
and on 6,000 random lists of members,
`crates/registry` and the model on 3,000 random lists of requested versions, and
`crates/release` and the model under every setting on 300 random states, times and
versions each, and `crates/terminal` and the model on every combination of flags and of what a stream is.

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
