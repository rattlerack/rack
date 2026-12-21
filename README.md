# rack

rack is the CLI of RattleRack: a developer
distribution for the Rattle language. RattleRack's home page is
<https://rattlerack.com>.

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
| `crates/project` | Advisory transaction locks, atomic file replacement and private state directories |
| `crates/trust` | Signed catalog verification, the acceptance decision, the use policy, and the trust state |
| `formal/` | The Lean model of rack's decisions; its README describes it |
| `tests/model` | rack's decisions checked against that model, through the Rust package lungo generates from it |
| `testdata/` | Documents, signed catalogs and project files, with the bytes and outcomes rack's tests expect of them; its README describes them |

`crates/trust` follows the model's `Rack.Catalog.decide`, `step` and `usable`
definition by definition. A defect in them is fixed in the model first.

## Building and testing

rack builds with [QuickRust](https://github.com/machinefabric/quickrust):

```sh
qrust build
```

The model tests' build script compiles `formal/` with Lean 4.35.0 through elan
(`ELAN_HOME`) and generates the model's Rust package with lungo-build 1.132.0,
the release `formal/lake-manifest.json` pins. A build never fetches the Lean
project's dependencies: materialize them once, from the committed manifest,
with `lake resolve-deps` in `formal/`.

## License

RattleRack is licensed under the [Apache License, Version 2.0](LICENSE). See
[NOTICE](NOTICE).
