# The formal model

A Lake project holding the decisions rack makes that a state machine or a
policy governs, written and proved in Lean, with lungo's Lean library.

| Module | Contents |
|---|---|
| `RackFormal/Catalog.lean` | The catalog-acceptance decision of specification sections 7.4 and 12 (S03), `decide` and `step`, and the use policy for yanked and revoked records (F15), `usable`. |
| `RackFormal/CatalogLaws.lean` | Their laws, proved and registered as lungo claims. Its namesake section lists each. |
| `RackFormal/Ledger.lean` | The registry's catalog state of sections 7.3, 7.4, 8.5 and 9 (F14, F15): the ledger of SDKs, releases and owners, and `apply`, the step each maintainer's event takes: add, yank, restore or revoke an SDK or release, publish, add a checked SDK to a release, and transfer an owner. |
| `RackFormal/LedgerLaws.lean` | Its laws, proved and registered as lungo claims: every accepted event keeps the ledger well formed and breaks nothing a client checks of a newer catalog (`Rack.Catalog.preservationBreak`), no version is published twice, only a package's owner publishes it, a publication needs an active SDK and usable dependencies, and the ledger stays within 500 releases. |
| `RackFormal/SdkStore.lean` | The SDK store's decisions of sections 7.6, 8.2 and 9 (F04): `install`, `remove` and `setDefault`, with `decideInstall`, `decideRemove` and `decideDefault`. |
| `RackFormal/SdkStoreLaws.lean` | Their laws, proved and registered as lungo claims: every step keeps the default SDK installed, no install gives an installed id another archive, a refused or failed step changes nothing, and no removal touches the default, an SDK in use, or any other SDK. |
| `RackFormal/Project.lean` | A project's decisions of sections 7.5, 8.2 and 8.3 (F07, F09): `decideFresh`, whether a frozen operation may use the lock; `decideGenerated`, what rack lock does with the generated files; and `wanted`, minimal version selection's choice for a package, which rack checks Bazel's graph against. |
| `RackFormal/ProjectLaws.lean` | Their laws, proved and registered as lungo claims: a lock is fresh exactly when everything it pins matches, a hand edit is reported as one, rack lock never overwrites a hand-edited file unless told to and then keeps a copy, and the version picked for a package is a requested one no smaller than any request. |

rack follows the model by hand, definition by definition, in the same order of
checks. A defect is fixed in the model first. rack's binary links no Lean code
and no lungo runtime.

`tests/model` checks that the two agree, on every case of the model's decisions
and on generated ones.

## Building

The toolchain is the one `lean-toolchain` names (Lean 4.35.0), through elan;
lungo's library is pinned in `lake-manifest.json` at lungo 1.132.0.

```sh
lake build                          # elaborate the model and check every proof
```
