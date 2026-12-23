# demo

The example program of the developer flow: it frames the ASCII text `Rattle` with
[tincan](../../registry/seeds/tincan), reads the frame back, prints exactly `Rattle` and a
newline, and exits with 0. tincan and the two cans it depends on are not published in a registry yet:
[`tests/e2e`](../../tests/e2e) publishes the three in a registry of its own, and builds and runs this
example from it. With a registry that has them:

```sh
rack init demo --kind bin
cd demo
rack add tincan@1.0.0
rack lock
# Replace src/ and proofs/ with this folder's.
rack test
rack build
rack run
rack verify
```

`rack lock` resolves the transitive graph, tincan with hexbite and buzztail, from the signed
catalog. The contract of `round_trip`, that it gives back exactly the bytes of `Rattle`, is proved
from the contracts and models of the three cans; `main` prints, so it is unconfined and promises
nothing itself.
