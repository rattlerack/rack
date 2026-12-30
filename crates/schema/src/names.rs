//! Names (specification section 7.1, D04): what a can and a project may be called. A name is a crate
//! to Rattle, a namespace to AnTT, a folder of the release registry and, behind [`MODULE_PREFIX`],
//! a Bazel module, so one that any of them already has is refused where it is given.

use std::collections::BTreeSet;

use crate::toolchain::ToolchainBazel;

/// Starts the name of every can's and project's Bazel module. A name has no dot, and no module of
/// a toolchain starts with this, so a can's module is never a toolchain's, whatever a later toolchain bundles.
pub const MODULE_PREFIX: &str = "can.";

/// The most characters of a name.
pub const MAX_NAME: usize = 48;

/// What a name is, for messages.
pub(crate) const NAME_RULE: &str = "a-z, then up to 47 of a-z, 0-9 and _, the last not _";

/// The keywords of Rattle's syntax that are names in lower case.
const KEYWORDS: [&str; 54] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate", "do", "dyn", "else", "ensures", "enum", "extern", "false", "final", "fn", "for", "gen", "ghost",
    "if", "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "requires", "return", "self", "static", "struct", "super", "trait", "true", "try",
    "type", "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Rattle's module and the crates of its library, in every toolchain so far, but that older ones have no `process`.
const RATTLE: [&str; 12] = ["access", "alloc", "arena", "bump", "core", "global", "heap", "os", "process", "rattle", "std", "third_party"];

/// Addresses of a release registry that are not a can's, and the words rack uses for its own.
const RACK: [&str; 5] = ["antt", "can", "cans", "catalog", "rack"];

/// What rack adds to a project's name to name its tests.
pub const TEST_SUFFIX: &str = "_test";

/// The Bazel module of a can or a project.
pub fn module_name(name: &str) -> String {
    format!("{MODULE_PREFIX}{name}")
}

/// The can whose Bazel module this is, if it is one's.
pub fn can_of_module(module: &str) -> Option<&str> {
    module.strip_prefix(MODULE_PREFIX)
}

/// `^[a-z](?:[a-z0-9_]{0,46}[a-z0-9])?$`
pub fn is_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_NAME
        && b[0].is_ascii_lowercase()
        && b.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && b[b.len() - 1] != b'_'
}

/// Whether a program can have this name: that of a crate, which may have hyphens for underscores.
pub fn is_program(s: &str) -> bool {
    is_name(&s.replace('-', "_"))
}

/// What already has a name in every toolchain, if anything does. A name that a can was published under
/// is never added here.
pub fn reserved(name: &str) -> Option<&'static str> {
    if KEYWORDS.contains(&name) {
        return Some("is a keyword of Rattle");
    }
    if name == "rattle" {
        return Some("is Rattle's own Bazel module");
    }
    if RATTLE.contains(&name) {
        return Some("is a crate of Rattle's library");
    }
    if RACK.contains(&name) {
        return Some("is a name rack and its registries use themselves");
    }
    if name == "bazel_tools" {
        return Some("is Bazel's own module");
    }
    if name.ends_with(TEST_SUFFIX) {
        return Some("ends in _test, which names a project's tests");
    }
    None
}

