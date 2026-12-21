# The registry's packages

| Folder | Holds |
|---|---|
| `seeds/` | The seed libraries rt_crc32, rt_hex and rt_packet 1.0.0, each a library project for SDK 0.1.0 under Apache-2.0. rt_packet depends on the other two. Each README gives its API and what is proved. |
| `submissions/NAME/VERSION/` | A package's submission as its author's pull request adds it: `source/`, the files packed, and `submission.json`, which `rack package prepare` wrote from `seeds/NAME`. The maintainers add `review.json` when they review it for the published registry. |

`submission.json`'s `lockSha256` names the lock of the registry its author prepared against;
review does not read it. The archive digest, the manifest digest, the author metadata and each
file's digest are the same wherever the source is prepared.

`tests/e2e`'s `seeds_and_the_example` takes these through the whole publication on the real SDK, with a
registry of its own that the test key signs: each seed is locked and prepared and must match its
submission here, reviewed, built with every proof checked and its tests run, uploaded, published
and served in a signed snapshot. It then refuses a package whose proof is false, and runs the
example program of `examples/demo` on rt_packet.
