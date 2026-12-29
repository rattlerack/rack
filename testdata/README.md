# Fixtures

Reference documents, signed catalogs and project files, with the bytes and outcomes rack's tests
expect of them. A test that differs from one names the file: a change to a fixture is made on purpose
and reviewed here.

Whatever is signed here for the tests is signed with a test key that no registry trusts: its 32-byte
Ed25519 seed, `seed` below, is every byte 0x01.

## check-logs/

What `rack check` kept in check.log with toolchain 0.3.58, of a crate `goals` with the tactic that `rack init` gives and the source in
the `.rt` file: `two-goals`, two goals that are false; `started`, the same once the start of the first one's proof is written;
`loop`, a loop without its invariant, and with no tactic that could try its goals; and `does-not-compile`, `two-goals` with a name that is not there. Each `.json`
is what `rack check --json` gives of the log in `error.details`, for the tests of `rack lsp`.

## documents/

Documents that `crates/trust/tests/fixtures.rs` and other tests read and write back, each canonical
JSON or, with its newline, a file of it. `toolchain-0.1.0-record.json` is a toolchain's catalog record.
`altered-snapshot.json` is a signed catalog whose payload was altered after it was signed: its signature
does not hold, and it is kept as that refusal's case.

## graphs/

Module graphs of the fixture projects, as the toolchain's Bazel 9.3.1 writes them, each can's module as
`can.NAME`: diamond asks for left and right, cycle for cycle_a, and major for left and major.

## proved/

Three cans as the registry publishes them, `NAME.tar.gz` with its proof report `NAME.json`, and `NAME.toml`, a statement of what is proved of each:
shed 0.3.73, whose functions are proved to end and never to panic, and nothing more; crumbs 0.4.91, where some have a contract on their
result; and hexbite 0.6.42, where all have.

## release/

The toolchain record of a release candidate, and the trust root of the registry it was made for,
`trust-root.json`.

## signed/

Five catalogs of registry `3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42`: `N.payload.json` is a payload in
RFC 8785 canonical form, and `N.json` its signed envelope. `1`, `2` and `3` are a chain: 1 lists the
toolchain alone, 2 adds hexbite 1.0.0, and 3 yanks it with a reason that is not ASCII. `1-equivocating` is
another sequence 1; `1-other-registry` is 1 for registry `00000000-0000-4000-8000-000000000000`.
The test holds each to its SHA-256. An envelope is what this writes:

```sh
rack registry sign --payload 1.payload.json --key seed --out 1.json
rack registry sign --payload 2.payload.json --key seed --previous 1.json --out 2.json
```

## init/

`demo/` and `example/` are the projects `rack init` makes with toolchain 0.1.0:

```sh
rack init demo --kind bin --toolchain 0.1.0
rack init example --kind lib --toolchain 0.1.0
```

`toolchain.json` is the manifest of the toolchain they were made with, the synthetic toolchain 0.1.0 of
`crates/registrytest`. No lock is kept here: `crates/project/tests/fixtures.rs` builds one from the
projects' own digests, and checks that rack accepts the project as fresh.

## cli/

What `rack` does for each line of `cases`: every command's help and the invalid invocations of each,
with and without `--json`, all of which end before rack reads any state or reaches the network.
`NNN.exit`, `NNN.stdout` and `NNN.stderr` are the exit status and output of line NNN, recorded by:

```sh
./make.sh PATH/TO/rack SCRATCH
```

`make.sh` runs each line in an empty environment (`PATH=/usr/bin:/bin` and a fresh `HOME`) from an
empty folder. `crates/cli`'s tests require the same three for each line, byte for byte.

## publish/

A registry of the seed cans: `ledger/` holds its five events, `snapshot-N/` the payload
of its snapshot N, and `N.json` that snapshot's signed envelope. The ledger adds toolchain 0.1.0
(`release/`) and publishes the three seeds of `registry/seeds/`, each from a repository of its own that an index lists, at fixed commits and
times; snapshot 1 is taken; hexbite 1.0.0 is yanked; and snapshot 2 is taken. With `$S` a scratch folder:

```sh
cargo run -p rack-publish --example seed_registry $S publish
rack registry snapshot --repo $S/repo --sequence 1 --out $S/1
rack registry sign --payload $S/1/payload.json --key seed \
  --out $S/repo/release/catalog-state/snapshots/1.json
cargo run -p rack-publish --example seed_registry $S yank
rack registry snapshot --repo $S/repo --sequence 2 --out $S/2
rack registry sign --payload $S/2/payload.json --key seed \
  --previous $S/repo/release/catalog-state/snapshots/1.json \
  --out $S/repo/release/catalog-state/snapshots/2.json
```

`crates/publish/tests/fixtures.rs` publishes the seeds again and requires the same ledger, payloads,
envelopes and release records at the same times, byte for byte.
