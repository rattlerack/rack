# Fixtures

Reference documents, signed catalogs and project files, with the bytes and outcomes rack's tests
expect of them. A test that differs from one names the file: a change to a fixture is made on purpose
and reviewed here.

Whatever is signed here for the tests is signed with a test key that no registry trusts: its 32-byte
Ed25519 seed, `seed` below, is every byte 0x01.

## documents/

Documents that `crates/trust/tests/fixtures.rs` and other tests read and write back, each canonical
JSON or, with its newline, a file of it. `sdk-0.1.0-record.json` is an SDK's catalog record.
`altered-snapshot.json` is a signed catalog whose payload was altered after it was signed: its signature
does not hold, and it is kept as that refusal's case.

## graphs/

The module graphs the SDK's Bazel 9.3.1 wrote for the fixture projects: diamond asks for rt_left and
rt_right, cycle for rt_cycle_a, and major for rt_left and rt_major.

## release/

The SDK record of a release candidate, and the trust root of the registry it was made for,
`trust-root.json`.

## signed/

Five catalogs of registry `3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42`: `N.payload.json` is a payload in
RFC 8785 canonical form, and `N.json` its signed envelope. `1`, `2` and `3` are a chain: 1 lists the
SDK alone, 2 adds rt_hex 1.0.0, and 3 yanks it with a reason that is not ASCII. `1-equivocating` is
another sequence 1; `1-other-registry` is 1 for registry `00000000-0000-4000-8000-000000000000`.
The test holds each to its SHA-256. An envelope is what this writes:

```sh
rack registry sign --payload 1.payload.json --key seed --out 1.json
rack registry sign --payload 2.payload.json --key seed --previous 1.json --out 2.json
```

## init/

`demo/` and `rt_example/` are the projects `rack init` makes with SDK 0.1.0:

```sh
rack init demo --kind bin --sdk 0.1.0
rack init rt_example --kind lib --sdk 0.1.0
```

`sdk.json` is the manifest of the SDK they were made with, the synthetic SDK 0.1.0 of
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
