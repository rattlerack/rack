//! rack's error contract (specification section 8.1): every failure carries one of the fixed
//! codes, which decides the exit status and the error object of a `--json` result.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fmt;

/// A failure's stable, machine-readable name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Code {
    InvalidArgument,
    InvalidManifest,
    UnsupportedHost,
    ToolchainMissing,
    CacheMiss,
    Network,
    Signature,
    Integrity,
    Revoked,
    Yanked,
    StaleLock,
    Resolution,
    BuildFailed,
    ProofFailed,
    TestFailed,
    /// A build, a proof or a check was ended before it had an answer, which decides nothing.
    Unfinished,
    Io,
    Locked,
    Policy,
    Internal,
    Cancelled,
}

impl Code {
    /// Every code, in section 8.1's order.
    pub const ALL: [Code; 21] = [
        Code::InvalidArgument,
        Code::InvalidManifest,
        Code::UnsupportedHost,
        Code::ToolchainMissing,
        Code::CacheMiss,
        Code::Network,
        Code::Signature,
        Code::Integrity,
        Code::Revoked,
        Code::Yanked,
        Code::StaleLock,
        Code::Resolution,
        Code::BuildFailed,
        Code::ProofFailed,
        Code::TestFailed,
        Code::Unfinished,
        Code::Io,
        Code::Locked,
        Code::Policy,
        Code::Internal,
        Code::Cancelled,
    ];

    /// The code's name as section 8.1 spells it, such as `INVALID_ARGUMENT`.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidArgument => "INVALID_ARGUMENT",
            Code::InvalidManifest => "INVALID_MANIFEST",
            Code::UnsupportedHost => "UNSUPPORTED_HOST",
            Code::ToolchainMissing => "TOOLCHAIN_MISSING",
            Code::CacheMiss => "CACHE_MISS",
            Code::Network => "NETWORK",
            Code::Signature => "SIGNATURE",
            Code::Integrity => "INTEGRITY",
            Code::Revoked => "REVOKED",
            Code::Yanked => "YANKED",
            Code::StaleLock => "STALE_LOCK",
            Code::Resolution => "RESOLUTION",
            Code::BuildFailed => "BUILD_FAILED",
            Code::ProofFailed => "PROOF_FAILED",
            Code::TestFailed => "TEST_FAILED",
            Code::Unfinished => "UNFINISHED",
            Code::Io => "IO",
            Code::Locked => "LOCKED",
            Code::Policy => "POLICY",
            Code::Internal => "INTERNAL",
            Code::Cancelled => "CANCELLED",
        }
    }

    /// The exit status of a failure with this code: 2 invalid invocation or manifest, 3 missing
    /// prerequisite, 4 network, authenticity or revocation, 5 resolution or stale lock, 6
    /// build, test or proof, 7 I/O, state integrity or concurrent operation, 8 publication
    /// policy, 9 internal, 10 ended before it had an answer, 130 cancelled by the user. A yanked release fails resolution: yanking stops new locks.
    pub fn exit_status(self) -> i32 {
        match self {
            Code::InvalidArgument | Code::InvalidManifest => 2,
            Code::UnsupportedHost | Code::ToolchainMissing | Code::CacheMiss => 3,
            Code::Network | Code::Signature | Code::Integrity | Code::Revoked => 4,
            Code::Yanked | Code::StaleLock | Code::Resolution => 5,
            Code::BuildFailed | Code::ProofFailed | Code::TestFailed => 6,
            Code::Io | Code::Locked => 7,
            Code::Policy => 8,
            Code::Internal => 9,
            Code::Unfinished => 10,
            Code::Cancelled => 130,
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A place in a source file, with the file named as the tool that reports it names it: from the
/// project's folder, for the project's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub file: String,
    pub line: u32,
    pub column: Option<u32>,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)?;
        match self.column {
            Some(c) => write!(f, ":{c}"),
            None => Ok(()),
        }
    }
}

/// A goal that a proof leaves open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub name: String,
    /// The line, in its error's file, of the code that has to meet it.
    pub line: Option<u32>,
    /// The goal as the compiler states it, and why it does not hold, for a person to read.
    pub text: String,
    /// The same in its parts, and more of it, for a program.
    pub parts: GoalParts,
}

