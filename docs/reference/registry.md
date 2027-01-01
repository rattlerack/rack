---
title: The registry of Rattle crates
description: How to search the registry of Rattle crates, and what a crate must be to be in it.
order: 3
---

How to search [the registry of Rattle crates](https://rattlerack.com/cans), how an author prepares one for it, and what a crate must be to be in it.

## Discovery commands

| Command | `result` with `--json` |
|---|---|
| `rack search [QUERY]` | `{catalogSequence, cans: [{name, description, latest, supportedToolchains}], truncated}`: each can by its [newest](cli.md#versions) active release, whose name or description has [every word of QUERY](#how-a-search-reads-words); every can when QUERY is absent, by name; at most 100. A can with no active release is not listed. |
| `rack info NAME [--version V]` | The release V, whatever its state, or without `--version` the newest active one: `{catalogSequence, name, version, kind, owner, publisher, description, homepage, docs, license, licenseAsks, licenseUnknown, dependencies, supportedToolchains, proofReports: [{toolchain, sha256, url}], archive: {url, sha256, sizeBytes}, sourceRepo, sourceCommit, sourcePath, state, reason, publishedAt, versions: [{version, state, reason}], needLaterRack, proofScope}`. `needLaterRack` has the versions that [a newer rack is needed for](#a-can-that-an-older-rack-does-not-list). `licenseAsks` are the licences of `license` that [ask something](#what-a-licence-asks), and `licenseUnknown` those that this rack does not know. `docs` is [where its documentation is](#where-a-crates-documentation-is): with `--version`, that of V. `kind` is `lib` for a library and `bin` for a program. Only the source says which, so rack fetches it into its cache; it is null where that cannot be had. |

Both refresh the catalog first. With `--offline` they read the cached
catalog, and say that later yanks and revocations are unknown. An unknown can or version, or a can with no
active release when `--version` is absent, fails with `RESOLUTION` (exit 5).

### Where a crate's documentation is

The documentation of every crate is on [rattlerack.com](https://rattlerack.com), a program's too, at an address made of its name:

| Address | Contents |
|---|---|
| `https://rattlerack.com/cans/NAME/docs` | the documentation of the newest active version. The address stays the same through every version |
| `https://rattlerack.com/cans/NAME/VERSION/docs` | that of one version |

Of a library it is the reference: its public interface with its contracts, read from its source. Of a program it is how to use it: its README, and what it installs.
Guides that [the author added](../how-to/publish-a-can.md#add-guides) stand beside it, each at `/cans/NAME/docs/PAGE`. `rack info NAME` prints the address, and the crate's page links to it.
In a project, `rack doc --open` shows [the reference of your own crate and of those it uses](cli.md#reference-pages), without the network.

### How a search reads words

A can is found when its name or its description has every word of the query, in any order.

- **Letters and digits make words.** Case, spaces, hyphens and other signs do not matter: `sha256`, `SHA-256` and `sha 256` are the same.
- **The beginning of a word is enough**, and any part of a name: `normaliz` finds normalization, and `bite` finds hexbite. A number is the whole number, unless it is the last thing typed.
- **A plural finds the word**: `cookies` finds cookie.
- **Usual names are known** where a description has another: `regex` finds regular expressions, `datetime` dates and times, and `bigint` integers of any size.
- **Words such as `crate`, `library`, `a` and `for` are passed over**, unless there is no other.

Cans with a word in their name come first, then those with a whole word of the query, and of these the ones that have it earlier in their description.

## Author commands

| Command | `result` with `--json` |
|---|---|
| `rack can list` | `{name, version, files: [{path, sizeBytes}], leftOut, notHeld: [{path, atRoot, why}], fromRoot, repository, commit, notAsCommitted: [{path, state}]}`: run in the project of a library or a program. The [files of its can](#files-of-a-can), and in `leftOut` the files and folders beside `rack.toml` that are not in it, a folder with `/` at its end; `.git` is not named. `notHeld` names what lies among the can's files and is not in it, such as a hidden file, each with the reason; `atRoot` says that the path is from the repository's root. `fromRoot` names the [licences and notices](#licence-files) that are from there. `repository` says whether the project is in a git repository, and `commit` is its HEAD, null when it has none. `notAsCommitted` names each can file that is not what that commit has, with state `not-committed`, `changed`, `mode` (committed as a link or a submodule) or `missing` (committed, but not in the folder). It needs no lock, toolchain or network, builds nothing and writes nothing. A source that a can may not hold, or a missing file that it needs, fails with `POLICY`. With `--recipe FILE` it lists the can that [a recipe](#recipes) makes of the crate; `--leave-out NAMES` is then as for `can prepare`. |
| `rack can prepare --out DIR`, `[--all]`, `[--member NAMES]` | `{archivePath, versionPath, sha256, notTaken: [{file, line, name, why}]}`: run in the project of a library or a program. rack checks the frozen inputs as `rack build` does (a missing or stale lock fails with `STALE_LOCK`, exit 5), checks the can against the policy below and, in a git repository, against the commit, says what it leaves out, warns when the can does not declare [what its functions may do](#what-a-cans-functions-may-do), builds the crate with every proof checked and runs its tests, if it has any, from the lock, then writes `DIR/can-NAME-VERSION-SHA256.tar.gz` and `DIR/version.toml`, the version's table for [the index](#the-index-of-cans). When the project's repository has no remote `origin` on GitHub there is no `version.toml`, and `versionPath` is null. When no branch or tag of `origin` is known to have the commit, rack says so. DIR must not exist or be empty, and must lie outside the project. Nothing is written until the build and tests pass, and the build's and tests' [logs](cli.md#where-the-reports-are) are kept with the project's others. A member of a [workspace](cli.md#workspaces) is prepared [by itself](#a-member-of-a-workspace), or [several at once](#several-members-at-once). Build scripts run [in the sandbox, without a network](cli.md#build-scripts), as at the registry; `--downloads DIR` has what they download. With `--recipe FILE` it prepares a crate that [a recipe](#recipes) packages, and `notTaken` has [what the author's own `BUILD.bazel` says](#what-the-authors-buildbazel-says) and the can does not take over, with `line` and `name` null where it is of the whole file; `--leave-out NAMES` settles some of it. Without a recipe, `notTaken` is empty. |

### A member of a workspace

A member's can is used without the workspace, so `can prepare` treats the member as a project of its own. Every member
that its `dependencies` name must be published in the version they give: otherwise it is refused (`unpublished`),
with those members' names in `details.members`. rack then resolves the member from the latest catalog, builds it
against the published cans, never against the other members' folders, and writes the lock it made for that to
`DIR/rack.lock`. The workspace's lock may be stale, and does not change.

### Several members at once

`rack can prepare --all --out DIR` prepares every member of a workspace, and `--member NAME[,NAME]` those named with the members that they use, for their
tests too. It takes them in the order in which the registry does, each after those that it uses:

- **Each is checked as above,** but what it uses of the workspace may be a member that this command prepared before it: rack takes that one's can as the registry will have it.
- **Every proof is checked by this command.** A member takes the results of those before it, and none that was kept, imported or published.
- **What it does not check:** that the registry has taken those before it, which it does by itself where one pull request has them all; and that the commit is pushed, though rack says
  when no branch or tag of `origin` is known to have it.

DIR gets a folder of each prepared member's name, with what `can prepare` writes for one. The result is `{members: [{name, version, folder, state}]}` in that order. `state` is
`published` for a member that the registry has in its version, which is passed over, or `prepared`, and then there are also `archivePath`, `versionPath` and `sha256`, as for one;
`uses`, the members of this command that the registry has to take first; `tests`, whether it has any; and `pushed`, null where it is in no repository on GitHub.

A member that is refused, or whose build, proofs or tests fail, does not stop those that do not use it. Once it is through them the command fails, with the first one's code. The details have
what came of each member by its name, the prepared ones in `prepared`, and DIR in `out`. The log of a build that failed is in the member's folder there.

### Recipes

A library or a program whose author keeps no packaging files in the repository can be published by a **recipe**: its `rack.toml`, kept beside its entry in
[the index](#the-index-of-cans). The author's repository stays as it is.

Run `rack can list --recipe FILE` or `rack can prepare --recipe FILE --out DIR` in the crate's folder of a clone of the author's
repository, at the commit to publish. rack reads the files from that commit, not from the folder, and makes the can of these:

| File of the can | From |
|---|---|
| `rack.toml` | the recipe |
| `build.rt` | the recipe's [build script](#a-recipe-with-a-build-script), if it has one; otherwise the crate's folder |
| `MODULE.bazel`, `BUILD.bazel` | rack, which generates them from the recipe |
| `src/`, `specs/`, `proofs/`, `lemmas/`, `README.md` | the crate's folder |
| [licences and notices](#licence-files) | the crate's folder; each whose name it lacks, from the repository's root; and those that the recipe names, from where they lie |

The author's own `MODULE.bazel` and `BUILD.bazel` are not in the can, and rack [says what of the second it does not take over](#what-the-authors-buildbazel-says). With a build script, the can also has every other file of the crate's folder that
[a can with one](#files-of-a-can) has. A `rack.toml` in the crate's folder refuses the recipe (rule
`recipe`), since the author packages the crate then. Every other rule holds as for any can.

`can prepare` resolves the crate from the latest catalog and needs no lock. It writes nothing in the clone: DIR gets the archive,
`version.toml`, the lock it made as `rack.lock`, and the build's and tests' [logs](cli.md#failure-reports) in `reports/`, which are there when
the build fails too. DIR must be new or empty, and outside the clone.

### What the author's BUILD.bazel says

rack writes the can's `BUILD.bazel` from the recipe and the sources. Before `can prepare` builds anything, it reads the one in the crate's folder, or `BUILD` where there is none, and
compares what it says of this crate with the recipe:

| The author's file has | What rack does |
|---|---|
| `const_eval = True` or `large = True` | refuses the recipe until it has the line for it: `const-eval = true` or `large = true` |
| `deps` or `test_deps` on another crate that the recipe does not name | refuses the recipe until it has the crate as a can in `[dependencies]` or `[test-dependencies]`, or until `--leave-out` names the attribute, where the crate does not need it |
| `crate_features`, `crate_edition` or `crate_env` | refuses the recipe until it has [the line for it](cli.md#how-a-crate-is-compiled) with the same value, or until `--leave-out` names the attribute. So a recipe for a new version whose author has changed the value is refused too. The recipe is refused as well where it has such a line and the author's rule for the crate gives none, as when a new version has dropped it: take the line out. No edition and `"2024"` are the same |
| `processor`, `debug_assertions = False`, `foreign_stack`, `stack_size` or `table_space`; `specs` or `proofs` in other folders; an attribute that rack does not know | refuses the recipe until `--leave-out` names it, since the crate may run or be proved otherwise without it |
| `logic`, an axiom of a logic such as `Prim.Axiom.lem`, `unproved`, `unproved_tests`, `rust_deps` or `uses_core = False` | refuses the recipe: rack has no way to build such a crate |
| `threads`, `proof_megabytes`; `proved = False`, `whole_program`, `fallback`, `profile`, `fuel`, `baseline`, `sliced`, `proves_on_build`, `needs_type_depth`; `size`, `timeout`, `args` and `flaky` of a test; `cc_deps` that name a library, where there is no build script; other crates of the same folder | goes on with a note |
| [Rattle's own libraries](cli.md#rattles-libraries), such as `alloc`; `cc_deps = []`; the axioms of foreign code; `o3`; `visibility`, `tags` | says nothing: rack finds it out itself, or it changes nothing |

One refusal (rule `recipe`) names all that is to be settled, each with its line and what to do; `details.attributes` has the names. To go on without settling some of them,
give their names, parted by commas, once you know that the can is right as the recipe has it:

```sh
rack can prepare --recipe ~/cans/recipes/snakebyte/1.0.0.toml --out ~/prepared --leave-out processor,stack_size
```

A name that the file does not say is refused. `version.toml` does not have the attributes, so say in the pull request which you
left out, and why.

rack reads plain values, `glob`, constants at the top of the file, and `+`. Of a value that is anything else, such as a `select`, it says that it could not read it: `--leave-out` then settles one that
may stop the recipe. A function of the author's own `.bzl` files, and a file that is no plain Starlark or is over 1 MiB, are said to be unread in a note.

### A recipe with a build script

A crate that has C, and whose author has no `build.rt`, gets one from the recipe: `VERSION.build.rt` beside `VERSION.toml`. `rack can prepare --recipe` and
`rack can list --recipe` take it by its place. It needs rack 0.404 or newer, which `rack --version` tells. A crate whose folder has a `build.rt` of its own is refused with such a recipe
(rule `recipe`).

The version's `recipe` is then the SHA-256 of these two lines, each a digest, two spaces and a name:

```text
SHA256-OF-VERSION.toml  rack.toml
SHA256-OF-VERSION.build.rt  build.rt
```

When cans below the crate [call C](cli.md#foreign-code), the crate's `BUILD.bazel` has to name them. rack writes their names into the version's table, as `foreign`, and the
registry's build holds them against the cans' sources.

[The libraries of Rattle's](cli.md#rattles-libraries) that the crate needs are there as `libraries`, since the registry makes the can again without asking the compiler. `can prepare` writes both. Take the
table as it is.

### Files of a can

A project's can is these files, by their path from `rack.toml`'s folder, which may be a repository's root or any
folder in it:

- `rack.toml`, `MODULE.bazel` and `BUILD.bazel`, which it must have, and `README.md`, if it is there;
- its [licences and notices](#licence-files), those at the repository's root too;
- every `.rt` and `.rs` file under `src/`, which must include the crate's one root: `src/lib.rt` or `src/lib.rs` for a library, `src/main.rt` or
  `src/main.rs` for a program, which may have [more in `src/bin/`](cli.md#several-programs-in-one-package), or all of them there;
- every `.antt` file under `specs/`, `proofs/` and `lemmas/`, and under those of a program in `src/bin/NAME/`;
- with a [build script](cli.md#build-scripts), `build.rt` and every other file that git has or would add, of any kind and in the folders above too: but for
  `rack.lock`, a file with [a name that no can holds](#names-of-files), and a `BUILD` or `BUILD.bazel` among the sources, which is refused. In no repository, every such file there is.

Nothing else is packed, and no setting changes that. A subfolder with a `rack.toml` of its own is another project,
and not in this one's can. No hidden file is ever in a can, and the archive marks no file as executable. What lies among these files and is not packed, each command names with the reason: a hidden
file, without a build script what is no source in the folders above, such as `specs/README.md`, and with one each file that only the script could read and whose path [no can holds](#names-of-files),
such as `tests/n_+1.json`. A build script that reads such a file does not find it: give the file another name then. A source file with such a name is refused (`files`).
Where the source takes files in, by `include!`, `include_str!` or `include_bytes!`, a file that is
no source is refused (`files`) instead, since it may be one of them: a build script, which may do nothing, brings it into the can. A root file or folder whose name differs only in case from
one of these is refused (`files`), since some filesystems would take it for that one.

In a git repository, `can prepare` compares each file with HEAD: its bytes, and that it is committed as a regular
file. It reads git's objects, so neither git's index nor its settings hide a difference. A
file that differs, is not committed, or is committed but missing is refused (`uncommitted`), and so is a
repository with no commit. A repository when git is not installed fails with `UNSUPPORTED_HOST` (exit 3). A
project in no repository is packed as it is, and rack says so.

### Names of files

Each part of a path in a can, a folder's name too, is 1 to 128 ASCII letters, digits, `.`, `_` and `-`, and begins with a letter, a digit or `_`. No can holds a file with another name, such as `n_+1.json` or `-x.json`.
A path has at most 240 bytes.

### What a can's functions may do

`specs/Allows.antt` declares what the crate's functions may do beside giving their results. `specs/Lib.antt` names it, with
`pub mod Allows`. Its `allowances` is a list of paths in the crate, each with an allowance. The longest path that a function is
in decides, and `""` is the whole crate:

```antt
from Prim.Native.String use String
from RattleDescriptions.Mode use Allowance, allocations, no_more
from std.List use List, [], ◌∷◌

abbrev pub allowances {𝓁} : List (String × Allowance {𝓁})
allowances = [
  ("", no_more),
  ("text", allocations),
]
```

| Allowance | What the functions may do |
|---|---|
| `no_more` | nothing more than the methods of their bounds do |
| `heap_aborts` | end the program for lack of memory |
| `fallible_allocations` | take memory from the system and give it back, wait and wake, but not end the program for lack of memory |
| `allocations` | both of those |
| `calls_named [ "openat", "close" ]` | what `allocations` lets them, and make the system calls of these names. The word is from `RattleGenerated.Prelude.Allowed` |
| `unrestricted`, or no line | anything |

A function that does more than its allowance has an open goal whose name ends in `-effects`. In Rust's dialect an operator that can
fail, as by an overflow, counts as doing anything, and its goal ends in `-allowed`, as `add-allowed` does. When a panic may happen is not
declared here: a function's contract says that. The tests are functions of the crate too. In a module `tests`, a line
`("tests", unrestricted)` frees them.

Without the file, Rattle takes every function as able to do anything, and a crate that limits its own functions cannot call
them. `rack init` makes a library without it. `can prepare` then warns, naming the can, the file and that cost, shows the file and
the line for `specs/Lib.antt` to write, and goes on: Rattle requires no such file, and some functions may rightly do anything. `("", unrestricted)` declares that, with no warning. With `--recipe` the warning says
that the library's author can add the file.

Nothing calls the functions of a program, so rack does not ask for the file there.

A `--out` inside the project fails with `INVALID_ARGUMENT`
(exit 2); a can the policy refuses with `POLICY` (exit 8); a proof or test
failure with `PROOF_FAILED` or `TEST_FAILED` (exit 6).

## The index of cans

The index lists every can and version. A pull request that is merged there makes a can available in the registry.
The crate's author [prepares it and opens the pull request](../how-to/publish-a-can.md), or
[fills in a form](https://github.com/rattlerack/cans/issues/new?template=submit-a-crate.yml), and someone from the community does both.
`cans/NAME.toml` in [github.com/rattlerack/cans](https://github.com/rattlerack/cans) is the entry of the can NAME, and the folder holds nothing else. `recipes/NAME/VERSION.toml` is the [recipe](#recipes) of a version that has one, with
its build script as `VERSION.build.rt` beside it, and that folder holds nothing else either. `uses.json` gives each can its category on the [list of crates](https://rattlerack.com/cans). An entry is
TOML 1.1, at most 256 KiB:

| Field | |
|---|---|
| `schema` | 1 |
| `owner` | the owner's GitHub username |
| `owner-id` | the owner's numeric GitHub id, which stays theirs when a username is given up and taken by someone else |
| `bot` | `false` when RattleRack is not to bring [new versions](#new-versions-by-a-recipe) of the can by itself; absent or `true` otherwise. It stands above the first `[[version]]` |
| `[[version]]` | a table for each version, at least one |

| Field of a version | |
|---|---|
| `version` | [the version](cli.md#versions), such as `1.2.0` or `0.1.0-preview.23` |
| `repository` | `https://github.com/OWNER/REPO`, with no `.git` |
| `folder` | the can's folder from the repository's root, or `.` for the root |
| `commit` | the full commit, 40 hexadecimal digits, which must be on a branch or tag of that repository |
| `sha256` | the SHA-256 of the can's archive |
| `recipe` | the SHA-256 of `recipes/NAME/VERSION.toml`, or [of it and its build script](#a-recipe-with-a-build-script), for a version that a recipe packages; absent for any other |
| `foreign` | the names of the cans below it that call C, in the order of the alphabet, for a version that a recipe packages; absent where there are none |
| `libraries` | what the crates of the can are given of [Rattle's libraries](cli.md#rattles-libraries) beside `std`, such as `{ wire = ["alloc"], "wire.tests" = ["arena"], "wire.build" = ["heap"] }`: by the name of the crate, with `.tests` for what only its tests need and `.build` for its build script, for a version that a recipe packages; absent where there are none |
| `packages` | the packages of Ubuntu 24.04 that a build of it needs and rack does not, in the order of the alphabet, such as `["libssl-dev"]`: those for its own [build script](../how-to/write-a-build-script.md#use-a-library-of-the-system) and for those of the cans below it. The registry installs them where it builds the version. You add the line to the table that rack writes; absent where there are none |
| `yanked` or `revoked` | why the version is withdrawn, 1 to 512 characters; absent for an active version |

A commit on no branch or tag is refused because GitHub serves the commits of a repository's forks, and of pull requests
nobody merged, as the repository's own.

A pull request may not list a version twice, nor [one that takes its place](cli.md#versions), take a published version away, give one another repository, folder, commit, digest or recipe, or
take back a revocation. Each recipe is named by its version, and each version that names one has it there. A version withdrawn before it was published never is.

### New versions by a recipe

When a recipe packages a can's newest version, RattleRack brings a new one from the tags of the author's repository. It builds the
version, with every proof checked and its tests run, and opens a pull request with it and its recipe, which is the last
one with the new version in it, and the last one's build script. Like any other, the pull request is read before it is merged. A version is new when all of this holds:

- Its tag is the version, or `v` and the version, and is newer than every version listed, withdrawn ones too. The newest such release is brought. A tag
  `X.Y.Z` whose release on GitHub is marked as a pre-release does not count.
- A [pre-release](cli.md#versions) is brought only while the newest version listed is one too, and no newer release is tagged.
- The newest version listed is at the tag of its own. Without that, the tags may be those of another library in the repository.
- No open pull request brings it, whoever opened that, and none of RattleRack's own was closed unmerged: closing that refuses the version
  alone.

An author who agreed to the recipe once need not agree to each version. With `bot = false` in the entry, RattleRack brings none, and a later version is submitted as any other is.

## The publication policy

A can keeps to these rules, and `rack can prepare` checks them before you submit it. One that breaks a rule is
refused with `POLICY` (exit 8), whose `details.rule` names it:

| Rule (`details.rule`) | Refused |
|---|---|
| `name` | a name that is not one, or [already taken](cli.md#names-already-taken); a name owned by another GitHub user; a toolchain whose Rattle library has a crate named like a published can; a program with the name of a standard command, such as `ls`, `test` or `sudo`, which it would hide |
| `license` | a `license` that is not [one a can may be under](#licences) |
| `generated-file` | a `MODULE.bazel` or `BUILD.bazel` that is not exactly what rack generates from `rack.toml`, the toolchain, whether `src/` shows a [test](cli.md#a-project-without-tests), whether there is a [build script](cli.md#build-scripts), the [libraries](cli.md#rattles-libraries) that it has on record, and which crates, this one and those below it, have [foreign code](cli.md#foreign-code) |
| `foreign-code` | an `extern "Rust"` block, whose functions only rustc links. [C](cli.md#foreign-code) is allowed |
| `unreadable` | source whose items rack cannot read for a [reference](cli.md#reference-pages); the message gives the file, the line and why |
| `files` | a source that is a link or a device; in an archive, a hidden, absolute or traversing path, or one outside the allowed ones where there is no `build.rt`; a `BUILD` or `BUILD.bazel` among the sources; two paths that differ only in case, or a root name that differs only in case from a can's; a file that the compiler or rack reads and that is not UTF-8 text; a missing required file; two roots of the crate |
| `limits` | more than 2,000 files, 64 MiB in all, 4 MiB in one, 240 bytes in a path, or 16 MiB compressed |
| `manifest` | an invalid `rack.toml`, or one with no `description`, `homepage` or `license`, or with the description or homepage that `rack init` wrote |
| `source` | a version's commit that its repository does not have, or not on a branch or tag, or that has no can in the folder; a clone of another repository |
| `source-mutation` | a source whose archive is not the one the index names |
| `index` | an entry that is not one; an index that cannot be followed |
| `owner` | a can whose name another owner holds |
| `recipe` | a recipe for a crate whose folder has a `rack.toml`; one with a build script for a crate whose folder has a `build.rt`; one that does not settle [what the author's `BUILD.bazel` says](#what-the-authors-buildbazel-says) |
| `unpublished` | a member of a workspace that is prepared alone, and depends on another member the registry has not published in that version |
| `uncommitted` | in a git repository, a can file that is not what the commit has, or no commit |
| `toolchain`, `dependency` | a toolchain that is not active, or that cannot leave the tests out of a crate with [`test-dependencies`](cli.md#cans-for-the-tests-alone); a dependency, the tests' own among them, whose minimum version is not an active release checked with the toolchain |

A crate [without tests](cli.md#a-project-without-tests) is accepted. Its proof report then has no `test`, and its `tests` is empty; its
page says that it has none. rack 0.130.5387 and older refuse to lock or build a project that uses it, with `INTEGRITY`
(exit 4); they use every other can as before.

A crate may have [cans that only its tests need](cli.md#cans-for-the-tests-alone). The registry builds and tests the crate with them, so the graph in its
proof report lists them. `rack info` and the catalog do not: they are nothing to whoever uses the crate or installs the program, who needs rack 0.320 or newer. An older
one refuses the crate with `INTEGRITY` (exit 4), since its `rack.toml` has a key that it does not know; it uses every other can as before.

A library's `rack.toml` has a line for [`const-eval`](cli.md#the-manifest), or `can prepare` refuses it (rule `manifest`): without `const-eval = true`, a proof of a crate that uses the library may not know the value of
one of its constants, and only the library can change that. Its own `BUILD.bazel` carries the setting, so a project that depends on it declares nothing.

The can archive is a gzip-compressed tar of `NAME-VERSION/` and everything
below it, in lexical order of path, folders 0755 and files 0644, uid and gid 0
with no names, every time 0, and a gzip header with no time or name. rack downloads it from
`cans.rattlerack.com`, as it does the catalog.

### What a can's build may take

The registry builds and tests a can that it has not seen before, within limits of its own. `rack can prepare` has the same, to show
beforehand what the registry will see. No other command has them, so a can may pass `rack test` and not these:

| | At most |
|---|---|
| Time | 4 hours |
| Memory | 32 GiB |
| Processors | 12 |
| Processes and threads | 1024 at once |
| Files that it writes | 16 GiB in all, 10 GiB in one |
| Output | 64 MiB |
| One test | 60 seconds |

A build, or a run of the tests, that passes one of the first six is `UNFINISHED`, and the message names the limit; a test that passes the last has failed, as one that `timed out`. What it writes is what it makes of the can and of the cans below it, and the files of its tests. When that is
too much, move tests of what the crate makes public into a library of their own that uses it, or split the crate into several.

### A can with a key that an older rack does not know

A crate may declare [`large`](cli.md#the-manifest) in its `rack.toml`, and its own `BUILD.bazel` carries that setting too. Whoever
uses the crate or installs the program then needs rack 0.337 or newer. The catalog does not say so, and an older rack picks the can as any other; it
refuses it with `INTEGRITY` (exit 4) once it has fetched it, also where another can of the project needs it:

```text
error: can frames@1.0.0 has an invalid rack.toml: line 8: large: is not a known field
```

[`links`](cli.md#one-crate-for-each-c-library) is no such key: only a crate with a build script may have it, and each rack that takes such a can knows it.

The can is as it was published: [update rack](../how-to/install-rack.md#update-and-remove), and it is taken. A newer rack says so itself
for a key that it does not know. An older one uses every other can as before.

### A can that an older rack does not take

Cans with a [build script](cli.md#build-scripts) or with [C](cli.md#foreign-code) came later than others. A rack knows both if `rack add --help` names `--build`. The catalog does not say which cans have
them, and an older rack refuses such a can with `INTEGRITY` (exit 4) once it has fetched it, also where another can of the project needs it:

```text
error: can snakebyte@1.0.0 holds build.rt, which a can may not
error: can snakebyte@1.0.0 has a BUILD.bazel that is not what rack generates from its rack.toml and sources
```

The can is as it was published: [update rack](../how-to/install-rack.md#update-and-remove), and it is taken. The project needs a toolchain that can run a build script too, one that the can was checked with.
Where it selects another, each rack says so before it fetches anything.

### A can with large proof results

The registry publishes what it proved of a can, and a build takes that in place of proving it again. Where these proof results take more than 256 MiB, whoever
uses the crate or installs the program needs rack 0.458 or newer, also where another can of the project needs it. The catalog does not say so, and an older
rack picks the can as any other; it refuses it with `INTEGRITY` (exit 4), and uses every other can as before. [Update rack](../how-to/install-rack.md#update-and-remove), and the can is taken.

### A can that an older rack does not list

Some cans are of a kind that a rack from before it does not know. They stand in a list beside the catalog, and so does each can that needs such a can. They are:

- a can under another licence than Apache-2.0, MIT, BSD-2-Clause, BSD-3-Clause, ISC and Zlib, or under an expression such as `MIT OR Apache-2.0`;
- a can whose version has more than three numbers of nine digits, such as `0.1.0-preview.23` or `2.0.9+zstd.1.5.5`;
- a can with [programs in `src/bin/`](cli.md#several-programs-in-one-package), or whose build script leaves [files beside them](cli.md#files-beside-an-installed-program). It needs rack 0.439 or newer;
- a can that is given one of [Rattle's libraries](cli.md#rattles-libraries) beside `std`, for itself, its tests or its build script. It needs rack 0.439 or newer;
- a can without a build script that has [licences or notices](#licence-files) by names that an older rack does not take, such as `THIRD_PARTY.md` or a folder `licenses`. It needs rack 0.492 or newer.
  Every rack takes `LICENSE` and `NOTICE`. Under any other licence than those six alone, a file beside them whose name begins with `LICENSE`, `LICENCE`, `COPYING` or `UNLICENSE`, such as
  `LICENSE-MIT`, does not need that rack either;
- a can whose `rack.toml` says [how it is compiled](cli.md#how-a-crate-is-compiled), by `crate-features`, `crate-edition` or `crate-env`, or names [`license-files`](#licence-files). It needs rack 0.500 or newer.

rack 0.409 and older never read that list. They use every other can as before, and of a can whose newest version they cannot use they take the newest that they can. Of the others they say:

| Command | What rack 0.409 and older say |
|---|---|
| `rack info gnu` | `the catalog lists no can gnu` |
| `rack add gnu@1.0.0` | `the catalog lists no release gnu@1.0.0` |
| `rack add prism@0.1.0-preview.23` | `"prism@0.1.0-preview.23" is not NAME@MINIMUM, a can's name and a canonical version` |
| any that uses the lock, in a project that a newer rack locked | `rack.toml asks for gnu@1.0.0, which the catalog does not list`; where a version has more than three numbers, that `rack.toml` is not valid |

A newer rack reads the list, and each record in it says which rack is the oldest that can use the can. Where yours is older, it uses every other can, and `info`, `add`, `install` and `lock` say of that one:

```text
error: tools 3.0.0 needs rack 0.500.0 or newer: update rack
```

`rack info NAME --json` has such versions of a can that has others too in `needLaterRack`: `[{version, rack}]`.

In each case the can is there: [update rack](../how-to/install-rack.md#update-and-remove), and it is found. The lock stays as it is.

### A registry without that list

A rack newer than 0.409 takes a catalog only with the list that stands beside it, also when the list is empty. Otherwise somebody could leave the list out and hide that a can in it
was withdrawn. A mirror that serves the catalog alone is refused with `INTEGRITY` (exit 4), and rack goes on trusting the catalog that it had:

```text
error: catalog refused: the registry serves catalog 12 without the list of cans that stands beside it, https://HOST/catalog/cans/12.json, and rack takes all of them or none
```

A mirror has to serve `/catalog/cans/` as it does `/catalog/platforms/`. With `--offline` rack uses the catalog that it has.

## Licences

A can may be under any licence of the [SPDX licence list](https://spdx.org/licenses/) 3.29.0 that the Open Source Initiative has approved, that the
Free Software Foundation lists as free, or that Fedora allows for code; Libpng is taken too. `license` in `rack.toml` is its identifier, or an expression:

| Expression | Meaning |
|---|---|
| `GPL-3.0-or-later` | that licence |
| `MIT OR Apache-2.0` | whoever uses the can chooses one |
| `MPL-2.0 AND BSD-3-Clause` | both hold |
| `GPL-2.0-only WITH Classpath-exception-2.0` | the licence with an [exception of the SPDX list](https://spdx.org/licenses/exceptions-index.html) |
| `(MIT OR Apache-2.0) AND ISC` | parentheses group; without them `AND` binds before `OR` |

rack refuses anything else, and names it: an identifier that is not in the list, one that none of the three has as open source, one that SPDX has withdrawn, `+`, and
`LicenseRef-`. `GPL-3.0` and the like do not say which licence is meant: write `GPL-3.0-only` or `GPL-3.0-or-later`.

### Licence files

A can has its author's licences, notices and lists of authors as they are. They are known by their names, in any case:

- files whose names begin with `LICENSE`, `LICENCE`, `COPYING`, `UNLICENSE`, `COPYRIGHT`, `NOTICE`, `THIRD_PARTY`, `THIRD-PARTY`, `THIRDPARTY`, `AUTHORS`, `CONTRIBUTORS`, `PATENTS`, `CREDITS`, `ACKNOWLEDG` or `ATTRIBUTION`;
- everything in a folder `licenses`, `licences` or `notices`.

Those beside `rack.toml` are taken, and each of the repository's root whose name is not there: a can in `crates/wire` has the repository's `NOTICE`, unless `crates/wire` has one.

A file in another folder is taken where `rack.toml`, the author's or a recipe's, names it, by its path from the repository's root:

```toml
license-files = ["third_party/zlib-LICENSE.md", "data/UNICODE.txt"]
```

The can has it in its folder of licences under that path, here `LICENSES/third_party/zlib-LICENSE.md` and `LICENSES/data/UNICODE.txt`, or in `licenses/` where the can has that folder already. At most 64 can be named.
A named file that is not there, is a link or a folder, or is one that no can holds refuses the can (rule `files`), since it was asked for. Name all that the author asks to keep with copies.

rack shows these files and the licence that `rack.toml` declares, and compares neither with the other. What the files say is the author's to answer for, and no can is refused for what they say. A can without
a licence file is taken too, and `rack can list` and `rack can prepare` say that it has none. What a can cannot hold is left out and named with the reason: a link, a file of more than 4 MiB, a `BUILD`
file, a [name that no can holds](#names-of-files), and a name that differs only in case from another's.

### What a licence asks

Some licences ask something of whoever passes on a program made with the can, beyond keeping its notices: to give the source of the can or of the whole program,
or to pass changes on under the same terms. The GPL, LGPL, AGPL, MPL and EPL do. `rack add` says so in a line for each can that it brings to the program, also one that the added can needs:

```text
gnu 1.0.0 is under GPL-3.0-or-later, which asks something of whoever passes on a program made with it: read its licence before you do
```

`rack info` says it of one can. Of an expression with `OR` it is said only if every choice asks something, and of a can added with `--test` it is not said, since a program has nothing of what its
tests alone use. A licence that this rack does not know, which a newer registry may take, is said to be unknown. The line is there to make you read the licence. rack does not judge what it asks of you, nor whether two licences go together.

## A can's page

Each can has a page on [rattlerack.com](https://rattlerack.com):

| Address | Contents |
|---|---|
| `/cans` | every can by its newest active version, with its description, licence, toolchains and status, and a search that [reads words](#how-a-search-reads-words) as `rack search` does |
| `/cans/NAME`, `/cans/NAME/VERSION` | the can's README, a link to its source at the published commit, versions, status and reason, licence, dependencies, dependents, toolchains, archive and proof reports; and, for a version that a [recipe](#recipes) packages, that the registry adds the packaging, with links to the recipe's files; and the [`packages`](#the-index-of-cans) that a build of it needs on the computer, by their names on Ubuntu, where there are any |
| `/cans/NAME/docs`, `/cans/NAME/VERSION/docs` | [its documentation](#where-a-crates-documentation-is) |
| `/cans/NAME/VERSION/source` | the files of its archive |

HTML in a README, a guide or a description is shown as text.
