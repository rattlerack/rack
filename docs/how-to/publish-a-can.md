---
title: Submit a crate
description: Name a Rattle crate, prepare it, and open a pull request to have it in the registry.
order: 5
---

This guide is for the author of a library crate: naming it, getting it ready for the registry, submitting it, and withdrawing a version.
Published there, the crate is a **can**: its source, specifications and proofs, in one
archive that never changes, which anyone adds to a project with `rack add NAME`.

You need rack with its toolchain, on [a host that has what a build needs](../reference/release.md#supported-platform):
[Install rack and the Rattle toolchain](install-rack.md). `rack search` and `rack can list` work elsewhere too;
`rack lock` and `rack can prepare` do not.

A library can be published when:

- its name is free: not [already taken](../reference/cli.md#names-already-taken) by Rattle, the toolchain or rack, and
  nobody else owns it;
- it uses one of the licences Apache-2.0, MIT, BSD-2-Clause, BSD-3-Clause,
  ISC or Zlib, and its `LICENSE` file is that licence's text;
- its Bazel files are the ones rack generates: no hand-written rule, hook,
  foreign dependency, unproved module or axiom;
- no file under `src/` says the word `extern`, not even in a comment or a string;
- rack can read its items for [its reference](#read-its-reference): `rack doc` shows that it can, or names the file, the line and why;
- its can holds only [the files a can may have](#know-what-the-can-holds), every
  one regular, not executable, not hidden and text;
- every dependency's minimum version is published and checked with the toolchain
  the library selects.

## Name it

Give the can a word of its own. A name that plays on snakes, rattles or cans fits well where there is one:
`hexbite` writes bytes in hexadecimal, `buzztail` warns when bytes have changed, and `tincan` carries a message,
as a tin-can telephone does. It need not say what the can does, since the description says that.

- Use a lowercase letter, then lowercase letters, digits and `_`, at most 48 in all, the last not `_`.
- Choose a word people can say and spell. It is what they type in `rack add`, and in code, as in
  `hexbite::encode`.
- Look for it first with `rack search`, and avoid one that a reader could take for another can's.

A can keeps its name for good. To see whether a name is taken, make a project with it: `rack init NAME --kind lib`
refuses one that Rattle, the toolchain or rack has, and says whose it is.

## Describe it

In `rack.toml`, fill in a description of one to 256 characters, the
library's HTTPS homepage and its licence's SPDX identifier:

```toml
description = "Hexadecimal encoding and decoding of bytes"
homepage = "https://example.org/snakebyte"
license = "Apache-2.0"
```

Say plainly in the description what the can does, in the words someone would search for. `rack search` looks in
names and descriptions, so `rack search hexadecimal` finds this one, whatever it is called.

A project that is not published may leave the three out. They are part of the
manifest the lock names, so run `rack lock` after you change one.

If computing the crate's constants takes another crate's code or layout, its `rack.toml` also has `const-eval = true`:
[Use another crate in a constant](everyday-work.md#use-another-crate-in-a-constant). The crate carries the setting,
and a project that depends on it declares nothing.

Make sure `LICENSE` is the full text of that licence, and add `NOTICE` if the
licence requires one, or if the can holds something made from another's work, such as tables made from Unicode's
files. It goes beside `rack.toml`: one at the root of a repository that holds the can in a subfolder is not in
the can, and rack reminds you of it.

## Write its README

Once the can is published, its page on [rattlerack.com](https://rattlerack.com/cans) shows its `README.md`. Write it for the person who
finds the can there and decides whether to use it:

- Say what the can does, how to add it, with `rack add NAME`, and show a first use.
- Leave out what is true only before it is published, such as that it is not in the registry yet, or how to take it from your
  repository meanwhile.
- Leave out the can's own version: the page shows it.

The README is part of the can, so each version keeps the one it was published with. A correction reaches the page with the can's next
version.

## Know what the can holds

The library's folder can be the root of its repository, with other files beside it. rack decides by name what
is the can's:

| In the can | |
|---|---|
| `rack.toml`, `MODULE.bazel`, `BUILD.bazel`, `LICENSE` | always |
| `README.md`, `NOTICE` | if they are there |
| `src/` | Rattle source: only `.rt` and `.rs` files |
| `specs/`, `proofs/`, `lemmas/` | AnTT: only `.antt` files |

Nothing else beside `rack.toml` is in it: not `rack.lock`, and not folders such as `conformance/`, `examples/`
or `tools/`. There is no setting that adds or removes a file. `rack build` and `rack test` read no other file
either, so a library that builds has all its source in its can.

See what goes in and what does not:

```sh
rack can list
```

```text
snakebyte@1.0.0 holds:
  BUILD.bazel
  LICENSE
  MODULE.bazel
  README.md
  proofs/Lib.antt
  rack.toml
  specs/Allows.antt
  specs/Lib.antt
  src/lib.rt
not in the can:
  .gitignore
  conformance/
  rack.lock
```

It fails, naming the file, when one that the can needs is missing, or when one in the can's folders is of a
kind that a can may not hold.

In a git repository, commit the can's files before you prepare it. rack packs them only if each is byte for
byte what the commit has, so that the commit gives the same can on every machine; `rack can list` names those
that are not. If line endings are the difference, git converted them: set `core.autocrlf` to `false` and check
the files out again. The files beside the can may have changes.

## Read its reference

A can has a reference on [rattlerack.com](https://rattlerack.com/cans), made from its source: what a user reads first. Read it here before
you publish:

```sh
rack doc --open
```

Look for an item that has no documentation, one that need not be public, and a contract that a reader cannot follow without
the definitions in `specs/`: each name after `specs.` is a link to them. The comments are Markdown, in which HTML is shown as
text and an image as a link. A relative link leads to a file of the crate here, and to that file in your repository once the can is
published.

## Say what its functions may do

A contract says what a function gives. `specs/Allows.antt` says what the crate's functions may do besides: use the heap, for
example, or call the system. Without that file Rattle takes them as able to do anything, so a crate that proves such limits
of its own cannot call them, and nothing in your own build shows it.

`rack init` writes the file for a new library, with the least there is:

```antt
from Prim.Native.String use String
from RattleDescriptions.Mode use Allowance, allocations, no_more, unrestricted
from std.List use List, [], ◌∷◌

abbrev pub allowances {𝓁} : List (String × Allowance {𝓁})
allowances = [
  ("", no_more),
]
```

The line `("", no_more)` is for every function of the crate. One that does more, such as a first function that makes a `Vec`,
then has an open goal whose name ends in `-effects`:

```text
error: a proof does not check: //:snakebyte.tests (RattleTheorem)
  error: `thrice` has goals that its tactic doesn't prove
    --> src/lib.rt:27:1
    not proved at line 28: DoesNoOther (vec-from_elem-allows …) (thrice-allows this-call args.value)
      goal vec!from_elem-effects
```

Its contract is not at fault. Line 28 does more than the file allows, so change the word in the file's line `("", no_more)`:

| Write | For functions that |
|---|---|
| `no_more` | do nothing besides |
| `allocations` | use the heap |
| `unrestricted` | may do anything |

Give the least that builds. A line of its own gives a module or a function another allowance, and the longest path that a
function is in decides: with `("", no_more)` and `("text", allocations)`, only the functions of the module `text` use the heap.

A library that has no such file yet takes the one above, and the line `pub mod Allows` in `specs/Lib.antt`, above its imports.
`rack can prepare` warns when the file is missing. If your functions may do anything, write `("", unrestricted)`: that tells
your users so, and rack says no more of it. The [reference](../reference/registry.md#what-a-cans-functions-may-do) has the
other allowances.

## Decide on tests

A can needs no tests: the registry checks every proof, and the can's page says openly when there are no tests. A test still shows a
reader how the library is used, and that its contracts say what you meant. If yours has none, tell its users that they need a rack
newer than 0.130.5387: older ones refuse a can [without tests](../reference/cli.md#a-project-without-tests).

## Prepare it

The library must be in a public repository on GitHub, at its root or in a folder. Commit its files and push the commit to a
branch or tag of that repository. Then, from the library's folder:

```sh
rack lock
rack can prepare --out ~/prepared
```

`rack lock` writes `rack.lock`, which a fresh clone of a repository that does not keep it lacks. Commit it, though it is not in
the can: whoever clones the repository then builds with the versions you did.

rack checks the lock as `rack build` does, checks the can against the publication policy and the commit, says what it
leaves out, warns when nothing [says what its functions may do](#say-what-its-functions-may-do), builds it with every proof
checked and runs its tests, if it has any, from the lock, and only then writes:

- `~/prepared/version.toml`: the version's table for your pull request;
- `~/prepared/can-NAME-VERSION-SHA256.tar.gz`: the can's archive, to look into. It is not submitted.

The output folder must be new or empty, and outside the library's folder. Choose one outside the repository too, or its files
turn up there as untracked.

The same source always gives the same archive, byte for byte.

## Check it on each push

GitHub can check the library on each push to its default branch and in each pull request, as `rack can prepare` does. Commit `rack.lock`, then add
`.github/workflows/check.yml` to the repository:

```yaml
on:
  push:
    branches: [main]
  pull_request:
  schedule:
    - cron: '23 5 * * 1'
permissions:
  contents: read
jobs:
  check:
    runs-on: ubuntu-24.04
    timeout-minutes: 90
    steps:
      - uses: actions/checkout@v7
      - uses: rattlerack/check-can@VERSION
```

For `main`, put the name of the repository's default branch; any other branch is checked once it has a pull request.
For `VERSION`, put the tag of [its newest release](https://github.com/rattlerack/check-can/releases/latest). A release never changes.

It installs rack and the toolchain that `rack.lock` names, checks every proof, runs the tests, and holds the library to
[the publication policy](../reference/registry.md#the-publication-policy). A goal that is not proved, a contract that the compiler
refuses and a test that fails are shown at their lines in the pull request, up to ten of them. The summary of the run has all that
rack reported, and names the rack and the toolchain that checked.

- **The library is in a folder of the repository**: name the folder.
- **The library is not meant for the registry**: set `for-registry` to `false`. The proofs are checked and the tests run, and nothing
  asks for a licence, a description or a homepage. A program is checked so without the setting.

```yaml
      - uses: rattlerack/check-can@VERSION
        with:
          folder: libs/snakebyte
          for-registry: false
```

What can change between two runs, and what cannot:

- **The toolchain is the one in `rack.lock`.** A pull request that changes the lock is checked with the toolchain it selects, and the
  summary says when that is not the default branch's. Look at such a change before you merge it.
- **rack is always the newest.** A new rack can refuse what an older one took, so a library that passed yesterday can fail today
  without a change of yours. The weekly run, `schedule`, finds that when you do not push. The summary says why it failed, and links to what
  to do.
- **Only the toolchain's archive is kept between runs**, from a push to the default branch, and rack checks it each time. No proof
  result is kept, so no run rests on what another one, or somebody else's pull request, says it proved.

Keep the event `pull_request`, and do not put `pull_request_target` in its place: that one runs a stranger's code with your
repository's rights. The repository has to be public, since GitHub's machines for private ones have less memory than a build needs.

## Submit it

Open a pull request on [github.com/rattlerack/cans](https://github.com/rattlerack/cans), using its template. It adds or changes
one file, `cans/NAME.toml`. Your source stays in your own repository.

- **A new can**: add the file, with your GitHub login and its numeric id
  (`gh api user --jq .id` prints yours), then the table from `version.toml`:

  ```toml
  schema = 1
  owner = "alice"
  owner-id = 583231

  [[version]]
  version = "1.0.0"
  repository = "https://github.com/alice/snakebyte"
  folder = "."
  commit = "0123456789abcdef0123456789abcdef01234567"
  sha256 = "4b52f8c5625efd35df9eccce8522303420645ad77da94f168db847c5a6f9cf10"
  ```

- **A new version**: add its table at the end of the file.

Once it is merged by the community, the crate is available in the registry: anyone adds it with `rack add NAME`.

## Publish a library whose repository has no packaging files

An author may want the repository to stay plain Bazel, with no `rack.toml` and no generated files in it. The library is then published by a
[recipe](../reference/registry.md#recipes): its `rack.toml`, which lies in the index of cans beside the entry. Its author can write
one, and so can anyone else to whom the author has agreed.

1. Clone the author's repository, and check out the release's tag.
2. Write the recipe in your fork of [rattlerack/cans](https://github.com/rattlerack/cans), as `recipes/NAME/VERSION.toml`:

   ```toml
   schema = 1
   name = "snakebyte"
   kind = "lib"
   version = "1.0.0"
   toolchain = "0.3.58"
   description = "Hexadecimal encoding and decoding of bytes"
   homepage = "https://github.com/alice/snakebyte"
   license = "Apache-2.0"
   ```

   Give the version that the author gave the release. The description and the homepage say what the author says of the library, and the licence is
   the one whose text is in the author's `LICENSE`.
3. In the library's folder of the clone, see what the can holds, then prepare it:

   ```sh
   rack can list --recipe ~/cans/recipes/snakebyte/1.0.0.toml
   rack can prepare --recipe ~/cans/recipes/snakebyte/1.0.0.toml --out ~/prepared
   ```

   `LICENSE` and `NOTICE` are taken from the root of the repository when the library's folder has none, and `rack can list` says so of each.
   The author's own Bazel files are left out, and nothing is written in the clone.
4. Add the table from `~/prepared/version.toml` to `cans/NAME.toml`, and open one pull request with the entry and the recipe. The `owner` of the
   entry is the author, whoever opens it.

A new version takes a recipe of its own; the ones before it stay as they are. Once the author keeps a `rack.toml` in the library's folder, the
next version is submitted without a recipe.

## Withdraw a version, or hand the can over

Each of these is a pull request on the same repository, which the can's owner opens or agrees to:

| To | Change |
|---|---|
| stop new projects from selecting a version | add `yanked = "why"` to its table; take the line away to restore it |
| forbid every use of a version | add `revoked = "why"`; this is final |
| give the can to someone else | change `owner` and `owner-id`; the new owner agrees to it in the pull request too |

Nothing else in a published version's table may change, and it is never removed.
