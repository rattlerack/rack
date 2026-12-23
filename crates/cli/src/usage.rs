//! The help texts of rack's commands.

pub const USAGE: &str = r#"Usage: rack [--json] [--offline] COMMAND [ARGUMENTS]
       rack --version | --help

Commands:
  init NAME --kind bin|lib [--sdk ID]
                     make a new project in the folder NAME
  setup              install rack and its SDK for this user, first on PATH
  self check         look for a newer rack
  self update        replace rack by its newest release
  self uninstall --yes
                     remove rack and everything it keeps
  doctor             check this host, rack itself, the trust state and the
                     default SDK
  sdk list           list installed SDKs and, online, the catalog's SDKs
  sdk install ID     install SDK ID from the signed catalog
  sdk default ID     make installed SDK ID the default for new projects
  sdk remove ID      remove installed SDK ID
  sdk use ID         select installed SDK ID for the project here
  add NAME@MINIMUM   add a can to rack.toml as a direct dependency
  remove NAME        remove a direct dependency from rack.toml
  update NAME@MINIMUM
                     change a direct dependency's minimum and lock
  lock [--regenerate]
                     resolve the graph with Bazel and write rack.lock
  deps               show the locked graph
  fetch              cache every locked input for offline use
  check [NAME]       check the code quickly while you edit it
  build              build from the lock, every proof checked
  test               run the tests from the lock, every proof checked
  verify             check every proof again from scratch
  run [-- ARGS...]   build the program and run it confined
  cache prune        remove cached archives nothing needs
  can list           show the files this library's can holds, and what it
                     leaves out
  can prepare --out DIR
                     check, build and test this library from its lock and
                     write its candidate submission to DIR
  search [QUERY]     search the catalog's cans by name and description
  info NAME          show a can's release (--version V for another)
  registry ...       the registry maintainer's commands (rack registry --help)

A rattle can (a can, for short) is a Rattle library published in rack's
registry: its source, specifications and proofs in one archive that never
changes, every proof checked before it is published and again when you build.

Flags:
  --json      print one JSON result on stdout: {"ok":true,"result":...} or
              {"ok":false,"error":{"code","message","details"}}
  --offline   use no network (doctor, sdk list, search, info, deps, check,
              build, test, verify and run only); needs a cached catalog and
              the inputs
  --version   print the rack version and exit
  --help      print this help and exit

Exit status: 0 success, 2 invalid invocation, 3 missing SDK, host or cache
prerequisite, 4 network, authenticity or revocation, 5 resolution, 6 build,
test or proof, 7 I/O or concurrent operation, 8 policy, 9 internal.

Rattle is experimental research software; a proof rack reports is checked by
that research toolchain, not a production-safety guarantee.
"#;

pub const SDK_USAGE: &str = r#"Usage: rack [--json] [--offline] sdk list
       rack [--json] sdk install ID
       rack [--json] sdk default ID
       rack [--json] sdk remove ID
       rack [--json] sdk use ID

  list      installed SDKs with their target, status, default flag and digest;
            online, also the catalog's SDKs (--offline allowed)
  install   refresh the signed catalog, fetch and verify SDK ID's archive,
            check it and install it; an SDK installed from the same archive
            is checked again
  default   make installed, active SDK ID the default for new projects
  remove    remove installed SDK ID unless it is the default or in use
  use       select installed, active SDK ID for the project in this folder,
            in its rack.toml; its lock is then stale
"#;

pub const DOCTOR_USAGE: &str = r#"Usage: rack [--json] [--offline] doctor

Checks each host prerequisite (Ubuntu 24.04, x86-64 with AVX2, 12 GiB of
memory, 10 GiB of disk free or held by rack, bash, coreutils, GCC,
bubblewrap, delegated cgroups v2 and a working sandbox), the trust state, the
default SDK, and rack itself: its release line, the newest release the last
check found, and its setup. Exits with status 3 when any check fails. It
installs nothing.
"#;

pub const SETUP_USAGE: &str = r#"Usage: rack [--json] setup [--sdk ID|none] [--no-modify-path]

