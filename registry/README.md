# The registry's seed cans

`seeds/` holds the seed cans buzztail, hexbite and tincan 1.0.0, each a library project for SDK 0.1.0 under Apache-2.0.
tincan depends on the other two. Each README gives its API and what is proved. `crates/publish`'s tests record the digest
of each one's archive.

`tests/e2e`'s `seeds_and_the_example` takes these through the whole publication on the real SDK, with a registry and an
index of cans of its own: each seed is committed in a repository, locked and prepared, listed in the index, reviewed,
built with every proof checked and its tests run, uploaded, published and served in a signed snapshot. It then refuses a
can whose proof is false, and runs the example program of `examples/demo` on tincan.
