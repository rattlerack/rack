---
title: Publish a Rattle crate
description: Have a Rattle library or program added to the registry of crates by filling in a form, or prepare it yourself and open a pull request.
order: 13
---

The easiest way to have your Rattle library or program in the registry is to
[fill in the form](https://github.com/rattlerack/cans/issues/new?template=submit-a-crate.yml): you say where the crate is, and someone from
the community prepares it and opens the pull request. Your repository needs no new files.

You can also [prepare it yourself](#prepare-it-yourself), which has it there sooner.

## What you get

- **Your users add it with one command**: `rack add NAME` for a library, `rack install NAME` for a program.
- **Your name on it**: the crate's page and the list of crates name you, and link to you and your repository on GitHub.
- **A page of its own** on [rattlerack.com](https://rattlerack.com/cans), with your README, your source, your [guides](#add-guides), and for a library a
  reference made from its source, with each function's contract.
- **Its proofs checked**: the registry checks every proof before it publishes a version, and shows the report.
- **An archive that never changes**: published, the crate is a **can**: its source, specifications and proofs. The can of a program is its source
  too, never a program already built.
- **A badge**, if you would like one.

### Show the badge

The badge says that the proofs of your crate's newest version are checked, and which version that is. It leads to the crate's page.
Put this line into your README, with your crate's name in place of `snakebyte`:

```markdown
[![rack: proofs checked](https://rattlerack.com/cans/snakebyte/badge.svg)](https://rattlerack.com/cans/snakebyte)
```

It follows each new version by itself.

## What a crate needs

A library or a program can be published when:

- its name is free: not [already taken](../reference/cli.md#names-already-taken) by Rattle, the toolchain or rack, and
  nobody else owns it; and a program is not named like a standard command, such as `ls` or `test`;
- it is under [an open-source licence](#choose-its-licence);
- its Bazel files are the ones rack generates: no hand-written rule, hook,
  unproved module or axiom;
- it calls no crate of Rust. It may [call C](../reference/cli.md#foreign-code) and bring a [build script](write-a-build-script.md): whoever uses the crate then needs
  [a rack that knows them](../reference/registry.md#a-can-that-an-older-rack-does-not-take);
- rack can read its items for [its reference](#read-its-reference): `rack doc` shows that it can, or names the file, the line and why;
- its can holds only [the files a can may have](#know-what-the-can-holds), and its sources are regular files of text. With a build script the can has the crate's other files too;
- every dependency's minimum version is published and checked with the toolchain
  the crate selects, those of its tests among them.

## Prepare it yourself

The rest of this guide is for preparing a crate: naming it, describing it, submitting it by a pull request, and withdrawing a version.

You need rack with its toolchain, on [a host that has what a build needs](../reference/release.md#supported-platform):
[Install Rattle and rack](install-rack.md). `rack search` and `rack can list` work elsewhere too;
`rack lock` and `rack can prepare` do not.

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
crate's HTTPS homepage and [its licence](#choose-its-licence):

```toml
description = "Hexadecimal encoding and decoding of bytes"
homepage = "https://example.org/snakebyte"
license = "Apache-2.0"
```

`rack init` writes a description and a homepage that only hold their places: `rack can prepare` refuses them until you write your own.

Say plainly in the description what the can does, in the words someone would search for. `rack search` looks in
names and descriptions for [each word typed](../reference/registry.md#how-a-search-reads-words), so `rack search hexadecimal` finds this one, whatever it is called.

A project that is not published may leave the three out. They are part of the
manifest the lock names, so run `rack lock` after you change one.

A library's `rack.toml` also has the line `const-eval = true`, which `rack init` and `rack lock` write: [proofs then know the value of its constants](everyday-work.md#use-another-crate-in-a-constant), those
of whoever uses it too.

A program that does not run on every computer says so itself: its build script ends with what is missing where it cannot be
built, and the program says at its start what it lacks. Name it in `README.md` too, which people read before they install.

A crate whose root has the line `#![targets("x86_64-linux")]` is [for Linux alone](limit-a-crate-to-a-system.md), and does not build on a Mac. If its code needs nothing of
Linux, add `"aarch64-macos"` to that line. The registry checks its proofs on Linux before it publishes it.

## Choose its licence

A crate can be under any [open-source licence](../reference/registry.md#licences), the GPL, the LGPL and the MPL among them. Give its
[SPDX identifier](https://spdx.org/licenses/) in `rack.toml`:

```toml
license = "GPL-3.0-or-later"
```

- For a GNU licence, say whether later versions hold too: `GPL-3.0-only` or `GPL-3.0-or-later`. The text is the same, so only you can say it.
- When you offer a choice, name each licence, as in `license = "MIT OR Apache-2.0"`.

Your licences, notices and lists of authors go into the can as they are, by the names that they have, such as `LICENSE-MIT`, `NOTICE`, `THIRD_PARTY.md` or a folder `licenses`. Those at the root of
your repository go into a can in a folder below too, where that folder has none of the same name. You need not move, rename or change any. rack does not check what they say: you answer for them,
and whoever adds the crate sees the licence that `rack.toml` declares. [The reference](../reference/registry.md#licence-files) has the names.
A crate without any is taken too, and `rack can list` says that it has no licence file.

Two things are worth knowing before you choose:

- Whoever adds the crate sees its licence, and `rack add` says when it asks something of those who pass on a program made with it, as the GPL does.
- Under Apache-2.0, MIT, BSD-2-Clause, BSD-3-Clause, ISC or Zlib alone, with no such files but `LICENSE` and `NOTICE`, the crate can be used with every rack. Otherwise, or when it
  needs a crate of which that is not so, it takes [a newer rack](../reference/registry.md#a-can-that-an-older-rack-does-not-list).

## Write its README

Once the can is published, its page on [rattlerack.com](https://rattlerack.com/cans) shows its `README.md`. Write it for the person who
finds the can there and decides whether to use it:

- Say what the can does, how to add it, with `rack add NAME`, or to install it, with `rack install NAME`, and show a first use.
- Leave out what is true only before it is published, such as that it is not in the registry yet, or how to take it from your
  repository meanwhile.
- Leave out the can's own version: the page shows it.

The README is part of the can, so each version keeps the one it was published with. A correction reaches the page with the can's next
version.

## Add guides

Longer documentation goes into a folder `docs/` beside `rack.toml`, as Markdown. Each file is a page of [the crate's documentation](../reference/registry.md#where-a-crates-documentation-is):
`docs/first-steps.md` of `snakebyte` is `https://rattlerack.com/cans/snakebyte/docs/first-steps`.

Only a can with a [build script](write-a-build-script.md#in-a-can) has the folder `docs/`. Without one, link from the README to the Markdown files in your repository: a program's
documentation lists those links.

- Begin each file with a heading: it is the page's title.
- `docs/README.md` opens the documentation: before a library's reference, and in place of a program's README. The guides that it links to come first, in its order, and the
  others by the names of their files. Without it all are by name.
- Link from one guide to another by its file, such as `[Limits](limits.md#memory)`. A link to any other file leads to your repository, and so does a picture, which is shown as a link.
- Name files and folders with letters, digits, `-` and `_`. A file named `index.md` or `404.md`, one over 256 KiB, and those after the first 50 get no page: the crate's documentation
  links to them among its source files.

`rack can list` shows which files go in. Like the README, each version keeps the guides that it was published with.

## Know what the can holds

The crate's folder can be the root of its repository, with other files beside it. rack decides by name what
is the can's:

| In the can | |
|---|---|
| `rack.toml`, `MODULE.bazel`, `BUILD.bazel` | always |
| licences, notices and lists of authors, such as `LICENSE`, `NOTICE`, `THIRD_PARTY.md` and the folder `licenses` | as they are; [also from the root of the repository](#choose-its-licence) |
| `README.md` | if it is there |
| `src/` | Rattle source: only `.rt` and `.rs` files |
| `specs/`, `proofs/`, `lemmas/` | AnTT: only `.antt` files |
| `build.rt`, and every other file that git has or would add | if there is a [build script](write-a-build-script.md#in-a-can), which may read any of them; the folders above may then have any file too. `rack.lock` and folders with a `rack.toml` of their own stay out |

Hidden files stay out, and so does what lies in the folders above and is no source, such as `specs/README.md`: `rack can list` names each, with the reason.

Without a build script, nothing else beside `rack.toml` is in it: not `rack.lock`, and not folders such as `conformance/`, `examples/`
or `tools/`. There is no setting that adds or removes a file. `rack build` and `rack test` read no other file
either, so a crate that builds has all its source in its can. A build script can read more, such as a file that git ignores: look at what `rack can list` leaves out.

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
  specs/Lib.antt
  src/lib.rt
not in the can:
  .gitignore
  conformance/
  rack.lock
  src/.gitkeep is hidden
```

It fails, naming the file, when one that the can needs is missing, when a source is a link, or when the source takes another file in, by `include_str!` and the like: that needs a
[build script](write-a-build-script.md#in-a-can), for now.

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

`rack init` makes a library without the file, and `rack can prepare` warns while it is missing. Write `specs/Allows.antt`, with the
least there is:

```antt
from Prim.Native.String use String
from RattleDescriptions.Mode use Allowance, allocations, no_more, unrestricted
from std.List use List, [], ◌∷◌

abbrev pub allowances {𝓁} : List (String × Allowance {𝓁})
allowances = [ ("", no_more) ]
```

Name it in `specs/Lib.antt`, with this line above the imports:

```antt
pub mod Allows
```

The entry `("", no_more)` is for every function of the crate. One that does more, such as a first function that makes a `Vec`,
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

In [Rust's dialect](move-a-rust-crate.md), an operator that can fail, such as a `+` that can overflow, counts as doing anything. The
goal is then called `add-allowed`, for example, and the function needs `unrestricted`. The tests count too: one with `assert_eq!` may need a line
`("tests", unrestricted)` for its module.

Give the least that builds. A line of its own gives a module or a function another allowance, and the longest path that a
function is in decides: with `("", no_more)` and `("text", allocations)`, only the functions of the module `text` use the heap.

If your functions may do anything, write `("", unrestricted)`: that tells
your users so, and rack says no more of it. The [reference](../reference/registry.md#what-a-cans-functions-may-do) has the
other allowances.

## Decide on tests

A can needs no tests: the registry checks every proof, and the can's page says openly when there are no tests. A test still shows a
reader how the library is used, and that its contracts say what you meant. If yours has none, tell its users that they need a rack
newer than 0.130.5387: older ones refuse a can [without tests](../reference/cli.md#a-project-without-tests).

Give a can that only the tests need its place in [`test-dependencies`](everyday-work.md#use-a-can-in-the-tests-alone): whoever uses your crate is then spared it.
Your crate takes a user with rack 0.320 or newer in that case, and older ones refuse it.

## Prepare it

The crate must be in a public repository on GitHub, at its root or in a folder. Commit its files and push the commit to a
branch or tag of that repository. Then, from the crate's folder:

```sh
rack lock
rack can prepare --out ~/prepared
```

`rack lock` writes `rack.lock`, which a fresh clone of a repository that does not keep it lacks. Commit it, though it is not in
the can: whoever clones the repository then builds with the versions you did.

rack checks the lock as `rack build` does, checks the can against the publication policy and the commit, says what it
leaves out, warns when nothing [says what its functions may do](#say-what-its-functions-may-do), builds it with every proof
checked and runs its tests, if it has any, from the lock, and only then writes:

- `~/prepared/version.toml`: the version's table for your pull request. It is there only when the repository has a remote `origin` on GitHub, since the
  table names it;
- `~/prepared/can-NAME-VERSION-SHA256.tar.gz`: the can's archive, to look into. It is not submitted.

The output folder must be new or empty, and outside the crate's folder. Choose one outside the repository too, or its files
turn up there as untracked.

The same source always gives the same archive, byte for byte.

### Several crates that use each other

A repository that is [a workspace](use-a-workspace.md) can have all its crates in the registry by one pull request. From any folder of it:

```sh
rack can prepare --all --out ~/prepared
```

- **`--member parser,frames`** in place of `--all` prepares these, and the crates of the workspace that they use. Take it where the workspace has crates that nobody else needs.
- **Each crate has a folder of its name** in `~/prepared`, with its `version.toml`. rack prints the tables in the order in which the registry takes the crates.
- **None has to be published before.** rack checks each crate against those before it, as the registry will have them. A crate that is published in its version is passed over.
- **One that is refused does not stop the others.** rack names it with the reason, and the crates that it left out because they use it. Mend it, and run the command again with a new folder.

Put each table into the entry of its crate, `cans/NAME.toml`, and open one pull request with all of them. The registry publishes a crate once it has
published those that it uses, and leaves out one that it refuses, with those that use that one.

## Check it on each push

GitHub can check the crate on each push and in each pull request, as `rack can prepare` does:
[Check Rattle proofs in GitHub Actions](check-in-github-actions.md) has the file to add.

## Submit it

This is for a crate you prepared. For one you did not, [fill in the form](https://github.com/rattlerack/cans/issues/new?template=submit-a-crate.yml) instead.

Open a pull request on [github.com/rattlerack/cans](https://github.com/rattlerack/cans), using its template. It adds or changes
the crate's entry, `cans/NAME.toml`. Your source stays in your own repository.

- **A new can**: add the file, with your GitHub username and its numeric id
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

  Then add the crate's name to the category in `uses.json` that fits it best, on a line of its own. The [list of crates](https://rattlerack.com/cans) shows
  it there. If you are not sure which fits, say so in the pull request.
- **A new version**: add its table at the end of the file.

Once it is merged by the community, the crate is available in the registry: anyone adds a library with `rack add NAME`, or installs a
program with `rack install NAME`.

## Publish a crate whose repository has no packaging files

An author may want the repository to stay plain Bazel, with no `rack.toml` and no generated files in it. The crate is then published by a
[recipe](../reference/registry.md#recipes): its `rack.toml`, which lies in the index of cans beside the entry. Its author can write
one, and so can anyone else to whom the author has agreed.

You need rack on a host that has what a build needs: [Install Rattle and rack](install-rack.md).

If the crate is listed already, go to [Submit its next version](#submit-its-next-version). For a new one:

1. Fork [rattlerack/cans](https://github.com/rattlerack/cans) on GitHub, and clone your fork, here to `~/cans`.
2. Clone the author's repository, and check out the release's tag. If it has no tags, check out the commit to publish, which has to be on a
   branch of that repository on GitHub.
3. Write the recipe in your clone of the fork, as `recipes/NAME/VERSION.toml`:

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

   Give the version that the author gave the release, or `0.1.0` if the author numbers none. The toolchain is the one to build the crate with:
   `rack toolchain list` shows those there are. The description and the homepage say what the author says of the library, and the licence is
   the one that the author gives it. Of two that the author offers you may take one, or give both, as in `MIT OR Apache-2.0`.
   If the crate has C that its author compiles with Bazel, write [a build script](write-a-build-script.md) that compiles it, as `recipes/NAME/VERSION.build.rt` beside that file. The can then has it as
   its `build.rt`, and the author's C files too. This needs rack 0.404 or newer.
4. In the crate's folder of the author's clone, see what the can holds, then prepare it:

   ```sh
   rack can list --recipe ~/cans/recipes/snakebyte/1.0.0.toml
   rack can prepare --recipe ~/cans/recipes/snakebyte/1.0.0.toml --out ~/prepared
   ```

   The author's licences and notices go into the can as they are, those at the root of the repository too, and `rack can list` says so of each. Name those that lie in other folders in [`license-files`](../reference/registry.md#licence-files) of the recipe. Nothing has to change in the author's repository for them.
   The author's own Bazel files are left out, and nothing is written in the clone. The `--out` folder must be new or empty.
   What the author says in `BUILD.bazel` and your recipe does not may refuse the can: each line of the message names what to do about one such thing. Most need a line in the recipe, such as
   `const-eval = true`, or `crate-features = ["simd"]` for [a feature that the author sets](../reference/cli.md#how-a-crate-is-compiled). For one that rack has no line for, such as `processor`, read in the author's sources what the crate does without it. If the can is right so, add
   `--leave-out processor`, and say it in your pull request. [The reference](../reference/registry.md#what-the-authors-buildbazel-says) has the whole list.
5. Make `cans/NAME.toml` and add the category as [for any new can](#submit-it), with the table from `~/prepared/version.toml`. The `owner` of the entry is the
   author, whoever opens the pull request.
   If the crate, or a can below it, takes [a library of the system](write-a-build-script.md#use-a-library-of-the-system), add the packages of Ubuntu that have it to the version's table, such as
   `packages = ["libssl-dev"]`. If a build script downloads something, write each address with its SHA-256 in the pull request: at the registry [it has no network](write-a-build-script.md#in-a-can).
6. Commit the entry, the category and the recipe, with its build script if it has one, and open one pull request with all of them, using its template.

### Submit its next version

Each version has a recipe of its own, and the ones before it stay as they are. For version 1.1.0 of a crate whose last one is 1.0.0:

1. Bring your fork of [rattlerack/cans](https://github.com/rattlerack/cans) up to date, or make one, and clone it, here to `~/cans`.
2. Copy the last recipe to the new version's name:

   ```sh
   cp ~/cans/recipes/snakebyte/1.0.0.toml ~/cans/recipes/snakebyte/1.1.0.toml
   ```

   If it has a build script, copy `1.0.0.build.rt` to `1.1.0.build.rt` as well. In the copy of the recipe, change `version` to `1.1.0`. Keep the rest, unless the crate now needs a newer toolchain or its description, homepage or licence
   has changed.
3. In a clone of the author's repository, check out the new release: its tag, or a commit that is on a branch on GitHub. Go to the crate's
   folder, which is `folder` in `~/cans/cans/snakebyte.toml`, and prepare the can into a new folder:

   ```sh
   rack can prepare --recipe ~/cans/recipes/snakebyte/1.1.0.toml --out ~/prepared-1.1.0
   ```

4. Add the table from `~/prepared-1.1.0/version.toml` at the end of `~/cans/cans/snakebyte.toml`, below the older versions, and change nothing
   else there.
5. Commit the two files, `cans/snakebyte.toml` and `recipes/snakebyte/1.1.0.toml`, and open a pull request with them, using its template.

Once the author keeps a `rack.toml` in the crate's folder, the next version is submitted without a recipe.

You need not submit the author's later releases: RattleRack brings a new one from the author's tags, by
[a pull request](../reference/registry.md#new-versions-by-a-recipe) of its own. You can submit one yourself as well. To have RattleRack bring none, write `bot = false` above the
first `[[version]]` of the entry, by a pull request.

## Withdraw a version, or hand the can over

Each of these is a pull request on the same repository, which the can's owner opens or agrees to:

| To | Change |
|---|---|
| stop new projects from selecting a version | add `yanked = "why"` to its table; take the line away to restore it |
| forbid every use of a version | add `revoked = "why"`; this is final |
| give the can to someone else | change `owner` and `owner-id`; the new owner agrees to it in the pull request too |

Nothing else in a published version's table may change, and it is never removed.
