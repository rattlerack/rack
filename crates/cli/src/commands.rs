//! The table of rack's commands: what each takes, does and gives. The command line, the help, the
//! help as JSON and `--input` are all read from it.

use crate::json::J;

/// How many values an argument takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Many {
    One,
    Optional,
    /// One or more.
    Several,
}

/// An argument that stands by its place.
#[derive(Debug, Clone, Copy)]
pub struct Param {
    /// Its name in `--input` and in the code.
    pub field: &'static str,
    /// Its name in the usage, such as `NAME@MINIMUM`.
    pub shown: &'static str,
    pub many: Many,
    pub what: &'static str,
}

/// A flag of one command.
#[derive(Debug, Clone, Copy)]
pub struct Flag {
    /// Without its dashes; its name in `--input` too.
    pub name: &'static str,
    /// What its value is called; `None` when it takes none.
    pub value: Option<&'static str>,
    /// Whether the command cannot do without it.
    pub needed: bool,
    /// What it means; [`OWN`] for one that only rack gives itself, which no help lists.
    pub what: &'static str,
}

/// One command.
#[derive(Debug, Clone, Copy)]
pub struct Command {
    /// `build`, or `toolchain install`.
    pub name: &'static str,
    pub params: &'static [Param],
    pub flags: &'static [Flag],
    /// Whether it takes `--offline`.
    pub offline: bool,
    /// Whether it takes `--json`: a program that rack runs owns stdout.
    pub json: bool,
    /// Whether it takes arguments after `--`.
    pub rest: bool,
    /// Whether it runs something in the sandbox, for which rack needs a delegated scope.
    pub confines: bool,
    /// The steps it reports, in order; none for a command that is over at once, which tells only its
    /// answer.
    pub steps: &'static [&'static str],
    /// What it does, in a line.
    pub what: &'static str,
    /// The rest of its help.
    pub more: &'static str,
    /// The fields of its result.
    pub result: &'static str,
}

/// The meaning of a flag that only rack gives itself.
const OWN: &str = "";

const PLAIN: Command = Command { name: "", params: &[], flags: &[], offline: false, json: true, rest: false, confines: false, steps: &[], what: "", more: "", result: "" };

const fn needed(field: &'static str, shown: &'static str, what: &'static str) -> Param {
    Param { field, shown, many: Many::One, what }
}

const fn flag(name: &'static str, value: &'static str, needed: bool, what: &'static str) -> Flag {
    Flag { name, value: Some(value), needed, what }
}

const fn switch(name: &'static str, what: &'static str) -> Flag {
    Flag { name, value: None, needed: false, what }
}

const TOOLCHAIN_ID: Param = needed("id", "ID", "the toolchain's id, such as 0.1.0");
const CANS: Param = Param { field: "cans", shown: "NAME@MINIMUM", many: Many::Several, what: "a can and its least version, such as example@1.0.0; several are changed together or not at all" };
const MEMBER: Flag = flag("member", "MEMBER", false, "only the workspace's member of this name");
const BIN: Flag = flag("bin", "NAME", false, "only the program of this name, of a package that has several");
const ALL: Flag = switch("all", "every member of the workspace, each after those it depends on");
/// Of a command that runs with another toolchain than the project's, which stays as it is.
const WITH: Flag = flag("toolchain", "ID", false, "with this published toolchain, promoted or not; the project stays as it is");
const RECIPE: Flag = flag("recipe", "FILE", false, "the rack.toml that packages a crate whose author does not: a recipe of the index");
const LEAVE_OUT: Flag = flag("leave-out", "NAME[,NAME]", false, "with --recipe, attributes of the author's BUILD.bazel that the can goes without");
const SHARED: Flag = flag("shared", "DIR", false, "take the toolchain's own libraries compiled from DIR, where the first check puts them");
const DOWNLOADS: Flag = flag("downloads", "DIR", false, "what the build scripts may take of the network, downloaded before: each file as DIR/SHA256/NAME");
const REPO: Flag = flag("repo", "DIR", true, "the registry's folder");
const NAME: Flag = flag("name", "NAME", true, "the can");
const VERSION: Flag = flag("version", "V", true, "its version");
const INDEX: Flag = flag("index", "INDEX", true, "a checkout of the index of cans");
const SOURCE: Flag = flag("source", "CLONE", true, "a clone of the repository that the index names for the version");
const REASON: Flag = flag("reason", "TEXT", true, "why, for the ledger");
const TOOLCHAIN: Flag = flag("id", "ID", true, "the toolchain");

const STATUS_OF_A_TOOLCHAIN: &[Flag] = &[REPO, TOOLCHAIN, flag("platform", "PLATFORM", false, "only its file for this platform, such as macos-arm64"), REASON];
const AN_EVENT: &str = "{event, change, path}";
const LEDGER: &str = "Every change is a new event in the ledger; nothing is ever removed or replaced.";

/// The headings that `rack --help` lists commands under, each with its commands in order.
const SECTIONS: &[(&str, &[&str])] = &[
    ("Start", &["init", "setup", "doctor"]),
    ("Work on a project", &["check", "test", "build", "run", "trace", "verify", "doc", "path", "lsp", "skills"]),
    ("Its cans", &["search", "info", "add", "remove", "update", "lock", "deps", "fetch"]),
    ("Programs", &["install", "uninstall"]),
    ("Submit a crate", &["can list", "can prepare"]),
    ("Toolchains", &["toolchain list", "toolchain update", "toolchain install", "toolchain default", "toolchain remove", "toolchain use"]),
    ("rack itself", &["self check", "self update", "self uninstall", "cache list", "cache prune", "proofs export", "proofs import", "proofs remove"]),
];