/// The parts of a goal, each in the compiler's own words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoalParts {
    /// What has to hold.
    pub statement: String,
    /// What the names in the statement stand for, such as `value = args.value`.
    pub names: String,
    /// Why it does not hold or was not proved, with values that break it where the compiler finds some.
    pub why: String,
    /// What is known where the goal stands beyond what the goals above it know.
    pub known: String,
    /// Some of these is not whole: the log has it all.
    pub cut: bool,
    /// What the compiler gives to start the goal's proof from, always whole. It gives it for one goal of a function.
    pub start: Option<String>,
}

/// One thing in the user's code that failed a build or a test, as the tool that found it reports
/// it. Its texts are bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// A test that failed.
    Test {
        name: String,
        /// Why the test runner failed it, such as `panicked`.
        reason: String,
        /// The panic's message and place, when the test printed them.
        message: Option<String>,
        place: Option<Place>,
        /// The end of what the test printed, when that holds no panic's message.
        output: Option<String>,
        /// Where the project declares the test.
        declared: Option<Place>,
    },
    /// An error of the compiler, a proof's included.
    Compiler {
        message: String,
        place: Option<Place>,
        goals: Vec<Goal>,
        /// The rest of the message, when it states no goal.
        text: String,
        /// What the compiler says below the goals about how to go on, but for the start of a proof, which its goal has.
        advice: String,
        /// How many goals the log has beside these.
        more_goals: usize,
        /// What rack itself says of it, where it knows the cause: what is wrong, and what to do.
        note: String,
    },
}

/// What the command line left out: the flag or argument that gives it, and what there is to give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// `--kind`, or an argument's name in the command's usage, such as `NAME`.
    pub flag: String,
    /// Each thing to give, with what it is; empty when it is the user's to make up.
    pub choices: Vec<(String, String)>,
}

/// What to do about a failure.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Next {
    /// What to give, when something was left out.
    pub missing: Option<Missing>,
    pub hint: Option<String>,
}

/// One detail of a failure: a text, or a number, which `--json` gives as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    Text(String),
    Number(i64),
}

impl From<String> for Detail {
    fn from(text: String) -> Detail {
        Detail::Text(text)
    }
}

impl From<&String> for Detail {
    fn from(text: &String) -> Detail {
        Detail::Text(text.clone())
    }
}

impl From<&str> for Detail {
    fn from(text: &str) -> Detail {
        Detail::Text(text.to_string())
    }
}

impl From<Cow<'_, str>> for Detail {
    fn from(text: Cow<'_, str>) -> Detail {
        Detail::Text(text.into_owned())
    }
}

impl From<i64> for Detail {
    fn from(number: i64) -> Detail {
        Detail::Number(number)
    }
}

impl fmt::Display for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Detail::Text(text) => f.write_str(text),
            Detail::Number(number) => write!(f, "{number}"),
        }
    }
}

/// A failure: its code, an actionable message, bounded non-secret details, what in the user's
/// code failed, and the error that caused it.
#[derive(Debug)]
pub struct Error {
    pub code: Code,
    pub message: String,
    pub details: BTreeMap<String, Detail>,
    pub failures: Vec<Failure>,
    /// What to do next, when that is known.
    pub next: Option<Box<Next>>,
    pub source: Option<Box<dyn StdError + Send + Sync + 'static>>,
}

impl Error {
    /// A failure with a message.
    pub fn new(code: Code, message: impl Into<String>) -> Error {
        Error { code, message: message.into(), details: BTreeMap::new(), failures: Vec::new(), next: None, source: None }
    }

    /// A failure caused by `err`.
    pub fn wrap(code: Code, err: impl Into<Box<dyn StdError + Send + Sync + 'static>>, message: impl Into<String>) -> Error {
        Error { code, message: message.into(), details: BTreeMap::new(), failures: Vec::new(), next: None, source: Some(err.into()) }
    }

    /// The failure with what to do next.
    pub fn hint(mut self, hint: impl Into<String>) -> Error {
        self.next.get_or_insert_default().hint = Some(hint.into());
        self
    }