/// The commands that systems have and scripts call by name, those of them that are names here: POSIX's utilities, the
/// shells and what they have built in, what coreutils, util-linux and a Mac add, and what nearly every machine has besides.
pub(crate) const COMMANDS: &str = "
    admin alias apt ar arch asa at awk base32 base64 basename bash batch bazel bc bg brew bzip2 c17 c89 c99 cal cargo
    cat cc cd cflow chattr chcon chgrp chmod chown chroot chsh cksum clang clear cmp column comm command compress cp
    cpio cron crontab csh csplit ctags curl cut cxref dash date dc dd declare defaults delta df diff dig dir dircolors
    dirname dmesg docker dpkg du echo ed egrep emacs enable env eval ex exec exit expand export expr factor fc fdisk
    fg fgrep file find fish flock fmt fold fort77 free fsck fuser g77 gawk gcc gencat get getconf getopt getopts git
    go gpg grep groups gunzip gzip halt hash head help hexdump history host hostid hostname iconv id ifconfig info
    init install ionice ip ipcrm ipcs java jobs join jq kill killall ksh launchctl ld ldd less let lex link ln local
    locale localedef logger login logname logout look lp ls lsblk lsof m4 mail make man md5 md5sum mesg mkdir mkfifo
    mknod mktemp more mount mountpoint mv nano nc newgrp nice nl nm node nohup npm nproc numfmt objdump od open
    openssl passwd paste patch pathchk pax perl pgrep ping pinky pip pkill popd pr printenv printf prs ps ptx pushd
    pwd python python2 python3 qalter qdel qhold qmove qmsg qrerun qrls qselect qsig qstat qsub ranlib read readelf
    readlink readonly realpath reboot renice reset rev rm rmdel rmdir route rsync ruby runcon rustc sact sccs scp
    screen script sed seq service set setsid sftp sh sha1sum sha224sum sha256sum sha384sum sha512sum shasum shift
    shopt shred shuf shutdown sleep sort source split ss ssh stat stdbuf strace strings strip stty su sudo sum swift
    sync sysctl systemctl tabs tac tail talk tar taskset tee telnet test time timeout times tmux top touch tput tr
    trap tree tsort tty type typeset ulimit umask umount unalias uname uncompress unexpand unget uniq unlink unset
    unshare unxz unzip uptime users uucp uudecode uuencode uustat uux val vdir vi view vim w wait watch wc wget what
    whereis which who whoami write xargs xcode xxd xz yacc yes yum zcat zip zsh zstd";

/// Whether a program of this name would hide a command that systems have, or be hidden by it.
pub fn standard_command(name: &str) -> bool {
    COMMANDS.split_whitespace().any(|c| c == name)
}

/// The option of a toolchain's rule for a library crate that says whether the crate has its tests. Turned off, they are not
/// built or proved with it, and the cans that only they need are asked for by nothing.
pub const HAS_TESTS: &str = "has_tests";

/// Whether the rules of a toolchain, its rules.bzl, have [`HAS_TESTS`].
pub fn can_leave_tests_out(rules: &str) -> bool {
    let signature = rules.split_once("\ndef rattle_library(").and_then(|(_, rest)| rest.split_once("):\n")).map(|(signature, _)| signature);
    signature.is_some_and(|s| s.split(',').any(|p| p.split('=').next().is_some_and(|name| name.trim() == HAS_TESTS)))
}

/// Whether the rules of a toolchain, its rules.bzl, have one for a crate's build script.
pub fn can_run_build_scripts(rules: &str) -> bool {
    rules.contains("\ndef rattle_build_script(")
}

/// What of a toolchain a crate is held against: the names it takes, which are those of the crates of its Rattle library and of the Bazel
/// modules it bundles, and whether its rules can leave a crate's tests out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolchainNames {
    pub crates: BTreeSet<String>,
    pub modules: BTreeSet<String>,
    pub can_leave_tests_out: bool,
}

/// A toolchain's Bazel rules for Rattle, by path from its folder.
pub fn rules_file(bazel: &ToolchainBazel) -> String {
    format!("{}/bazel/rules.bzl", bazel.module)
}

impl ToolchainNames {
    /// Reads the names from the toolchain's inventory, files.sha256, which lists every file it has. What its rules can do is
    /// not read, and is taken as not.
    pub fn read(inventory: &[u8], bazel: &ToolchainBazel) -> ToolchainNames {
        let library = format!("{}/library/", bazel.module);
        let modules = format!("{}/modules/", bazel.registry);
        let mut names = ToolchainNames::default();
        for line in String::from_utf8_lossy(inventory).lines() {
            let Some((_, path)) = line.split_once("  ") else { continue };
            for (folder, into) in [(&library, &mut names.crates), (&modules, &mut names.modules)] {
                if let Some((name, _)) = path.strip_prefix(folder.as_str()).and_then(|rest| rest.split_once('/')) {
                    into.insert(name.to_string());
                }
            }
        }
        names
    }

    /// What of the toolchain has the name, if anything does, to be followed by the toolchain's id. A can already published keeps its name when
    /// a later toolchain bundles a module called that, since its own module is another ([`MODULE_PREFIX`]);
    /// `new` says that the name is only now being given.
    pub fn clash(&self, name: &str, new: bool) -> Option<&'static str> {
        if self.crates.contains(name) {
            return Some("is a crate of the Rattle library in toolchain");
        }
        if new && self.modules.contains(name) {
            return Some("is a Bazel module bundled in toolchain");
        }
        None
    }
}
