# rack

rack is a community-made package manager and build tool for [Rattle](https://rattlerack.com/docs/explanation/what-is-rattle), Anthropic's
research language for programs with checked proofs. With it come a prebuilt, pinned Rattle toolchain, a registry of Rattle crates, and Bazel
builds that check your proofs.

**[Install Rattle on Linux and macOS](https://rattlerack.com/install)** · [Tutorial](https://rattlerack.com/docs/tutorials/first-program) ·
[Rattle crates](https://rattlerack.com/cans) · [Documentation](https://rattlerack.com/docs)

A **can**, short for rattle can, is a Rattle crate published in rack's registry: its source,
specifications and proofs, in one archive that never changes. The registry checks every proof
before it publishes one, and `rack verify` checks them all again on your machine.

> **Warning: experimental research software.** Rattle is an experimental
> research language and toolchain. Its upstream is a research preview that is
> not maintained and does not accept contributions, and its maintainers caution
> against production use and against running untrusted code. RattleRack
> distributes that research toolchain as it is: it does not make Rattle
> production-safe, repairs no upstream proof holes, and gives no production
> guarantee.

> **Not affiliated.** RattleRack is independent, community-operated tooling. It
> is not affiliated with or endorsed by Rattle's authors: it is not an
> Anthropic product, and its registry is not an official Rattle registry.

## Documentation

[docs/](docs/README.md) is the documentation for those who use rack, which [rattlerack.com](https://rattlerack.com/docs) shows.

- Tutorials: [a Rattle tutorial for your first program](docs/tutorials/first-program.md), [examples](docs/tutorials/examples.md)
- How-to guides: [install Rattle on Linux and macOS](docs/how-to/install-rack.md),
  [check, test and release Rattle code](docs/how-to/everyday-work.md),
  [work on several projects in one repository](docs/how-to/use-a-workspace.md),
  [build offline and on another host](docs/how-to/build-offline.md),
  [publish a Rattle crate](docs/how-to/publish-a-can.md),
  [check proofs in GitHub Actions](docs/how-to/check-in-github-actions.md),
  [set up VS Code or Neovim](docs/how-to/use-an-editor.md),
  [write Rattle with an AI agent](docs/how-to/work-with-an-ai-agent.md),
  [fix build, proof and install errors](docs/how-to/troubleshoot.md)
- Reference: [rack commands](docs/reference/cli.md), [platforms and limits](docs/reference/release.md),
  [the registry of Rattle crates](docs/reference/registry.md), [Rattle error messages](docs/reference/rattle-errors.md)
- Explanation: [what Rattle is](docs/explanation/what-is-rattle.md), [Rattle for Rust programmers](docs/explanation/rattle-for-rust-programmers.md),
  [a package manager for Rattle](docs/explanation/package-manager.md), [Rattle, Verus and Lean](docs/explanation/rattle-verus-lean.md),
  [what a Rattle proof means](docs/explanation/trust-and-proofs.md)

## Layout

| Path | Contents |
|---|---|
| `crates/failure` | rack's failure codes and their exit statuses |
| `crates/progress` | What a command reports while it works: its steps, how far each is, notes and warnings |
| `crates/terminal` | How rack speaks to a person: the live view, lines, questions, colours and marks, and what Ctrl-C does |
| `crates/schema` | The manifest's TOML, strict JSON, its RFC 8785 canonical form, and every document that rack and its registry exchange |
| `crates/source` | What rack reads in Rattle and AnTT source without the compiler: its tokens, whether a crate may have tests, a crate's items with their contracts and documentation, and which item a name leads to |
| `crates/doc` | The reference pages of crates, drawn from their source: the files of `rack doc`, and what `rack registry reference` writes, with their stylesheet and fonts |
| `crates/project` | Advisory transaction locks, atomic file replacement and private state directories; a project's rack.toml and rack.lock, its generated MODULE.bazel and BUILD.bazel with their seals, the freshness and regeneration decisions, rack init, the skills of an AI agent that rack skills writes, and the project's transactions |
| `crates/trust` | Signed catalog verification, the acceptance decision, the use policy, and the trust state |
| `crates/transport` | HTTPS fetches under a host policy, the content-addressed archive cache with holds and pruning, and safe archive extraction |
| `crates/registry` | The Bzlmod index registry of a catalog's releases, discovery under the use policy, the check of Bazel's module graph against minimal version selection, and search |
| `crates/bazel` | What confines a command: on Linux the bubblewrap sandbox in a delegated cgroup, with its init and probe; on macOS the system's own sandbox, a disk image of a fixed size, and a watch over the sandbox's processes. Bazel's build, test and module graph, run in it |
| `crates/toolchain` | The toolchain store: install, use, default, remove and list, and rack doctor |
| `crates/licenses` | The texts of the licences a can may use, and whether a LICENSE file is one of them |
| `crates/publish` | A can's archive, the index of cans, the publication policy and the registry's catalog |
| `crates/workflow` | add, remove, toolchain use, lock and update; the frozen fetch, build, test, verify, run and deps in the sandbox; cache prune; the quick check and the state it keeps; can prepare; and the registry build's check |
| `crates/release` | rack's own releases: the release line a build carries, the signed charter and manifest it trusts, the daily check for a newer rack, and rack setup, self update and self uninstall |
| `crates/programs` | The programs that `rack install` puts on PATH: which version and toolchain it takes, what it may replace, when an old version goes, and what is said of a revoked one |
| `crates/lsp` | `rack lsp`: the language server, which marks what `rack check` answers, tells the goals of a function and starts a proof that is missing, and what it runs confined: AnTT for specs and proofs, and the toolchain's `rattle-names` for the types in a file as it is typed |
| `crates/cli` | The `rack` command: every command, its help, flags, questions and `--json` records, and its exit statuses |
| `crates/registrytest` | A registry for tests: a local HTTPS origin, fixture catalogs signed with a key no release trusts, packed archives and a synthetic toolchain |
| `templates/` | The project templates rack init copies |
| `skills/` | The skills that rack skills writes into a project for an AI agent, and how they follow a new toolchain |
| `docs/` | The documentation: a file is a page of rattlerack.com, with its title, description and place in the list at its top |
| `examples/demo` | A program that uses the seed cans, with the files rack generated for it |
| `registry/` | The seed cans |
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
`decideGenerated` and `Rack.Check.decide`, `crates/release` its `Rack.SelfUpdate` decisions, `crates/programs` its `Rack.Programs`, `crates/lsp` its `Rack.Editor` and `Rack.Types` decisions, `crates/source` its `Rack.Names`, and `crates/registry` its `Rack.Project.wanted`, definition
by definition. A defect in them is fixed in the
model first.

## Building and testing

rack builds with [QuickRust](https://github.com/machinefabric/quickrust):

```sh
qrust build
```

on the Rust release `rust-toolchain.toml` names. `rack --version` prints the version
that `version.txt` holds, which every commit raises: a released rack has the version of the commit it was
built from. `crates/cli/toolchain.txt` names the toolchain it ships with, by the file name of the published
archive, which holds the toolchain's version and SHA-256. A build reads that line and fetches nothing, so it needs no
network for it; `rack setup` installs that archive and no other. The line changes when a new toolchain has been published,
to that toolchain's file name: neither part of it is ever made up.

The `rack` executable embeds the registry trust root it is built with, from
`RACK_REGISTRY_ORIGIN` (the registry's HTTPS origin), `RACK_REGISTRY_ID` (its
UUID), `RACK_REGISTRY_KEY` (its Ed25519 public key, standard base64 of the
raw 32 bytes) and `RACK_REGISTRY_REVIEW` (whether it asks for a second person's review of
each can, `required` or `optional`) at build time; a build without them refuses to reach a registry. With it goes
`RACK_TOOLCHAIN_ORIGIN`, the HTTPS origin that serves the toolchains the registry lists. A release also
carries its release line, from the variables `crates/release/src/line.rs` describes; a build
without `RATTLERACK_RELEASE_CHANNEL` is one from source, which has none: it never looks for a
newer rack. The catalog and the cans come from the registry's own host, and toolchains from theirs. A release's
is static, linked with musl.

`qrust test` runs everywhere. The tests that need more are skipped where it is missing, and say
what they need.

The model tests' build script compiles `formal/` with Lean 4.35.0 through elan
(`ELAN_HOME`) and generates the model's Rust package with lungo-build 1.132.0,
the release `formal/lake-manifest.json` pins. A build never fetches the Lean
project's dependencies: materialize them once, from the committed manifest,
with `lake resolve-deps` in `formal/`, with `lake` on the `PATH` (elan puts it in `$ELAN_HOME/bin`).

The sandbox's tests that need a supported host (one that `rack doctor` passes, rack
started as the only process of a delegated cgroup scope) run when
`RACK_SUPPORTED_HOST=1` says the host is one, and those that build with Bazel need
`RACK_TEST_TOOLCHAIN`, an unpacked toolchain folder, too.

The end-to-end gates run a `rack` that `RACK_E2E_RACK` names, built with the fixture registry's trust
root and release line (`crates/registrytest`). `consumer_over_https` and `rack_updates_itself_over_https` also
need the fixture origin's names mapped to the
loopback, whose port 443 the user may bind; the others also need a supported host, `RACK_E2E_ARCHIVE`, the
toolchain archive, and `XDG_RUNTIME_DIR`, for the delegated scope each rack command runs in. `measures` holds
the size and speed of rack to their budgets.

## License

RattleRack is licensed under the [Apache License, Version 2.0](LICENSE). See
[NOTICE](NOTICE).
