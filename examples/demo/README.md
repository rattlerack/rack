# demo

The example program of the developer flow: it frames the ASCII text `Rattle` with
[rt_packet](../../registry/seeds/rt_packet), reads the frame back, prints exactly `Rattle` and a
newline, and exits with 0.

```sh
rack init demo --kind bin
cd demo
rack add rt_packet@1.0.0
rack lock
# Replace src/ and proofs/ with this folder's.
rack test
rack build
rack run
rack verify
```

`rack lock` resolves the transitive graph, rt_packet with rt_hex and rt_crc32, from the signed
catalog. The contract of `round_trip`, that it gives back exactly the bytes of `Rattle`, is proved
from the contracts and models of the three libraries; `main` prints, so it is unconfined and promises
nothing itself.