pub const COMMANDS: &[Command] = &[
    Command {
        name: "init",
        params: &[needed("name", "NAME", "the project's name, and its new folder's: a-z, then up to 47 of a-z, 0-9 and _, the last not _")],
        flags: &[flag("kind", "bin|lib", true, "bin for a program, lib for a library crate"), flag("toolchain", "ID", false, "the toolchain to use, installed first if it is not; by default, the workspace's, or else your default, or the promoted one where you have none"), switch("skills", "with the skills for an AI agent, as rack skills writes them")],
        what: "make a new project in the folder NAME",
        more: "Makes rack.toml, the kind's template (src/main.rt for bin, src/lib.rt with LICENSE for
lib, specs/ and proofs/), the generated MODULE.bazel and BUILD.bazel, a .gitignore and a
README. It overwrites nothing and makes no lock. Below a rack-workspace.toml, the project
is added to the workspace's members; where they would be no workspace with it, nothing is
made.

A name that is Rattle's, its library's, a Bazel module's in the toolchain or rack's own is
refused, so that a crate can be published as a can under the name it has.",
        result: "{path, name, toolchain}; with --skills, skills: the files of the skills that it wrote",
        ..PLAIN
    },
    Command {
        name: "setup",
        flags: &[flag("toolchain", "ID|none", false, "another toolchain to install, or none"), switch("no-modify-path", "leave the startup files alone")],
        steps: &["catalog", "promotions", "program", "download", "unpack", "try tools", "install", "check"],
        what: "install rack and its toolchain for this user, first on PATH",
        more: "Installs the rack you run for this user, and the toolchain that is promoted for this
computer: rack goes to ~/.local/share/rattlerack/bin, which your shell's startup files
then put first on PATH, and the toolchain becomes the default for new projects. Where you
have an older default, it asks at a terminal, and keeps yours elsewhere. Run again, it
repairs what is missing. It needs no root.

A rack that a package manager installed is linked to, not copied: its manager updates
and removes it.",
        result: "{version, program, manager, pathEdits, toolchain}",
        ..PLAIN
    },
    Command {
        name: "doctor",
        confines: true,
        offline: true,
        what: "check this host, rack itself, the trust state and the default toolchain",
        more: "Checks each host prerequisite (Linux on x86-64 with AVX2, 12 GiB of memory, 15 GiB of disk
free or held by rack, bash, coreutils, GCC, the C libraries, bubblewrap, delegated cgroups
v2 and a working sandbox), the trust state, the default toolchain, and rack itself: its
release line, the newest release the last check found, and its setup. It fails when any
check fails. It installs nothing.",
        result: "{host: {os, arch}, toolchain, checks: [{name, status, message}]}",
        ..PLAIN
    },
    Command {
        name: "check",
        confines: true,
        params: &[Param { field: "name", shown: "NAME", many: Many::Optional, what: "check only the functions whose names start with NAME, and what they use" }],
        flags: &[MEMBER, BIN, ALL, WITH],
        offline: true,
        steps: &["inputs", "check"],
        what: "check the code quickly while you edit it",
        more: "Checks the types, contracts and every open goal of the project and its tests. It builds
nothing and runs no test, and its pass is not a build's.",
        result: "{target, only, toolchain, openGoals, proofsChecked}; in a workspace, members: [{name, target}]",
        ..PLAIN
    },
    Command {
        name: "test",
        confines: true,
        params: &[Param { field: "name", shown: "NAME", many: Many::Optional, what: "run only the test of this name, or all whose names contain it" }],
        flags: &[MEMBER, BIN, ALL, switch("again", "run the tests even where nothing has changed since they passed"), WITH],
        offline: true,
        steps: &["inputs", "proof results", "build and tests"],
        what: "run the tests from the lock",
        more: "Every proof is checked, or its result taken as rack build takes it. In a member's folder
of a workspace it is for that member, and at the workspace's top for all of them. A
project without tests is built, and passes.

Where the files, the lock, the toolchain, the build's options and rack are the same as
when the tests last passed, rack says when that was and runs nothing. A test that fails
only now and then, because of time or threads, goes on passing so: --again runs it.

NAME is as rack prints it, such as wire::tests::adds, or a part of that. The same is built
and proved as without it. rack says which tests ran and how many did not, and fails when
no test has the name.",
        result: "{target, tests, notRun, unchangedSince, passed, only, notProved: [{name, version, provedOn}], checkedWith: [{name, version, toolchain}], testsNotProved}, unchangedSince null for tests that ran; in a workspace, members: [{name, target, tests, notRun, unchangedSince}]",
        ..PLAIN
    },
    Command {
        name: "build",
        confines: true,
        flags: &[MEMBER, BIN, ALL, WITH],
        offline: true,
        steps: &["inputs", "proof results", "build", "result"],
        what: "build from the lock",
        more: "Every proof is checked, or its result taken where the compiler, the step's arguments and
all that it reads are the same: the result of an earlier build of yours, one you
imported, or the one the registry publishes with a can. rack says how many it took.

A can whose proofs the registry has not published for this platform is built without them,
unless `rack verify` proved it here: rack warns of it by name, and proves your own code
against what it promises. A program that uses one is not proved as a whole.

rack prints the path of the program, or of a library crate's compiled interface, which is
in rack's cache; `rack path` prints it again. Where the files, the lock, the toolchain,
the build's options and rack are the same as for the last build, that one is used, and
rack says so. rack never locks again on its own: a stale lock fails with status 5.",
        result: "{target, artifactPath, unchangedSince, verdict, reach, toolchain, proofsChecked, proofResults: {proved, taken, imported, published}, notProved: [{name, version, provedOn}], checkedWith: [{name, version, toolchain}], testsNotProved}, unchangedSince null for a new build, reach only of a Mac's program: {target, startsThreads, notes, threadNotes}, threadNotes only of a program that can start threads; in a workspace, members: [{name, target, artifactPath, unchangedSince, verdict, reach}]",
        ..PLAIN
    },
    Command {
        name: "run",
        confines: true,
        flags: &[MEMBER, BIN, WITH],
        offline: true,
        json: false,
        rest: true,
        steps: &["inputs", "proof results", "build", "result"],
        what: "run the program, built first if anything changed",
        more: "Starts the program that the last build made when its files, its lock, the toolchain, the
build's options and rack are the same as then, and builds it first otherwise. It says
which, and what has changed. A program that rack did not build here, or that was changed
since, is never started. rack then becomes the program: it runs in the current folder,
with your files, variables, terminal and network, for as long as it likes, and its exit
status is its own. So it, and the code of every can in it, can do whatever you can. Only
its build is confined.",
        ..PLAIN
    },
    Command {
        name: "path",
        params: &[Param { field: "what", shown: "WHAT", many: Many::Optional, what: "log, report, docs or toolchain; without it, what was built" }],
        flags: &[MEMBER, BIN],
        offline: true,
        what: "print where what was built is, or a log",
        more: "Prints one path on stdout and nothing else there, so a script can use it, as in
cp \"$(rack path)\" ~/programs/demo. rack keeps all that it makes for a project in its
cache, and nothing in the project.

  rack path            the program, or a library crate's interface, of the last build
                       that passed; stderr says when that was
  rack path log        the log of the last command that failed, or of the last one
  rack path report     the trust report of the last rack verify
  rack path docs       the first of the pages that rack doc wrote
  rack path toolchain  the folder of the toolchain that the project selects, with the
                       library's sources in rattle/library/ and its commands in bin/

It waits for no other command, and makes and installs nothing: what is not there fails
with status 3.",
        result: "{path, builtAt}, builtAt null but for what was built",
        ..PLAIN
    },
    Command {
        name: "trace",
        confines: true,
        flags: &[
            MEMBER,
            BIN,
            switch("as-built", "trace a copy of the finished program, without the functions that were inlined"),
            flag("probes", "FILE", false, "what to time and count, in the tracer's own lines; by default, each function of your crates"),
            flag("rows", "N", false, "the most rows of each table; by default, 26"),
            flag("viewer", "FILE", false, "write the trace to FILE too, for a viewer such as chrome://tracing"),
        ],
        offline: true,
        rest: true,
        steps: &["inputs", "proof results", "build", "result", "copy", "report"],
        what: "run the program confined and show where its time goes",
        more: "It builds the program with your functions kept apart, runs it with probes, and shows the
time of each phase and function, what each thread waited for, and the longest chain of
waits. No proof covers what runs, and the program that rack build made stays as it is.
What the program writes goes to stderr. It is given none of your files, and has 60
seconds and 1 GiB of trace; when either ends, or you press Ctrl-C, the report covers what
ran until then.",
        result: "{program, status, stopped, asBuilt, proved, notes, report, viewer}",
        ..PLAIN
    },
    Command {
        name: "lsp",
        flags: &[switch("antt", OWN), switch("types", OWN), flag("bin", "NAME", false, OWN)],
        json: false,
        what: "serve an editor: errors and unproved goals on their lines",
        more: "Speaks the Language Server Protocol on stdin and stdout, for an editor to start. When a
file of a project is opened or saved, it runs `rack --offline check` and marks each error
and each unproved goal on its line. In .rt files it answers hover and definition from the
sources. It passes hover, definition, formatting and colours of .antt files on to the AnTT
of the project's toolchain.",
        ..PLAIN
    },
    Command {
        name: "skills",
        what: "tell an AI agent how to work here: write its skills into the project",
        more: "Writes three skills in the Agent Skills format, for the project's toolchain: rattle and
antt for the language and its proofs, and rack for these commands. They go to
.agents/skills, with links to them in .claude/skills. In a workspace they go to its top.
Commit them with the project.

Run it again after `rack toolchain use`, or with a newer rack, to bring them up to date.
When a file is not as rack wrote it, rack writes nothing and names it.",
        result: "{toolchain, written, unchanged, removed}: the files' paths",
        ..PLAIN
    },
    Command {
        name: "verify",
        confines: true,
        flags: &[MEMBER, BIN, ALL, flag("proof-files", "DIR", false, "keep every step's proof files in DIR, a new or empty folder"), WITH],
        offline: true,
        steps: &["inputs", "proofs", "trust report"],
        what: "check every proof again from scratch",
        more: "Checks every proof of the graph, taking no result that was kept, imported or published,
and writes a trust report: what was checked, and what that trusts. It prints the report's
path, and so does `rack path report`.

With --proof-files it proves the toolchain's own library and logic too, and leaves in DIR
all that AnTT checked, for a program that checks it again, such as Rattle's recheck. On
Linux alone. That takes more time, memory and disk; the command reference says how much.",
        result: "{toolchain, lockSha256, proofsChecked, testsNotProved, assumed: [{by, crate, function, symbol, declaration}], notWhole, buildScripts, trustReportPath, proofFilesPath}; in a workspace, members: [{name}]",
        ..PLAIN
    },
    Command {
        name: "doc",
        flags: &[MEMBER, BIN, ALL, switch("private", "the private items of the project's own crates too"), switch("open", "show the pages in your browser"), flag("out", "DIR", false, "write the pages to DIR, and not to rack's cache: a new folder, or one with pages that this wrote")],
        offline: true,
        steps: &["inputs", "pages"],
        what: "write the reference pages of the project and its cans",
        more: "Writes a first page and one for each crate, in rack's cache, and prints the first one's
path: a crate's items with their contracts, as the source has them, their documentation,
and its files. They are read from the sources that rack build proves, with links between
the crates, and open with no server and no network. It needs a fresh lock and no
toolchain, and proves nothing. What a macro writes is not shown: the page says where one
is called.

A browser that is a snap, as Firefox is on Ubuntu, may not read rack's cache: give it
the pages with --out, in a folder of your home whose name does not start with a dot.",
        result: "{path, crates: [{name, version, own, tests, path}]}",
        ..PLAIN
    },
    Command {
        name: "search",
        params: &[Param { field: "query", shown: "QUERY", many: Many::Optional, what: "words of a can's name or description, or usual names for it; all without it" }],
        offline: true,
        what: "search the catalog's cans by name and description",
        more: "Lists each can that has every word of QUERY, by its newest active release, at most 100:
those with a word in their name first. A word's beginning is enough, sha256 is SHA-256,
and rack knows other names, such as regex for regular expressions. A can, short for rattle
can, is a Rattle crate published in rack's registry: its source, specifications and proofs
in one archive that never changes, every proof checked before it is published. A build
takes the results of that check; rack verify checks all again.",
        result: "{catalogSequence, cans: [{name, description, latest, supportedToolchains}], truncated}",
        ..PLAIN
    },
    Command {
        name: "info",
        params: &[needed("name", "NAME", "the can")],
        flags: &[flag("version", "V", false, "this release, whatever its state; by default the newest active one")],
        offline: true,
        what: "show a can's release",
        more: "Shows where its documentation is, its owner and publisher, licence, dependencies,
whether anyone but its author and the registry's maintainer reviewed it, the toolchains
it was checked against, and its status, with every version of the can. -v adds the
digests and addresses.",
        result: "{catalogSequence, name, version, kind, owner, publisher, description, homepage, docs, license, licenseAsks, licenseUnknown, dependencies, supportedToolchains, proofReports, archive, sourceCommit, sourcePath, reviewed, state, reason, publishedAt, versions, proofScope}",
        ..PLAIN
    },
    Command {
        name: "add",
        params: &[CANS],
        flags: &[switch("build", "for the project's build script"), switch("test", "for the project's tests alone")],
        what: "add cans to rack.toml as direct dependencies",
        more: "Each release must be active. Of one that the registry checked with another toolchain than
the project's, rack says with which. Another member of the workspace is added by its name
alone, in the version it has. Nothing is resolved: the lock is then stale. rack names each
can that this brings to the project whose licence asks something of whoever passes on a
program made with it, as the GPL and the MPL do.

With --build they go to [build-dependencies], for the build script, build.rt. The crate
itself has only those that [dependencies] names too.

With --test they go to [test-dependencies]. The tests can use them and the crate itself
cannot, and whoever uses the crate neither fetches nor proves them.",
        result: "{name, minimum, license, lockStale, licencesThatAsk: [{name, version, license, asking, unknown}], checkedWith: [{name, version, toolchain}]} for one can, {cans: [{name, minimum, license}], lockStale, licencesThatAsk, checkedWith} for several",
        ..PLAIN
    },
    Command {
        name: "remove",
        params: &[Param { field: "cans", shown: "NAME", many: Many::Several, what: "a direct dependency; several are removed together" }],
        what: "remove direct dependencies from rack.toml, whatever they are for",
        result: "{name, removed, lockStale} for one can, {cans: [{name, removed}], lockStale} for several",
        ..PLAIN
    },
    Command {
        name: "update",
        confines: true,
        params: &[CANS],
        steps: &["catalog", "resolve", "cans", "libraries", "write"],
        what: "change direct dependencies' least versions, and lock",
        more: "The manifest and the lock are changed together, or neither.",
        result: "as lock",
        ..PLAIN
    },
    Command {
        name: "lock",
        confines: true,
        flags: &[switch("regenerate", "replace generated files edited by hand, keeping a copy of each")],
        steps: &["catalog", "resolve", "cans", "libraries", "write"],
        what: "resolve the graph and write rack.lock",
        more: "Takes of each can the largest version that is asked for, from the signed catalog, and
writes rack.lock and the generated MODULE.bazel and BUILD.bazel, together or not at all.

A BUILD.bazel that was edited by hand is not replaced: rack names what it says that rack
does not take over, with what to do about each. With --regenerate it is replaced, and the
same is told as notes.",
        result: "{toolchain, catalogSequence, cans: [{name, version, sha256}], lockSha256, checkedWith: [{name, version, toolchain}], notTaken: [{file, line, name, why}]}",
        ..PLAIN
    },
    Command {
        name: "deps",
        offline: true,
        what: "show the locked graph, and why each can is in it",
        result: "{toolchain, cans: [{name, version, sha256, label, dependencies}]}; in a workspace, members: [{name, version, folder, dependencies, buildDependencies, testDependencies}]",
        ..PLAIN
    },
    Command {
        name: "fetch",
        steps: &["inputs", "proof results"],
        what: "cache and check every locked input for offline use",
        result: "{toolchain, cans: [{name, version, sha256}], prepared}",
        ..PLAIN
    },
    Command {
        name: "install",
        offline: true,
        confines: true,
        params: &[Param { field: "program", shown: "NAME[@VERSION]", many: Many::Optional, what: "the program, in this version or its newest" }],
        flags: &[
            flag("path", "DIR", false, "install the program of the project in DIR instead, from its rack.lock"),
            flag("toolchain", "ID", false, "build it with this published toolchain, promoted or not"),
            switch("force", "build and install it though it is there already"),
            switch("verify", "check every proof here, and take no result from the registry or an earlier build"),
            BIN,
            switch("system", "install it for the whole computer, on Linux: run it by sudo"),
            switch(crate::system::NAMESPACES, "with --system: let it make user namespaces, which Ubuntu keeps from programs"),
            switch("hand-over", OWN),
            switch(crate::LIST, "list the installed programs instead"),
        ],
        steps: &["catalog", "promotions", "source", "cans", "proof results", "build", "install"],
        what: "build a program from its source and put its command on PATH",
        more: "Fetches the program's can, checks it against the signed catalog, and builds it on this
computer, in the sandbox, with the versions of its cans that it was published with. The
command is a link in rack's bin folder, which rack setup puts on PATH; it runs as any
program of yours, in no sandbox. Where the version is installed already, nothing is
built. The same command installs a newer version once there is one. If the build fails,
what was installed stays. A build script, the program's own or a can's, runs outside the
sandbox with your rights.

It is built with the newest toolchain that the registry checked it with and that was
promoted for this computer, or with the one that --toolchain names.

With --path, all the programs of a package are installed, and beside them what its
build script left in the folder that RACK_INSTALL_DIR names.

With --system, by sudo, the program lies in /opt/rattlerack, where root alone can
write, and its command in /usr/local/bin. You build it, with your own rights, and root
only puts it in place. Ubuntu lets a program make user namespaces only there, and only
if you say so.

The registry's signed proof results are taken where they are of the very same source.
What this computer lacks of what the program needs is told before anything is built.

--list needs no network: it says what is newer or withdrawn by the catalog last fetched.",
        result: "{name, version, toolchain, command, otherCommands, installed, replaced, proofsChecked, notProved: [{name, version, provedOn}], checkedWith: [{name, version, toolchain}], provedHere, foreign, system, profile, proofResults, onPath}; with --list, {programs: [{name, version, toolchain, project, command, otherCommands, system, state, provedHere, notProved, foreign, newer, withdrawn: [{what, state, reason}]}], catalogSequence}",
        ..PLAIN
    },
    Command {
        name: "uninstall",
        params: &[needed("program", "NAME", "the program")],
        flags: &[switch("system", "one that is installed for the whole computer: run it by sudo")],
        what: "remove an installed program and its command",
        more: "The files of a program that still runs go when rack next installs or uninstalls one.",
        result: "{name, version, runs, mayRun}",
        ..PLAIN
    },
    Command {
        name: "can list",
        flags: &[RECIPE, LEAVE_OUT],
        what: "show the files this crate's can holds, and what it leaves out",
        more: "A can holds rack.toml, MODULE.bazel, BUILD.bazel, README.md if it is there, and
everything under src/, specs/, proofs/ and lemmas/ but for hidden files. It holds its
licences and notices as they are, by the names that people give them, such as
LICENSE-MIT, NOTICE, THIRD_PARTY.md, AUTHORS or a folder licenses: those beside rack.toml,
and those at the repository's root whose names are not there. Nothing else beside
rack.toml is in it. The files that are not as the git commit has them are named. It needs
no lock and builds nothing.

With --recipe, the can is the one that the recipe makes of the crate in this folder of
a clone of its author's repository, as the commit has it.",
        result: "{name, version, files: [{path, sizeBytes}], leftOut, notHeld: [{path, atRoot, why}], fromRoot, repository, commit, notAsCommitted: [{path, state}]}",
        ..PLAIN
    },
    Command {
        name: "can prepare",
        confines: true,
        flags: &[flag("out", "DIR", true, "a folder outside the project, new or empty"), ALL, flag("member", "NAMES", false, "these members of the workspace and those that they use, with commas between them"), RECIPE, LEAVE_OUT, DOWNLOADS],
        steps: &["inputs", "files", "resolve", "libraries", "build", "tests", "pack"],
        what: "check, build and test this crate and write its archive and its table for the index",
        more: "Needs a fresh lock and, in a git repository, every file of the can as the commit has it,
so that each machine packs the same. The can is checked against the publication policy,
built with every proof checked and tested, if it has tests; then DIR gets:

  NAME-VERSION-SHA256.tar.gz   the canonical source archive
  version.toml                 the version's table for the index of cans, when the
                               project is in a repository on GitHub

Add that table to the can's entry in the index by a pull request, once the commit is
pushed. The archive is not submitted: the registry makes it again from the repository at
that commit. Nothing is uploaded. A member of a workspace is prepared as if it were
alone: other members that it uses must be published, and are taken from the registry.
The lock made for that is written to DIR too, as rack.lock.

With --all or --member, several members are prepared for one pull request, each after
those it uses, which need not be published: each is checked as the registry will have it
once it took those before it. DIR gets a folder of each one's name. One that is published
in its version is passed over. One that is refused is named with the reason, and only
those that use it are left out; the command then fails once it is through the others.

With --recipe, the crate is one whose author has no packaging files in the repository.
Run it in the crate's folder of a clone, at the release's commit. The recipe is the
can's rack.toml, and rack makes both Bazel files; the author's own are left out. A build
script for it lies beside the recipe, VERSION.build.rt by VERSION.toml. It needs no lock,
and writes nothing in the clone: the logs are in DIR/reports.

A build script, the crate's own or that of a can below it, runs in rack's sandbox here, as
it does at the registry: with the can's files and the system's programs and libraries,
and without a network, your other files and your variables. rack build and the other
commands give it all of these. What it downloads by the can fetch it finds in --downloads.

What the author says in a BUILD.bazel of their own is compared with the recipe before
anything is built. What only concerns Bazel or speed is told as a note. What changes how
the crate runs or what is proved is refused, with what to do about each: a line for the
recipe, or --leave-out with its name, such as --leave-out processor,crate_features.",
        result: "{archivePath, versionPath, sha256, notTaken: [{file, line, name, why}]}; with --all or --member, {members: [{name, version, folder, state, archivePath, versionPath, sha256, uses, tests, pushed}]}",
        ..PLAIN
    },
    Command {
        name: "toolchain list",
        offline: true,
        what: "list the published toolchains, and which are installed and promoted",
        more: "* marks the default toolchain. New projects take the promoted one, and any published
toolchain can be used by its number. -v adds each installed toolchain's target and
digest. --offline shows the installed ones alone.",
        result: "{installed: [{id, target, status, default, sha256, promotion, takenBack}], available: [{id, status, promotion, takenBack}], catalogSequence, promotionList, needsNewerRack: {toolchain, rack, needs}}",
        ..PLAIN
    },
    Command {
        name: "toolchain update",
        flags: &[switch("yes", "install it without asking")],
        steps: &["catalog", "promotions", "download", "unpack", "try tools", "install", "check"],
        what: "install the promoted toolchain and make it the default",
        more: "Takes the toolchain that is promoted for this computer, where yours is older or was taken
back. At a terminal it asks first. A project keeps the toolchain that it names, until
`rack toolchain use ID` and `rack lock` in it change that.",
        result: "{default, was, promoted, needsNewerRack: {toolchain, rack, needs}}",
        ..PLAIN
    },
    Command {
        name: "toolchain install",
        params: &[TOOLCHAIN_ID],
        steps: &["catalog", "promotions", "download", "unpack", "try tools", "install"],
        what: "install a toolchain from the signed catalog",
        more: "Fetches and verifies the toolchain's archive, checks it and installs it. A toolchain
installed from the same archive is checked again.",
        result: "{id, sha256, installed}",
        ..PLAIN
    },
    Command {
        name: "toolchain default",
        params: &[TOOLCHAIN_ID],
        steps: &["catalog", "check"],
        what: "make an installed toolchain the default for new projects",
        result: "{id}",
        ..PLAIN
    },
    Command { name: "toolchain remove", params: &[TOOLCHAIN_ID], what: "remove an installed toolchain, unless it is the default or in use", result: "{id, removed, clearedBytes, left: [PATH]}", ..PLAIN },
    Command {
        name: "toolchain use",
        params: &[TOOLCHAIN_ID],
        steps: &["catalog", "check"],
        what: "select an installed toolchain for the project here",
        more: "Changes rack.toml, or that of every member of the workspace; the lock is then stale.",
        result: "{id, lockStale, skillsStale}",
        ..PLAIN
    },
    Command {
        name: "self check",
        flags: &[switch("background", OWN)],
        what: "look for a newer rack",
        more: "Once a day, after a command, rack looks for a newer release in the background and a later
command tells you of it. It never does in CI, with --offline, or with
RACK_SELF_UPDATE_CHECK=off. A rack built from source has no release line: it checks
nothing and has nothing to update from.",
        result: "{version, newest, update}",
        ..PLAIN
    },
    Command {
        name: "self update",
        what: "replace rack by its newest release",
        more: "The new release is installed once the signatures of the registry's charter and manifest
and the archive's digest verify against the roots rack was built with.",
        result: "{from, to}",
        ..PLAIN
    },
    Command {
        name: "self uninstall",
        flags: &[switch("yes", "remove without asking")],
        what: "remove rack and everything it keeps",
        more: "Removes rack, its toolchains, cache and settings, and the lines rack setup added to your
shell's startup files. Projects stay. So does a rack that a package manager installed:
rack says the command that removes it. Copies of files that you edited by hand stay too,
and a change of a project's files that rack was cut off in and cannot finish.",
        result: "{removed, programs, left, uninstall}",
        ..PLAIN
    },
    Command {
        name: "cache list",
        offline: true,
        what: "list what rack keeps, by project, with its size",
        more: "Lists each project that rack keeps something for, with its path, when rack last worked on
it, and how much its programs, what quick checks keep and all of it take. A project whose
folder is no longer there is marked as gone. Below are the archives, prepared toolchains
and proof results, which projects share, and how many copies of files that you edited by
hand rack keeps, and where. Nothing is changed.",
        result: "{projects: [{project, folder, there, lastUsed, builtBytes, checksBytes, bytes}], archivesBytes, preparedBytes, proofResultsBytes, replacedFiles, replacedPath}",
        ..PLAIN
    },
    Command {
        name: "cache prune",
        flags: &[switch("here", "clear what rack keeps for this project or workspace, and nothing else"), flag("project", "PATH", false, "the same for the one at PATH, which may be gone"), switch("all", "the same for every project")],
        what: "remove what nothing needs, or what rack keeps for a project",
        more: "Removes the cached can and toolchain archives that no running operation holds and no
installed toolchain came from; what quick checks prepared of each toolchain that none is
using, which the next check prepares again; the kept proof results of toolchains that
are not installed; and all that rack keeps for projects that are gone. The catalog and
trust state stay. A later offline build may need rack fetch again.

With --here, --project or --all it clears projects instead: their programs, logs, pages,
and what quick checks keep. The next build makes them again. What a command is using or
an editor has open stays, and so does a change of a project's files that rack was cut off
in, if it cannot finish it now. Copies of files that you edited by hand are never
removed.

rack also tidies by itself, at the end of the commands that check, build, test, run or
verify: a project that has been gone and unused for 7 days, and what quick checks keep
beyond 10 GiB, or beyond what leaves the disk room, the least recently used first.",
        result: "{removedBytes, retainedBytes, projects: [{project, removedBytes, left, why}]}",
        ..PLAIN
    },
    Command {
        name: "proofs export",
        flags: &[flag("out", "FILE", true, "a new file")],
        what: "write the last build's proof results to a file, for another machine",
        more: "Writes the results that the last build of the project here used and made. rack keeps the
result of each proof step that a build proves, and a later build of any project of yours
takes it where the compiler, the step's arguments and all that it reads are the same.",
        result: "{sha256, toolchainArchiveSha256, records, bytes}",
        ..PLAIN
    },
    Command {
        name: "proofs import",
        params: &[needed("file", "FILE", "a file that rack proofs export wrote")],
        flags: &[flag("sha256", "DIGEST", false, "refuse FILE unless this is its SHA-256")],
        what: "take the proof results in a file, all or none",
        more: "They must be for an installed toolchain. A file or a record whose digest or key does not
match is refused, and named. Import only what you or someone you trust made: rack checks
that a result is the one that was exported, and cannot tell whether it is true. rack
verify can.",
        result: "{sha256, toolchainArchiveSha256, records, bytes}",
        ..PLAIN
    },
    Command {
        name: "proofs remove",
        flags: &[switch("imported", "the results that were imported"), switch("all", "every result that is kept")],
        what: "forget kept proof results",
        more: "The next build proves those steps again.",
        result: "{removedBytes, retainedBytes}",
        ..PLAIN
    },
    Command {
        name: "registry init",
        flags: &[
            REPO,
            flag("registry-id", "UUID", true, "the registry's id"),
            flag("origin", "URL", true, "where its catalog is served"),
            flag("release-registry", "URL", true, "where its archives are published"),
            flag("public-key", "KEY", true, "its Ed25519 public key, as base64"),
            flag("review", "required|optional", true, "whether each release needs a second person's review"),
        ],
        what: "start the catalog state of a new registry",
        more: "Optional review is only for the registry this rack is built for, when that one's trust
root says so.",
        result: "{path}",
        ..PLAIN
    },
    Command {
        name: "registry plan",
        flags: &[REPO, INDEX],
        what: "show what the registry lacks of what the index says",
        more: "Versions to publish, yank, restore or revoke, and owners to change.",
        result: "{steps: [{step, name, version, owner, state, repository, folder, commit, sha256, recipe, packages}]}",
        ..PLAIN
    },
    Command {
        name: "registry news",
        flags: &[INDEX, flag("seen", "FILE", false, "what was seen of them on GitHub")],
        what: "show the new versions of the cans that a recipe packages",
        more: "Without --seen, lists the cans to look at: those whose newest version has a recipe, but
for the ones whose entry says bot = false. FILE is JSON, and gives what was seen of each:
{schema: 1, cans: [{name, tags: [{name, commit}], preReleases, pulls}]}, where preReleases
are the tags whose release is one, and pulls the versions that an open pull request
brings, or that one of RattleRack's own brought and was closed unmerged.

A version is new when a tag X.Y.Z or vX.Y.Z is newer than all that are listed, and only
where the newest listed version is at the tag of its own number: the tags may be another
library's of the same repository otherwise.",
        result: "{cans: [{name, version, repository, folder}]}; with --seen, also answer and why, and for the answer bring next: {version, commit, tag, recipe, script, recipeSha256}",
        ..PLAIN
    },
    Command {
        name: "registry validate",
        flags: &[REPO, INDEX, NAME, VERSION, SOURCE],
        what: "review a version against the publication policy and ledger",
        more: "Runs nothing of the can's.",
        result: "{name, version, change, toolchain, sourceCommit, archiveSha256, large, notHeld: [{path, atRoot, why}]}",
        ..PLAIN
    },
    Command {
        name: "registry build",
        confines: true,
        flags: &[REPO, INDEX, NAME, VERSION, SOURCE, flag("toolchain", "ID", true, "the installed toolchain to check it with"), flag("out", "DIR", true, "where the build output goes"), SHARED, DOWNLOADS, flag("results", "DIR", false, "leave every proof result in DIR, a new folder, for rack registry test")],
        steps: &["build"],
        what: "review a version again and build it with every proof checked",
        more: "Writes its archive, proof report, proof results where the toolchain's rules can record
them, release record and build evidence to DIR. None of the can's code runs but its build
script and those of the cans below it, in rack's sandbox. A can with tests is published
only once `rack registry test` has run them.

It checks every proof, those of the cans below too, and takes no result that it did not
prove itself. A can below whose rack.toml says that it is large has a build of its own
first.",
        result: "{name, version, toolchain, change, archiveSha256, proofReportSha256, out}",
        ..PLAIN
    },
    Command {
        name: "registry test",
        confines: true,
        flags: &[REPO, INDEX, SOURCE, flag("build", "DIR", true, "the output of rack registry build"), SHARED, DOWNLOADS, flag("results", "DIR", false, "the proof results that rack registry build left, taken in place of proving them again")],
        steps: &["tests"],
        what: "run the tests of a version that was built",
        more: "Reviews the version again, runs its tests, and adds the run to the proof report in DIR and
to the build evidence. The report gets another name by it, which the release record then
gives. All else in DIR stays as it is, and all of it does for a can without tests.",
        result: "{name, version, toolchain, proofReportSha256, out}",
        ..PLAIN
    },
    Command {
        name: "registry publish",
        flags: &[REPO, INDEX, SOURCE, flag("build", "DIR", true, "the build output, tested"), flag("review", "FILE", true, "the record of its review")],
        what: "catalogue a checked build with the record of its review",
        more: "Fetches its uploaded archive, proof report and proof results first, and compares them
byte for byte. The index's entry must be the one the build was made from.",
        result: AN_EVENT,
        ..PLAIN
    },
    Command {
        name: "registry update",
        flags: &[REPO, INDEX],
        what: "record the yanks, revocations and owners that the index asks for",
        more: LEDGER,
        result: "{events: [{event, change, path}]}",
        ..PLAIN
    },
    Command {
        name: "registry add-toolchain",
        flags: &[REPO, flag("record", "FILE", true, "the toolchain's record")],
        what: "add a toolchain release",
        more: "Fetches its uploaded archive first, and checks it.",
        result: AN_EVENT,
        ..PLAIN
    },
    Command {
        name: "registry add-platform",
        flags: &[REPO, flag("record", "FILE", true, "the record of the toolchain's file")],
        what: "add a toolchain's file for a platform",
        more: "Fetches it from its public address first, and checks it.",
        result: AN_EVENT,
        ..PLAIN
    },
    Command {
        name: "registry prove",
        confines: true,
        flags: &[REPO, NAME, VERSION, flag("toolchain", "ID", true, "the installed toolchain to check it with"), flag("out", "DIR", true, "where the build output goes"), SHARED, DOWNLOADS],
        steps: &["build", "tests"],
        what: "check a published version on this platform, with every proof checked, and test it",
        more: "For a platform other than Linux, whose proofs registry build checks. It builds the
published archive, takes the proof results where the toolchain's rules can record them,
and only then runs its tests. It writes the proof report, the proof results, the record
for the platform list and the build evidence to DIR.",
        result: "{name, version, toolchain, platform, proofReportSha256, out}",
        ..PLAIN
    },
    Command {
        name: "registry add-proof",
        flags: &[REPO, flag("build", "DIR", true, "the output of rack registry prove")],
        what: "record that a version's proofs passed on a platform",
        more: "Fetches its uploaded proof report and proof results first, and compares them byte for
byte. The report must be of the published version and the platform's toolchain.",
        result: AN_EVENT,
        ..PLAIN
    },
    Command {
        name: "registry snapshot",
        flags: &[REPO, flag("sequence", "N", true, "one more than the last signed snapshot's"), flag("out", "DIR", true, "where the payload goes")],
        what: "write the next catalog payload, its platform list and its list of cans",
        result: "{sequence, payloadPath, sha256, platformsPath, platformsSha256, cansPath, cansSha256}",
        ..PLAIN
    },
    Command {
        name: "registry promote",
        flags: &[
            REPO,
            flag("toolchain", "ID", true, "the toolchain; with --first, the last one of the list"),
            flag("platform", "PLATFORM", false, "the platform that it is promoted or taken back for"),
            flag("rack", "VERSION", false, "the oldest rack that can use it"),
            flag("take-back", "TEXT", false, "take it back instead, and why, for users to read"),
            switch("first", "make the first list, of every active toolchain up to this one"),
            flag("out", "FILE", true, "where the payload goes"),
        ],
        what: "write the next promotion list's payload",
        more: "The list has the newest signed one's entries, and one more, or one that is taken back.
It is made with the newest signed catalog, and read as every rack reads it before it is
written. Nothing is written that racks would refuse.",
        result: "{number, payloadPath, sha256, promoted: [{platform, toolchain}]}",
        ..PLAIN
    },
    Command {
        name: "registry check-promotions",
        flags: &[REPO],
        what: "read every signed promotion list as racks do",
        result: "{number, promoted: [{platform, toolchain}]}",
        ..PLAIN
    },
    Command {
        name: "registry reference",
        flags: &[
            flag("payload", "FILE", true, "a catalog's payload"),
            flag("cans", "FILE", false, "the payload of the list of cans beside it"),
            flag("archives", "DIR", true, "the archive of each of its releases, each file named by its SHA-256"),
            flag("out", "DIR", true, "where the pages go, a new folder"),
        ],
        what: "draw the reference and source pages of every release, for the registry's site",
        more: "Writes the inside of each page, NAME/VERSION/docs.html, source.html and source/FILE.html,
as rack doc draws it, with the site's addresses, and reference.css, the stylesheet they
are drawn for. Every file of an archive has its page; one that is not text is not shown
there. The page of a program's reference says that it has none. The same payload and
archives give the same bytes. A release whose archive is missing or cannot be read is an
error that names it, and nothing is written.",
        result: "{releases, out}",
        ..PLAIN
    },
    Command {
        name: "registry proved",
        flags: &[
            flag("archive", "FILE", true, "the release's archive, as the registry publishes it"),
            flag("report", "FILE", true, "the release's proof report"),
            flag("statement", "FILE", false, "what a person wrote of the release, proved/NAME/VERSION.toml of the index"),
        ],
        what: "say what is proved of a release, from its source, for its page",
        more: "Without a statement it says what the source gives, and lists what a person has to put in
words: each public function that has a contract on its result. One that says only that a
loop over its result ends has none, and is listed apart. With a statement it says the
whole. A statement of another archive is refused, and so is one that names a function
without such a contract, or leaves out one that has it, and any where the source has what
rack cannot settle, such as a macro that writes functions. It runs nothing of the crate.",
        result: "{name, version, archive, toolchain, checked, proved, notProved, relies, trusted, checkedBy, contracts, loops, promises, unsettled, statement}",
        ..PLAIN
    },
    Command {
        name: "registry sign",
        flags: &[
            flag("payload", "FILE", true, "the payload to sign"),
            flag("key", "FILE", true, "the signing key, which only its owner may read"),
            flag("previous", "FILE", false, "the signed snapshot or list it follows; needed after the first"),
            flag("catalog", "FILE", false, "for a list, the signed snapshot it was made with"),
            flag("platforms", "FILE", false, "for a list of cans or of promotions, the signed platform list too"),
            flag("out", "FILE", true, "the signed snapshot, a new file"),
        ],
        what: "sign a payload or a list offline",
        result: "{path, sha256}",
        ..PLAIN
    },
    Command { name: "registry yank-toolchain", flags: STATUS_OF_A_TOOLCHAIN, what: "stop new use of a toolchain", more: LEDGER, result: AN_EVENT, ..PLAIN },
    Command { name: "registry unyank-toolchain", flags: STATUS_OF_A_TOOLCHAIN, what: "restore a yanked toolchain", more: LEDGER, result: AN_EVENT, ..PLAIN },
    Command { name: "registry revoke-toolchain", flags: STATUS_OF_A_TOOLCHAIN, what: "block every use of a toolchain, for good", more: LEDGER, result: AN_EVENT, ..PLAIN },
];

