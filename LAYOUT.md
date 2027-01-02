# What rack's repository holds

| Path | Contents |
|---|---|
| `crates/failure` | rack's failure codes and their exit statuses |
| `crates/progress` | What a command reports while it works: its steps, how far each is, notes and warnings |
| `crates/terminal` | How rack speaks to a person: the live view, lines, questions, colours and marks, and what Ctrl-C does |
| `crates/schema` | The manifest's TOML, strict JSON, its RFC 8785 canonical form, and every document that rack and its registry exchange |
| `crates/source` | What rack reads in Rattle and AnTT source without the compiler: its tokens, whether a crate may have tests, a crate's items with their contracts and documentation, which item a name leads to, and what the source says is proved; and the calls in a BUILD.bazel |
| `crates/doc` | The reference pages of crates, drawn from their source: the files of `rack doc`, and what `rack registry reference` writes, with their stylesheet and fonts |
| `crates/project` | Advisory transaction locks, atomic file replacement and private state directories; a project's rack.toml and rack.lock, its generated MODULE.bazel and BUILD.bazel with their seals, the freshness and regeneration decisions, all that can be said to Rattle's rules of a crate with what rack does of each, and what an author's own BUILD.bazel says beyond rack.toml, rack init, the skills of an AI agent that rack skills writes, and the project's transactions |
| `crates/trust` | Signed catalog verification, the acceptance decision, the use policy, and the trust state |
| `crates/transport` | HTTPS fetches under a host policy, the content-addressed archive cache with holds and pruning, and safe archive extraction |
| `crates/registry` | The Bzlmod index registry of a catalog's releases, discovery under the use policy, minimal version selection, the check that Bazel's module graph is the one selected, and search |
| `crates/bazel` | What confines a command: on Linux the bubblewrap sandbox in a delegated cgroup, with its init and probe; on macOS the system's own sandbox, a disk image for its files, and a watch over the sandbox's processes. Bazel's build, test and module graph, run in it |
| `crates/toolchain` | The toolchain store: install, use, default, remove and list, and rack doctor |
| `crates/licenses` | The licences a can may be under, whether its licence files are their texts, and what a licence asks; `examples/spdx.rs` makes its table from SPDX's list |
| `crates/publish` | A can's archive, the index of cans, the publication policy, the registry's catalog, and what is proved of a release, as its page says it |
| `crates/workflow` | add, remove, toolchain use, lock and update; the frozen fetch, build, test, verify, run and deps in the sandbox; the build scripts, which run outside it; cache prune; the quick check and the state it keeps; can prepare; and the registry's build and tests of a can |
| `crates/release` | rack's own releases: the release line a build carries, the signed charter and manifest it trusts, the daily check for a newer rack, and rack setup, self update and self uninstall |
| `crates/programs` | The programs that `rack install` puts on PATH: which version and toolchain it takes, what it may replace, when an old version goes, and what is said of a revoked one |
| `crates/lsp` | `rack lsp`: the language server, which marks what `rack check` answers, tells the goals of a function and starts a proof that is missing, and what it runs confined: AnTT for specs and proofs, and the toolchain's `rattle-names` for the types in a file as it is typed |
| `crates/cli` | The `rack` command: every command, its help, flags, questions and `--json` records, and its exit statuses |
| `crates/registrytest` | A registry for tests: a local HTTPS origin, fixture catalogs signed with a key no release trusts, packed archives and a synthetic toolchain |
| `templates/` | The project templates rack init copies |
| `skills/` | The skills that rack skills writes into a project for an AI agent, and how they follow a new toolchain |
| `docs/` | The documentation: a file is a page of rattlerack.com, with its title, description and place in the list at its top |
| `examples/demo` | A program that uses the seed cans, with the files rack generated for it |
| `registry/` | The seed cans, and in `search/` the other names of things that a search knows, with the cases that it is tested on |
| `formal/` | The Lean model of rack's decisions; its README describes it |
| `editors/vscode` | The VS Code extension, `BahramJoharshamshiri.rattlerack` on the Marketplace: colors, the client of `rack lsp` and its goal panel. `npm ci`, then `npm test` for the grammars and the panel's page, `npm run test:host` for the extension in a real VS Code, and `npm run package` for its one file, `rack.vsix`: the same bytes each time from one commit, with the version that `version.txt` holds |
| `tests/model` | rack's decisions checked against that model, through the Rust package lungo generates from it |
| `tests/journeys` | rack played on a terminal the tests read, on a scripted registry and sandbox |
| `tests/e2e` | The end-to-end gates: the built `rack` against a signed registry over HTTPS, and with the real toolchain on a supported host |
| `tests/fuzz` | The fuzz targets, a Cargo workspace of their own |
| `tests/generated-seals-test.sh` | The seal of every committed file that rack generated |
| `tests/toolchain`, `tests/sandbox` | The crates and the malicious build step that the sandbox's tests and the end-to-end gates build |
| `testdata/` | Documents, signed catalogs and project files, with the bytes and outcomes rack's tests expect of them; its README describes them |

`crates/trust` follows the model's `Rack.Catalog.decide`, `step`, `usable` and `old`,
`crates/publish` its `Rack.Ledger.apply`, `crates/toolchain` its `Rack.ToolchainStore`
decisions, `crates/project` its `Rack.Project.decideFresh` and
`decideGenerated` and `Rack.Check.decide` and its `Rack.Scripts`, `Rack.Links` and `Rack.BuildFile`, `crates/release` its `Rack.SelfUpdate` decisions, `crates/programs` its `Rack.Programs`, `crates/lsp` its `Rack.Editor` and `Rack.Types` decisions, `crates/source` its `Rack.Names`, and `crates/registry` its `Rack.Project.wanted`, definition
by definition. A defect in them is fixed in the
model first.
