# {{name}}

A Rattle program, made with `rack init {{name}} --kind bin` for Rattle toolchain {{toolchain}}.

- `rack.toml` declares the project: its name, version, toolchain and direct dependencies. Edit it with
  `rack add`, `rack remove`, `rack update` and `rack toolchain use`.
- `rack lock` resolves the dependencies and writes `rack.lock`. Commit both files.
- `MODULE.bazel` and `BUILD.bazel` are generated from `rack.toml`: do not edit them.
- `src/main.rt` is the program, `specs/` what its contracts say, and `proofs/` how they are proved.

```sh
rack lock      # resolve and lock the dependencies
rack check     # while you edit: find open goals and errors quickly
rack test      # run the tests, with every proof checked
rack build     # build it with every proof checked, and print where it is
rack run       # run it, built first if anything changed
rack verify    # check every proof again from scratch
```

Rattle is experimental research software: a proof is checked by that research toolchain, under the
assumptions the toolchain's proof report states, and is not a production-safety guarantee.
