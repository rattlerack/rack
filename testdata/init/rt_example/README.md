# rt_example

A Rattle library, made with `rack init rt_example --kind lib` for RattleRack SDK 0.1.0.

- `rack.toml` declares the project: its name, version, SDK and direct dependencies. Edit it with
  `rack add`, `rack remove`, `rack update` and `rack sdk use`.
- `rack lock` resolves the dependencies and writes `rack.lock`. Commit both files.
- `MODULE.bazel` and `BUILD.bazel` are generated from `rack.toml`: do not edit them.
- `src/lib.rt` is the library, `specs/` what its contracts say, and `proofs/` how they are proved.
- Publishing needs the `description`, `homepage` and `license` in `rack.toml`: replace the first two
  with your own. `LICENSE` must be the text of its licence. A library is published under a name
  that starts with `rt_`.

```sh
rack lock      # resolve and lock the dependencies
rack test      # run the tests, with every proof checked
rack verify    # check every proof again from scratch
rack package prepare --out ../submission
```

Rattle is experimental research software: a proof is checked by that research toolchain, under the
assumptions the SDK's proof report states, and is not a production-safety guarantee.
