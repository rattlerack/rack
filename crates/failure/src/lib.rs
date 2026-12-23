//! rack's error contract (specification section 8.1): every failure carries one of the fixed
//! codes, which decides the exit status and the error object of a `--json` result.

use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fmt;

/// A failure's stable, machine-readable name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Code {
    InvalidArgument,
    InvalidManifest,
    UnsupportedHost,
    SdkMissing,
    CacheMiss,
    Network,
    Signature,
    Integrity,
    ExpiredCatalog,
    Revoked,
    Yanked,
    StaleLock,
    Resolution,
    BuildFailed,
    ProofFailed,
    TestFailed,
    Io,
    Locked,
    Policy,
    Internal,
}

impl Code {
    /// Every code, in section 8.1's order.
    pub const ALL: [Code; 20] = [
        Code::InvalidArgument,
        Code::InvalidManifest,
        Code::UnsupportedHost,
        Code::SdkMissing,
        Code::CacheMiss,
        Code::Network,
        Code::Signature,
        Code::Integrity,
        Code::ExpiredCatalog,
        Code::Revoked,
        Code::Yanked,
        Code::StaleLock,
        Code::Resolution,
        Code::BuildFailed,
        Code::ProofFailed,
        Code::TestFailed,
        Code::Io,
        Code::Locked,
        Code::Policy,
        Code::Internal,
    ];

    /// The code's name as section 8.1 spells it, such as `INVALID_ARGUMENT`.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidArgument => "INVALID_ARGUMENT",
            Code::InvalidManifest => "INVALID_MANIFEST",
            Code::UnsupportedHost => "UNSUPPORTED_HOST",
            Code::SdkMissing => "SDK_MISSING",
            Code::CacheMiss => "CACHE_MISS",
            Code::Network => "NETWORK",
            Code::Signature => "SIGNATURE",
            Code::Integrity => "INTEGRITY",
            Code::ExpiredCatalog => "EXPIRED_CATALOG",
            Code::Revoked => "REVOKED",
            Code::Yanked => "YANKED",
            Code::StaleLock => "STALE_LOCK",
            Code::Resolution => "RESOLUTION",
            Code::BuildFailed => "BUILD_FAILED",
            Code::ProofFailed => "PROOF_FAILED",
            Code::TestFailed => "TEST_FAILED",
            Code::Io => "IO",
            Code::Locked => "LOCKED",
            Code::Policy => "POLICY",
            Code::Internal => "INTERNAL",
        }
    }

    /// The exit status of a failure with this code: 2 invalid invocation or manifest, 3 missing
    /// prerequisite, 4 network, authenticity, expiry or revocation, 5 resolution or stale lock, 6
    /// build, test or proof, 7 I/O, state integrity or concurrent operation, 8 publication
    /// policy, 9 internal. A yanked release fails resolution: yanking stops new locks.
    pub fn exit_status(self) -> i32 {
        match self {
            Code::InvalidArgument | Code::InvalidManifest => 2,
            Code::UnsupportedHost | Code::SdkMissing | Code::CacheMiss => 3,
            Code::Network | Code::Signature | Code::Integrity | Code::ExpiredCatalog | Code::Revoked => 4,
            Code::Yanked | Code::StaleLock | Code::Resolution => 5,
            Code::BuildFailed | Code::ProofFailed | Code::TestFailed => 6,
            Code::Io | Code::Locked => 7,
            Code::Policy => 8,
            Code::Internal => 9,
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
    /// The goal as the compiler states it, and why it does not hold.
    pub text: String,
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
    },
}

/// A failure: its code, an actionable message, bounded non-secret details, what in the user's
/// code failed, and the error that caused it.
#[derive(Debug)]
pub struct Error {
    pub code: Code,
    pub message: String,
    pub details: BTreeMap<String, String>,
    pub failures: Vec<Failure>,
    pub source: Option<Box<dyn StdError + Send + Sync + 'static>>,
}

impl Error {
    /// A failure with a message.
    pub fn new(code: Code, message: impl Into<String>) -> Error {
        Error { code, message: message.into(), details: BTreeMap::new(), failures: Vec::new(), source: None }
    }

    /// A failure caused by `err`.
    pub fn wrap(code: Code, err: impl Into<Box<dyn StdError + Send + Sync + 'static>>, message: impl Into<String>) -> Error {
        Error { code, message: message.into(), details: BTreeMap::new(), failures: Vec::new(), source: Some(err.into()) }
    }

    /// The failure with one more detail.
    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Error {
        self.details.insert(key.into(), value.into());
        self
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
            (Code::SdkMissing, 3, "SDK_MISSING"),
            (Code::CacheMiss, 3, "CACHE_MISS"),
            (Code::Network, 4, "NETWORK"),
            (Code::Signature, 4, "SIGNATURE"),
            (Code::Integrity, 4, "INTEGRITY"),
            (Code::ExpiredCatalog, 4, "EXPIRED_CATALOG"),
            (Code::Revoked, 4, "REVOKED"),
            (Code::Yanked, 5, "YANKED"),
            (Code::StaleLock, 5, "STALE_LOCK"),
            (Code::Resolution, 5, "RESOLUTION"),
            (Code::BuildFailed, 6, "BUILD_FAILED"),
            (Code::ProofFailed, 6, "PROOF_FAILED"),
            (Code::TestFailed, 6, "TEST_FAILED"),
            (Code::Io, 7, "IO"),
            (Code::Locked, 7, "LOCKED"),
            (Code::Policy, 8, "POLICY"),
            (Code::Internal, 9, "INTERNAL"),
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