Installs the rack you run for this user, and the SDK it ships with: rack goes
to ~/.local/share/rattlerack/bin, which your shell's startup files then put
first on PATH, and the SDK becomes the default when there is none. Run again,
it repairs what is missing. It needs no root.

  --sdk             another SDK to install, or none
  --no-modify-path  leave the startup files alone

A rack that a package manager installed is linked to, not copied: its manager
updates and removes it.
"#;

pub const SELF_USAGE: &str = r#"Usage: rack [--json] self check
       rack [--json] self update
       rack [--json] self uninstall --yes

  check       look for a newer release on this rack's channel
  update      replace the installed rack by the newest release of its channel,
              once the signatures of the registry's charter and manifest and
              the archive's digest verify against the roots rack was built with
  uninstall   remove rack, its SDKs, cache and settings, and the lines rack
              setup added to your shell's startup files

Once a day, after a command, rack looks for a newer release in the background
and a later command tells you of it. It never does in CI, with --offline, or
with RACK_SELF_UPDATE_CHECK=off. A rack built from source has no release line:
it checks nothing and has nothing to update from.
"#;

pub const INIT_USAGE: &str = r#"Usage: rack [--json] init NAME --kind bin|lib [--sdk ID]

Makes the project NAME in a new folder NAME here: rack.toml, the kind's
template (src/main.rt for bin, src/lib.rt with LICENSE for lib,
specs/ and proofs/), the generated MODULE.bazel and BUILD.bazel, a
.gitignore and a README. It overwrites nothing and makes no lock. Below a
rack-workspace.toml, the project is added to the workspace's members.

  --kind   bin for a program, lib for a library
  --sdk    the installed SDK to use; by default, the workspace's, or else the
           default SDK

NAME is a-z, then up to 47 of a-z, 0-9 and _, the last not _. A name that is
Rattle's, its library's, a Bazel module's in the SDK or rack's own is refused,
so that a library can be published as a can under the name it has.
"#;

pub const PROJECT_USAGE: &str = r#"Usage: rack [--json] add NAME@MINIMUM
       rack [--json] remove NAME
       rack [--json] update NAME@MINIMUM
       rack [--json] sdk use ID
       rack [--json] lock [--regenerate]
       rack [--json] [--offline] deps
       rack [--json] fetch
       rack [--json] [--offline] check [NAME] [--member MEMBER | --all]
       rack [--json] [--offline] build | test | verify [--member MEMBER | --all]
       rack [--offline] run [--member MEMBER] [-- ARGUMENTS...]
       rack [--json] cache prune

Each runs in the project folder it is started in. A workspace is a folder with a
rack-workspace.toml that lists the folders of its members, projects that use
each other from source under one lock. In a member's folder, check, build, test
and verify are for that member; at the workspace's top, for all of them.

  --member  only for the member of this name
  --all     for every member, each after those it depends on

  add       make NAME@MINIMUM a direct dependency in rack.toml; the release
            must be active and checked with the project's SDK; no resolution
  remove    remove a direct dependency from rack.toml
  update    change a direct dependency's minimum and lock, as one transaction
  sdk use   select installed SDK ID for the project, or for every member of
            its workspace
  lock      resolve the graph with Bazel from the signed catalog and write
            rack.lock and the generated MODULE.bazel and BUILD.bazel;
            --regenerate replaces generated files edited by hand, keeping
            a copy in .rack/reports/
  deps      show the locked graph, each can direct or transitive
  fetch     cache and check every locked input, for later offline use
  check     check the code quickly while you edit it: its types, contracts
            and every open goal, or only those of the functions whose
            names start with NAME and of what they use; it builds nothing
            and runs no test, and its pass is not a build's
  build     build from the lock, every proof checked: a program to
            .rack/out/NAME, a library to .rack/out/NAME.EXT
  test      run the tests from the lock, every proof checked
  verify    check every proof of the graph again from scratch, and write
            .rack/reports/trust-report.md
  run       build the program and run it confined with ARGUMENTS; rack exits
            with its status, or 128 plus the signal that ended it
  cache prune
            remove cached archives that no operation or installed SDK needs,
            and what quick checks prepared of SDKs

rack never re-locks on its own: a stale lock fails with status 5.
"#;

pub const CACHE_USAGE: &str = r#"Usage: rack [--json] cache prune