/// The commands with a second word, by their first.
const GROUPS: &[(&str, &str)] = &[
    ("toolchain", "install, choose and remove toolchains"),
    ("can", "prepare a crate to be published as a can"),
    ("self", "keep rack itself current, or remove it"),
    ("cache", "list and clear what rack keeps"),
    ("proofs", "move kept proof results between your machines, or forget them"),
    ("registry", "the registry maintainer's commands"),
];

/// The flags every command takes.
const GLOBAL: &[Flag] = &[
    flag("progress", "HOW", false, "auto: a live view on a terminal, lines elsewhere (the default); live; plain: lines; none"),
    switch("no-input", "ask nothing: what is missing is an error that says what gives it"),
    flag("color", "WHEN", false, "auto: on a terminal, unless NO_COLOR is set (the default); always; never"),
    switch("json", "print records on stdout, one a line, the last of them the result"),
    flag("input", "FILE", false, "read the command's arguments and flags as one JSON object; - is stdin"),
    switch("offline", "use no network; needs a cached catalog and every input on disk"),
    switch("v", "say more: digests, addresses and each action of a build"),
    switch("q", "say only errors"),
];

impl Command {
    pub fn named(name: &str) -> Option<&'static Command> {
        COMMANDS.iter().find(|c| c.name == name)
    }

    /// The flags that a user may give.
    pub fn listed(&self) -> impl Iterator<Item = &'static Flag> {
        self.flags.iter().filter(|f| f.what != OWN)
    }

    pub fn flag(&self, name: &str) -> Option<&'static Flag> {
        self.flags.iter().find(|f| f.name == name)
    }

    /// `rack init NAME --kind bin|lib [--toolchain ID]`
    pub fn usage(&self) -> String {
        let mut words = vec![format!("rack {}", self.name)];
        words.extend(self.params.iter().map(|p| match p.many {
            Many::One => p.shown.to_string(),
            Many::Optional => format!("[{}]", p.shown),
            Many::Several => format!("{}...", p.shown),
        }));
        words.extend(self.listed().map(|f| if f.needed { f.shown() } else { format!("[{}]", f.shown()) }));
        if self.rest {
            words.push("[-- ARGUMENTS...]".into());
        }
        words.join(" ")
    }

    fn help(&self) -> String {
        let mut b = format!("Usage: {}\n\n{}.\n", self.usage(), capital(self.what));
        if !self.more.is_empty() {
            b.push_str(&format!("\n{}\n", self.more));
        }
        let mut rows: Vec<(String, &str)> = self.params.iter().map(|p| (p.shown.to_string(), p.what)).collect();
        rows.extend(self.listed().map(|f| (f.shown(), f.what)));
        if !rows.is_empty() {
            b.push('\n');
            b.push_str(&table(&rows));
        }
        let mut takes = "Every command also takes the flags that `rack --help` lists".to_string();
        match (self.offline, self.json) {
            (true, true) => {}
            (false, true) => takes.push_str("; this one not --offline"),
            (true, false) => takes.push_str("; this one not --json"),
            (false, false) => takes.push_str(";\nthis one neither --offline nor --json"),
        }
        b.push_str(&format!("\n{takes}.\n"));
        b
    }

    fn json(&self) -> J {
        let params = self.params.iter().map(|p| {
            J::obj([("name", J::str(p.field)), ("shown", J::str(p.shown)), ("required", J::Bool(p.many != Many::Optional)), ("several", J::Bool(p.many == Many::Several)), ("what", J::str(p.what))])
        });
        J::obj([
            ("command", J::str(self.name)),
            ("usage", J::str(self.usage())),
            ("what", J::str(self.what)),
            ("arguments", J::Arr(params.collect())),
            ("flags", J::Arr(self.listed().map(Flag::json).collect())),
            ("argumentsAfterDashes", J::Bool(self.rest)),
            ("offline", J::Bool(self.offline)),
            ("json", J::Bool(self.json)),
            ("steps", J::Arr(self.steps.iter().map(|s| J::str(*s)).collect())),
            ("result", J::str(self.result)),
        ])
    }
}

