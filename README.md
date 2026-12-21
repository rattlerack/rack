# rack

rack is the CLI of RattleRack, a developer distribution for the Rattle language.
It is written in Rust. RattleRack's home page is <https://rattlerack.com>.

> **Warning: experimental research software.** Rattle is an experimental
> research language and toolchain. Its upstream is a research preview that is
> not maintained and does not accept contributions, and its maintainers caution
> against production use and against running untrusted code. RattleRack
> distributes that research SDK as it is: it does not make Rattle
> production-safe, repairs no upstream proof holes, and gives no production
> guarantee.

> **Not affiliated.** RattleRack is independent, community-operated tooling. It
> is not affiliated with or endorsed by Rattle's authors: it is not an
> Anthropic product, and its registry is not an official Rattle registry.

`version.txt` is the repository's build stamp, which every commit raises; it is
not a product version.

## Layout

| Path | Contents |
|---|---|
| `crates/failure` | The failure codes of specification section 8.1 and their exit statuses |
| `crates/schema` | Strict JSON, its RFC 8785 canonical form, and every document of sections 7 and 8 |
| `crates/project` | Advisory transaction locks, atomic file replacement and private state directories; a project's rack.json and rack.lock, its generated MODULE.bazel and BUILD.bazel with their seals, the freshness and regeneration decisions, rack init, and the project's transactions |
| `crates/trust` | Signed catalog verification, the acceptance decision, the use policy, and the trust state |
| `crates/transport` | HTTPS fetches under a host policy, the content-addressed archive cache with holds and pruning, and safe archive extraction |
| `crates/registry` | The Bzlmod index registry of a catalog's releases, discovery under the use policy, the check of Bazel's module graph against minimal version selection, and search |
| `crates/bazel` | The confined bubblewrap sandbox in a delegated cgroup, its init and probe, and Bazel's build, test and module graph run in it |
| `crates/sdk` | The SDK store: install, use, default, remove and list, and rack doctor |
| `crates/licenses` | The texts of the licences a published library may use, and whether a LICENSE file is one of them |
| `crates/publish` | A package's canonical archive and submission, the publication policy, the registry's ledger and catalog state, review, the checked build, publication, signed catalog snapshots and the static site |
| `crates/workflow` | add, remove, sdk use, lock and update; the frozen fetch, build, test, verify, run and deps in the sandbox; cache prune; package prepare; and the registry build's check |
| `crates/cli` | The `rack` command: every command, its help, flags and `--json` results, and its exit statuses |
| `crates/registrytest` | A registry for tests: a local HTTPS origin, fixture catalogs signed with a key no release trusts, packed archives and a synthetic SDK |
| `templates/` | The project templates rack init copies |
| `formal/` | The Lean model of rack's decisions; its README describes it |
| `tests/model` | rack's decisions checked against that model, through the Rust package lungo generates from it |
| `testdata/` | Documents, signed catalogs and project files, with the bytes and outcomes rack's tests expect of them; its README describes them |

`crates/trust` follows the model's `Rack.Catalog.decide`, `step` and `usable`,
`crates/publish` its `Rack.Ledger.apply`, `crates/sdk` its `Rack.SdkStore`
decisions, `crates/project` its `Rack.Project.decideFresh` and
`decideGenerated`, and `crates/registry` its `Rack.Project.wanted`, definition
by definition. A defect in them is fixed in the
model first.

## Building and testing

rack builds with [QuickRust](https://github.com/machinefabric/quickrust):

```sh
qrust build
```

The `rack` executable embeds the registry trust root it is built with, from
`RACK_REGISTRY_ORIGIN` (the registry's HTTPS origin), `RACK_REGISTRY_ID` (its
UUID) and `RACK_REGISTRY_KEY` (its Ed25519 public key, standard base64 of the
raw 32 bytes) at build time; a build without them refuses to reach a registry.

The model tests' build script compiles `formal/` with Lean 4.35.0 through elan
(`ELAN_HOME`) and generates the model's Rust package with lungo-build 1.132.0,
the release `formal/lake-manifest.json` pins. A build never fetches the Lean
project's dependencies: materialize them once, from the committed manifest,
with `lake resolve-deps` in `formal/`.

The sandbox's tests that need a supported host (Ubuntu 24.04 with bubblewrap, rack
started as the only process of a delegated cgroup scope) run when
`RACK_SUPPORTED_HOST=1` says the host is one, and those that build with Bazel need
`RACK_TEST_SDK`, an unpacked SDK folder, too; elsewhere they are skipped.

## License

RattleRack is licensed under the [Apache License, Version 2.0](LICENSE). See
[NOTICE](NOTICE).