Removes the cached can and SDK archives that no running operation holds
and no installed SDK came from, and what quick checks prepared of each SDK
that none is using, which the next check prepares again. The catalog and
trust state stay. A later offline build may need rack fetch again.
"#;

pub const CAN_USAGE: &str = r#"Usage: rack [--json] can list
       rack [--json] can prepare --out DIR

Run in a library project. Its can holds rack.toml, MODULE.bazel, BUILD.bazel,
LICENSE, and README.md and NOTICE if they are there, and everything under src/,
specs/, proofs/ and lemmas/. Nothing else beside rack.toml is in it.

list shows the can's files, what is left out, and which of the can's files are
not as the git commit has them. It needs no lock and builds nothing.

prepare needs a fresh lock and, in a git repository, every file of the can as
the commit has it, so that each machine packs the same. rack checks the frozen
inputs as rack build does, checks the can against the publication policy
(name, files, licence, rack.toml, generated Bazel files, no foreign code),
builds the library with every proof checked and runs its tests, then writes to
DIR, which must not exist or be empty and must lie outside the project:

  NAME-VERSION-SHA256.tar.gz   the canonical source archive
  submission.json              what the maintainer checks the archive against
  source/                      the exact files packed

Submit source/ and submission.json through the registry's pull request; the
archive is not committed. Nothing is uploaded. The same reviewed source
always gives the same archive bytes and SHA-256.

A member of a workspace is prepared as if it were alone: other members that it
uses must be published, and are taken from the registry. The lock made for that
is written to DIR too, as rack.lock.
"#;

pub const SEARCH_USAGE: &str = r#"Usage: rack [--json] [--offline] search [QUERY]

Lists the cans of the verified catalog whose name or description contains
QUERY, ignoring case (every can without one), each by its newest active
release, sorted by name, at most 100. Online it refreshes the signed catalog
first; --offline uses the cached one.
"#;

pub const INFO_USAGE: &str = r#"Usage: rack [--json] [--offline] info NAME [--version VERSION]

Shows a can's release from the verified catalog: its owner and publisher,
licence, dependencies, whether anyone but its author and the registry's
maintainer reviewed it, the SDKs it was checked against with their proof
reports, its archive's digest and its status, with every version of the
can. Without --version it shows the newest active version; with it, that
exact release, whatever its status.
"#;

pub const REGISTRY_USAGE: &str = r#"Usage: rack [--json] registry COMMAND OPTIONS

The registry maintainer's commands. Each works on the local registry DIR,
a git repository or a folder of one, and its catalog state in
release/catalog-state; none uploads, deploys or signs on its own.

  init --repo DIR --registry-id UUID --origin URL --release-registry URL --source-repo URL --public-key KEY --review required|optional
      start the catalog state of a new registry (KEY: base64 Ed25519 public key);
      optional review is only for the registry this rack is built for, when that
      one's trust root says so
  validate --repo DIR --submission DIR
      review a committed submission against the publication policy and ledger
  build --repo DIR --submission DIR --sdk ID --out DIR
      review it again, then build it with every proof checked and run its
      tests with installed SDK ID, writing its archive, proof report, release
      record and build evidence to OUT for upload
  publish --repo DIR --build DIR
      catalogue a checked build after fetching its uploaded archive and proof
      report and comparing them byte for byte
  add-sdk --repo DIR --record FILE
      add an SDK release, after fetching its uploaded archive and checking it
  snapshot --repo DIR --sequence N --out DIR
      write the next catalog payload, OUT/payload.json, and the static site,
      OUT/site, for signing and deployment
  sign --payload FILE --key FILE [--previous FILE] --out FILE
      sign a payload offline; --previous is the signed snapshot it follows
  yank|unyank|revoke --repo DIR --name NAME --version V --reason TEXT
      stop new resolution of a release, restore it, or block every use of it
  yank-sdk|unyank-sdk|revoke-sdk --repo DIR --id ID --reason TEXT
      the same for an SDK
  owner --repo DIR --name NAME --owner LOGIN --reason TEXT
      give a can another owner, after the transfer's own review

A revoked release or SDK never changes again. Every change is a new event in
the ledger; nothing is ever removed or replaced.
"#;