impl Flag {
    /// Whether its value is the path of a file or a folder of this machine.
    pub fn is_path(&self) -> bool {
        matches!(self.value, Some("DIR" | "FILE" | "INDEX" | "CLONE"))
    }

    /// `--kind bin|lib`
    fn shown(&self) -> String {
        let dashes = if self.name.len() == 1 { "-" } else { "--" };
        match self.value {
            Some(v) => format!("{dashes}{} {v}", self.name),
            None => format!("{dashes}{}", self.name),
        }
    }

    fn json(&self) -> J {
        J::obj([("name", J::str(self.name)), ("value", J::opt(&self.value.map(str::to_string))), ("required", J::Bool(self.needed)), ("what", J::str(self.what))])
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Rows of a name and what it is, the second column aligned and wrapped at 88 columns.
fn table(rows: &[(String, &str)]) -> String {
    let pad = rows.iter().map(|(n, _)| n.len()).filter(|n| *n <= 26).max().unwrap_or(0) + 2;
    let mut b = String::new();
    for (name, what) in rows {
        let mut line = format!("  {name:pad$}");
        if name.len() > 26 {
            b.push_str(&format!("  {name}\n"));
            line = " ".repeat(pad + 2);
        }
        let empty = " ".repeat(pad + 2);
        let mut used = false;
        for word in what.split(' ') {
            if used && line.len() + word.len() + 1 > 88 {
                b.push_str(&format!("{}\n", line.trim_end()));
                (line, used) = (empty.clone(), false);
            }
            if used {
                line.push(' ');
            }
            line.push_str(word);
            used = true;
        }
        b.push_str(&format!("{}\n", line.trim_end()));
    }
    b
}

/// What help is asked about.
#[derive(Debug, Clone, Copy)]
pub enum Topic {
    Rack,
    /// The commands of a group, such as `toolchain`.
    Group(&'static str),
    Command(&'static Command),
}

/// The group of this name.
pub fn group(name: &str) -> Option<&'static str> {
    GROUPS.iter().find(|(g, _)| *g == name).map(|(g, _)| *g)
}

/// The commands of a group.
pub fn members(group: &str) -> impl Iterator<Item = &'static Command> {
    COMMANDS.iter().filter(move |c| c.name.split_once(' ').is_some_and(|(g, _)| g == group))
}

impl Topic {
    pub fn text(self) -> String {
        match self {
            Topic::Command(c) => c.help(),
            Topic::Group(g) => {
                let what = GROUPS.iter().find(|(n, _)| *n == g).map_or("", |(_, w)| w);
                let rows: Vec<(String, &str)> = members(g).map(|c| (c.name.to_string(), c.what)).collect();
                format!("Usage: rack {g} COMMAND\n\n{}.\n\n{}\n`rack {g} COMMAND --help` says all about one.\n", capital(what), table(&rows))
            }
            Topic::Rack => {
                let mut b = "Usage: rack COMMAND [ARGUMENTS] [FLAGS]\n       rack --version | --help\n".to_string();
                for (title, names) in SECTIONS {
                    let rows: Vec<(String, &str)> = names.iter().filter_map(|n| Command::named(n)).map(|c| (c.name.to_string(), c.what)).collect();
                    b.push_str(&format!("\n{title}:\n{}", table(&rows)));
                }
                b.push_str(&format!("\nThe registry maintainer's commands are under `rack registry --help`.\n\nFlags, before or after the command:\n{}", table(&GLOBAL.iter().map(|f| (f.shown(), f.what)).collect::<Vec<_>>())));
                b.push_str(
                    "
`rack COMMAND --help` says all about one command, and `rack --json COMMAND --help` says it
to a program.

Exit status: 0 success, 2 invalid invocation, 3 missing toolchain, host or cache
prerequisite, 4 network, authenticity or revocation, 5 resolution, 6 build, test or proof,
7 I/O or concurrent operation, 8 policy, 9 internal, 10 ended before it had an answer,
130 cancelled.

Rattle is experimental research software; a proof rack reports is checked by that
research toolchain, not a production-safety guarantee.
",
                );
                b
            }
        }
    }

    pub fn json(self) -> J {
        let list = |commands: &mut dyn Iterator<Item = &'static Command>| J::Arr(commands.map(|c| J::obj([("command", J::str(c.name)), ("usage", J::str(c.usage())), ("what", J::str(c.what))])).collect());
        match self {
            Topic::Command(c) => c.json(),
            Topic::Group(g) => J::obj([("group", J::str(g)), ("commands", list(&mut members(g)))]),
            Topic::Rack => J::obj([("commands", list(&mut COMMANDS.iter())), ("flags", J::Arr(GLOBAL.iter().map(Flag::json).collect()))]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_listed_once_in_the_help() {
        let mut listed: Vec<&str> = SECTIONS.iter().flat_map(|(_, names)| names.iter().copied()).collect();
        listed.extend(members("registry").map(|c| c.name));
        listed.sort();
        let mut all: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        all.sort();
        assert_eq!(listed, all);
        for c in COMMANDS {
            assert!(c.name.split_once(' ').is_none_or(|(g, _)| group(g).is_some()), "{} has no group", c.name);
        }
    }

    #[test]
    fn help_fits_a_terminal_of_90_columns() {
        for topic in COMMANDS.iter().map(Topic::Command).chain([Topic::Rack]).chain(GROUPS.iter().map(|(g, _)| Topic::Group(g))) {
            for line in topic.text().lines().filter(|l| !l.starts_with("Usage: ")) {
                assert!(line.chars().count() <= 90, "{line}");
            }
        }
    }

    // An argument and a flag of one command share a namespace in --input.
    #[test]
    fn no_command_names_a_field_twice() {
        for c in COMMANDS {
            let mut fields: Vec<&str> = c.params.iter().map(|p| p.field).chain(c.flags.iter().map(|f| f.name)).collect();
            if c.rest {
                fields.push("args");
            }
            let all = fields.len();
            fields.sort();
            fields.dedup();
            assert_eq!(fields.len(), all, "{}", c.name);
            assert!(c.params.iter().rev().skip(1).all(|p| p.many == Many::One), "{}: only the last argument may be left out or repeated", c.name);
        }
    }
}
