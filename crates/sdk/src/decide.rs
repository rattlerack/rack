//! The SDK store's decisions. They follow the Lean model in formal/RackFormal/SdkStore.lean
//! definition by definition, in the same order of checks: [`decide_install`], [`decide_remove`]
//! and [`decide_default`] are its decideInstall, decideRemove and decideDefault, and
//! [`install`], [`remove`] and [`set_default`] its install, remove and setDefault, whose laws
//! formal/RackFormal/SdkStoreLaws.lean proves: every step keeps the default an installed SDK, no
//! step gives an installed id another archive, and a refused or failed step changes nothing.
//! tests/model checks the two against each other. A defect is fixed in the model first.

/// One installed SDK: its id and its archive's digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledSdk {
    pub id: String,
    pub digest: String,
}

/// The model's Store: the installed SDKs with the digest of the archive each came from, the
/// default SDK, and the SDKs an operation uses.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Store {
    pub installed: Vec<InstalledSdk>,
    pub default: Option<String>,
    pub in_use: Vec<String>,
}

impl Store {
    /// The digest of the archive an installed SDK came from, if it is installed: the model's
    /// lookup, the first match.
    pub fn lookup(&self, id: &str) -> Option<&str> {
        self.installed.iter().find(|i| i.id == id).map(|i| i.digest.as_str())
    }
}

/// What an install of an id from an archive does, in the model's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallVerdict {
    /// Fetch, verify and install the SDK.
    Proceed,
    /// The same archive is installed: check it again, change nothing.
    Revalidate,
    /// The id is installed from another archive: refuse.
    Mismatch,
}

/// The model's decideInstall. The catalog's use policy has already allowed the SDK.
pub fn decide_install(s: &Store, id: &str, digest: &str) -> InstallVerdict {
    match s.lookup(id) {
        None => InstallVerdict::Proceed,
        Some(d) if d == digest => InstallVerdict::Revalidate,
        Some(_) => InstallVerdict::Mismatch,
    }
}

/// The model's install: the store after an install of `id` from an archive with `digest`, which
/// the catalog allows when `usable`, and whose every stage (fetch, verification, extraction,
/// smoke check) completed when `completed`.
pub fn install(s: &Store, id: &str, digest: &str, usable: bool, completed: bool) -> Store {
    if !usable {
        return s.clone();
    }
    if decide_install(s, id, digest) == InstallVerdict::Proceed && completed {
        let mut installed = vec![InstalledSdk { id: id.into(), digest: digest.into() }];
        installed.extend(s.installed.iter().cloned());
        return Store { installed, default: s.default.clone(), in_use: s.in_use.clone() };
    }
    s.clone()
}

/// What a removal of an id does, in the model's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveVerdict {
    /// The id is not installed: nothing to do.
    Absent,
    /// The default SDK is never removed.
    RefuseDefault,
    /// An SDK a running operation holds is never removed.
    RefuseInUse,
    /// Remove it.
    Proceed,
}

/// The model's decideRemove.
pub fn decide_remove(s: &Store, id: &str) -> RemoveVerdict {
    if s.lookup(id).is_none() {
        RemoveVerdict::Absent
    } else if s.default.as_deref() == Some(id) {
        RemoveVerdict::RefuseDefault
    } else if s.in_use.iter().any(|u| u == id) {
        RemoveVerdict::RefuseInUse
    } else {
        RemoveVerdict::Proceed
    }
}

/// The model's remove.
pub fn remove(s: &Store, id: &str) -> Store {
    if decide_remove(s, id) != RemoveVerdict::Proceed {
        return s.clone();
    }
    Store { installed: s.installed.iter().filter(|i| i.id != id).cloned().collect(), default: s.default.clone(), in_use: s.in_use.clone() }
}

/// What making an id the default does, in the model's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultVerdict {
    /// Only an installed SDK can be the default.
    NotInstalled,
    /// The catalog does not allow new use of it.
    RefuseCatalog,
    /// Make it the default.
    Proceed,
}

/// The model's decideDefault; `usable` is the catalog's use policy for new use of the SDK.
pub fn decide_default(s: &Store, id: &str, usable: bool) -> DefaultVerdict {
    if s.lookup(id).is_none() {
        DefaultVerdict::NotInstalled
    } else if !usable {
        DefaultVerdict::RefuseCatalog
    } else {
        DefaultVerdict::Proceed
    }
}

/// The model's setDefault.
pub fn set_default(s: &Store, id: &str, usable: bool) -> Store {
    if decide_default(s, id, usable) != DefaultVerdict::Proceed {
        return s.clone();
    }
    Store { installed: s.installed.clone(), default: Some(id.into()), in_use: s.in_use.clone() }
}
