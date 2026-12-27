# {{name}}

A Rattle library crate, made with `rack init {{name}} --kind lib` for Rattle toolchain {{toolchain}}.

- `rack.toml` declares the project: its name, version, toolchain and direct dependencies. Edit it with
  `rack add`, `rack remove`, `rack update` and `rack toolchain use`.
- `rack lock` resolves the dependencies and writes `rack.lock`. Commit both files.
- `MODULE.bazel` and `BUILD.bazel` are generated from `rack.toml`: do not edit them.
- `src/lib.rt` is the crate, `specs/` what its contracts say, and `proofs/` how they are proved.
- `specs/Allows.antt` says what the crate's functions may do beside giving their results: nothing, until you change it.
  A function that uses the heap needs `allocations` there.
- The crate's can holds `rack.toml`, `MODULE.bazel`, `BUILD.bazel`, `LICENSE`, this README and all of
  `src/`, `specs/` and `proofs/`, with `lemmas/` and `NOTICE` if you add them. What else you keep here,
  such as `examples/` or `tools/`, is not in it.
- Publishing needs the `description`, `homepage` and `license` in `rack.toml`: replace the first two
  with your own. `LICENSE` must be the text of its licence. Published in rack's registry, the
  crate is a can.

```sh
rack lock      # resolve and lock the dependencies
rack check     # while you edit: find open goals and errors quickly
rack test      # run the tests, with every proof checked
rack verify    # check every proof again from scratch
rack can list  # show what the can holds, and what it does not
rack can prepare --out ../prepared
```

Rattle is experimental research software: a proof is checked by that research toolchain, under the
assumptions the toolchain's proof report states, and is not a production-safety guarantee.