    /// The failure of a command line that left something out.
    pub fn missing(mut self, missing: Missing) -> Error {
        self.next.get_or_insert_default().missing = Some(missing);
        self
    }

    /// What was left out, if that is what failed.
    pub fn left_out(&self) -> Option<&Missing> {
        self.next.as_ref()?.missing.as_ref()
    }

    /// What to do next, if that is known.
    pub fn hinted(&self) -> Option<&str> {
        self.next.as_ref()?.hint.as_deref()
    }

    /// The failure with one more detail.
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Detail>) -> Error {
        self.details.insert(key.into(), value.into());
        self
    }

    /// The detail `key`, when the failure has it as a text.
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.details.get(key)? {
            Detail::Text(text) => Some(text),
            Detail::Number(_) => None,
        }
    }

    /// The detail `key`, when the failure has it as a number.
    pub fn number(&self, key: &str) -> Option<i64> {
        match self.details.get(key)? {
            Detail::Number(number) => Some(*number),
            Detail::Text(_) => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.source {
            Some(err) => write!(f, "{}: {}", self.message, err),
            None => f.write_str(&self.message),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.source.as_ref().map(|e| e.as_ref() as &(dyn StdError + 'static))
    }
}

/// The code of the first failure in `err`'s chain, or [`Code::Internal`] when it carries none:
/// an error rack did not classify is unexpected.
pub fn code_of(err: &(dyn StdError + 'static)) -> Code {
    let mut next = Some(err);
    while let Some(e) = next {
        if let Some(f) = e.downcast_ref::<Error>() {
            return f.code;
        }
        next = e.source();
    }
    Code::Internal
}

/// The result of an operation that fails with a [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    // Section 8.1's exit statuses, code by code.
    #[test]
    fn exit_status_by_section_8_1() {
        let want = [
            (Code::InvalidArgument, 2, "INVALID_ARGUMENT"),
            (Code::InvalidManifest, 2, "INVALID_MANIFEST"),
            (Code::UnsupportedHost, 3, "UNSUPPORTED_HOST"),
            (Code::ToolchainMissing, 3, "TOOLCHAIN_MISSING"),
            (Code::CacheMiss, 3, "CACHE_MISS"),
            (Code::Network, 4, "NETWORK"),
            (Code::Signature, 4, "SIGNATURE"),
            (Code::Integrity, 4, "INTEGRITY"),
            (Code::Revoked, 4, "REVOKED"),
            (Code::Yanked, 5, "YANKED"),
            (Code::StaleLock, 5, "STALE_LOCK"),
            (Code::Resolution, 5, "RESOLUTION"),
            (Code::BuildFailed, 6, "BUILD_FAILED"),
            (Code::ProofFailed, 6, "PROOF_FAILED"),
            (Code::TestFailed, 6, "TEST_FAILED"),
            (Code::Unfinished, 10, "UNFINISHED"),
            (Code::Io, 7, "IO"),
            (Code::Locked, 7, "LOCKED"),
            (Code::Policy, 8, "POLICY"),
            (Code::Internal, 9, "INTERNAL"),
            (Code::Cancelled, 130, "CANCELLED"),
        ];
        assert_eq!(want.len(), Code::ALL.len());
        for (code, status, name) in want {
            assert_eq!(code.exit_status(), status, "{code}");
            assert_eq!(code.as_str(), name);
        }
    }

    #[derive(Debug)]
    struct Installing(Error);
    impl fmt::Display for Installing {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "installing: {}", self.0)
        }
    }
    impl StdError for Installing {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn code_of_follows_the_chain() {
        let wrapped = Installing(Error::new(Code::Integrity, "digest mismatch"));
        assert_eq!(code_of(&wrapped), Code::Integrity);
        let plain = std::io::Error::other("plain");
        assert_eq!(code_of(&plain), Code::Internal);
        let outer = Error::wrap(Code::Io, Error::new(Code::Signature, "inner"), "outer");
        assert_eq!(code_of(&outer), Code::Io, "the first failure in the chain decides");
        assert_eq!(outer.to_string(), "outer: inner");
    }
}
