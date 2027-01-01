# rack

rack is a community-made package manager and build tool for [Rattle](https://rattlerack.com/docs/explanation/what-is-rattle) on Mac and Linux,
Anthropic's research language for programs with checked proofs. With it come a prebuilt, pinned Rattle toolchain, a registry of Rattle crates, and Bazel
builds that check your proofs.

## Install

### On a Mac

On a Mac with Apple silicon and macOS 27 or later, with [Homebrew](https://brew.sh), which may ask whether to trust
`rattlerack/tap/rack`: press `y`.

```sh
brew install rattlerack/tap/rack
```

```sh
rack setup
```

### On Ubuntu and Debian

On Ubuntu 24.04, Debian 12 or Debian 13, on x86-64. If you are root, leave `sudo` out.

```sh
sudo apt update && sudo apt install -y curl gnupg
```

```sh
curl -fsSL https://release.rattlerack.com/packages/keys/repo-signing-prod.asc \
  | sudo gpg --dearmor -o /usr/share/keyrings/rattlerack.gpg
echo 'deb [signed-by=/usr/share/keyrings/rattlerack.gpg] https://release.rattlerack.com/packages/apt stable main' \
  | sudo tee /etc/apt/sources.list.d/rattlerack.list
sudo apt update && sudo apt install rack
```

```sh
systemctl --user start dbus.socket
rack setup
```

### Your first program

`rack setup` installs the Rattle toolchain, prebuilt. Open a new shell after it, then make, build and run a first program:

```sh
rack init demo --kind bin
cd demo
rack lock
rack build
rack run
```

`rack build` checks the program's proofs before there is an executable. The first build takes about a minute on Linux, and five to
eight minutes on a Mac.

**[Install Rattle on Linux and macOS](https://rattlerack.com/install)** · [Tutorial](https://rattlerack.com/docs/tutorials/first-program) ·
[Rattle crates](https://rattlerack.com/cans) · [Documentation](https://rattlerack.com/docs)

A **can**, short for rattle can, is a Rattle crate published in rack's registry: its source,
specifications and proofs, in one archive that never changes. The registry checks every proof
before it publishes one, and `rack verify` checks them all again on your machine.

> **Experimental research software.** Rattle is a research preview that its authors do not maintain and take no
> contributions to, and they caution against using it in production or on untrusted code. RattleRack distributes it as it is: it
> repairs no upstream proof holes, does not make Rattle production-safe, and gives no production guarantee.

> **Not affiliated with Anthropic.** RattleRack is independent and community-operated, and not endorsed by Rattle's authors. rack is not an
> Anthropic product, and its registry is not an official Rattle registry.

## Documentation

[docs/](docs/README.md) is the documentation for those who use rack, which [rattlerack.com](https://rattlerack.com/docs) shows.

- Tutorials: [a Rattle tutorial for your first program](docs/tutorials/first-program.md), [examples](docs/tutorials/examples.md)
- How-to guides: [install Rattle on Linux and macOS](docs/how-to/install-rack.md),
  [check, test and release Rattle code](docs/how-to/everyday-work.md),
  [read a proof that fails](docs/how-to/read-a-failing-proof.md),
  [prove a loop](docs/how-to/prove-a-loop.md),
  [read and write JSON](docs/how-to/read-and-write-json.md),
  [read files and arguments](docs/how-to/read-files-and-arguments.md),
  [hash and encode data](docs/how-to/hash-and-encode-data.md),
  [write an HTTP server](docs/how-to/write-an-http-server.md),
  [move a Rust crate to Rattle](docs/how-to/move-a-rust-crate.md),
  [work on several projects in one repository](docs/how-to/use-a-workspace.md),
  [build offline and on another host](docs/how-to/build-offline.md),
  [publish a Rattle crate](docs/how-to/publish-a-can.md),
  [check proofs in GitHub Actions](docs/how-to/check-in-github-actions.md),
  [set up VS Code or Neovim](docs/how-to/use-an-editor.md),
  [write Rattle with an AI agent](docs/how-to/work-with-an-ai-agent.md),
  [fix build, proof and install errors](docs/how-to/troubleshoot.md)
- Reference: [rack commands](docs/reference/cli.md), [platforms and limits](docs/reference/release.md),
  [the registry of Rattle crates](docs/reference/registry.md), [Rattle error messages](docs/reference/rattle-errors.md),
  [a Rattle cheatsheet](docs/reference/cheatsheet.md)
- Explanation: [what Rattle is](docs/explanation/what-is-rattle.md), [Rattle for Rust programmers](docs/explanation/rattle-for-rust-programmers.md),
  [a package manager for Rattle](docs/explanation/package-manager.md), [Rattle, Verus and Lean](docs/explanation/rattle-verus-lean.md),
  [what a Rattle proof means](docs/explanation/trust-and-proofs.md)

## Building and testing

[LAYOUT.md](LAYOUT.md) says what each folder of this repository holds.

rack builds with [QuickRust](https://github.com/machinefabric/quickrust):

```sh
qrust build
```

on the Rust release `rust-toolchain.toml` names. `rack --version` prints the version
that `version.txt` holds, which every commit raises: a released rack has the version of the commit it was
built from, and `rack --version --json` names that commit, which `RACK_COMMIT` gives the build. `crates/cli/toolchain.txt` names the toolchain it ships with, by the file name of the published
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
