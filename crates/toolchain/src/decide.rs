//! The toolchain store's decisions. They follow the Lean model in formal/RackFormal/ToolchainStore.lean
//! definition by definition, in the same order of checks: [`decide_install`], [`decide_remove`]
//! and [`decide_default`] are its decideInstall, decideRemove and decideDefault, and
//! [`install`], [`remove`] and [`set_default`] its install, remove and setDefault, whose laws
//! formal/RackFormal/ToolchainStoreLaws.lean proves: every step keeps the default an installed toolchain, no
//! step gives an installed id another archive, an install puts a damaged toolchain right and spares a whole
//! one and one in use, and a refused or failed step changes nothing.
//! tests/model checks the two against each other. A defect is fixed in the model first.

/// One installed toolchain: its id and its archive's digest, `None` when the record that says so is damaged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledToolchain {
    pub id: String,
    pub digest: Option<String>,
}

/// The model's Store: the installed toolchains with the digest of the archive each came from, the
/// default toolchain, the toolchains an operation uses, and those found damaged.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Store {
    pub installed: Vec<InstalledToolchain>,
    pub default: Option<String>,
    pub in_use: Vec<String>,
    /// The toolchains whose files are not, or not all, as they were installed.
    pub damaged: Vec<String>,
}

impl Store {
    /// What is known of the archive an installed toolchain came from, if it is installed: the model's
    /// lookup, the first match.
    pub fn lookup(&self, id: &str) -> Option<Option<&str>> {
        self.installed.iter().find(|i| i.id == id).map(|i| i.digest.as_deref())
    }
}

/// What an install of an id from an archive does, in the model's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallVerdict {
    /// Fetch, verify and install the toolchain.
    Proceed,
    /// The same archive is installed: check it again, change nothing.
    Revalidate,
    /// The id is installed from another archive: refuse.
    Mismatch,
    /// The toolchain is damaged: fetch, verify and install it anew in its place.
    Repair,
    /// The toolchain is damaged, and a running operation holds it: refuse.
    RefuseInUse,
}

/// The model's decideInstall. The catalog's use policy has already allowed the toolchain.
pub fn decide_install(s: &Store, id: &str, digest: &str) -> InstallVerdict {
    match s.lookup(id) {
        None => InstallVerdict::Proceed,
        Some(Some(known)) if known != digest => InstallVerdict::Mismatch,
        Some(Some(_)) if !s.damaged.iter().any(|d| d == id) => InstallVerdict::Revalidate,
        Some(_) if s.in_use.iter().any(|u| u == id) => InstallVerdict::RefuseInUse,
        Some(_) => InstallVerdict::Repair,
    }
}

/// The model's install: the store after an install of `id` from an archive with `digest`, which
/// the catalog allows when `usable`, and whose every stage (fetch, verification, extraction,
/// smoke check) completed when `completed`. The default stays what it was.
pub fn install(s: &Store, id: &str, digest: &str, usable: bool, completed: bool) -> Store {
    if !usable {
        return s.clone();
    }
    if matches!(decide_install(s, id, digest), InstallVerdict::Proceed | InstallVerdict::Repair) && completed {
        let mut next = without(s, id);
        next.installed.insert(0, InstalledToolchain { id: id.into(), digest: Some(digest.into()) });
        return next;
    }
    s.clone()
}

/// The store with nothing of toolchain `id` in it but its uses, and the default as it was.
fn without(s: &Store, id: &str) -> Store {
    Store {
        installed: s.installed.iter().filter(|i| i.id != id).cloned().collect(),
        default: s.default.clone(),
        in_use: s.in_use.clone(),
        damaged: s.damaged.iter().filter(|d| *d != id).cloned().collect(),
    }
}

/// What a removal of an id does, in the model's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveVerdict {
    /// The id is not installed: nothing to do.
    Absent,
    /// The default toolchain is never removed: a damaged one is installed anew instead.
    RefuseDefault,
    /// A toolchain a running operation holds is never removed.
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
    without(s, id)
}

/// What making an id the default does, in the model's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultVerdict {
    /// Only an installed toolchain can be the default.
    NotInstalled,
    /// The catalog does not allow new use of it.
    RefuseCatalog,
    /// Make it the default.
    Proceed,
}

/// The model's decideDefault; `usable` is the catalog's use policy for new use of the toolchain.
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
    Store { default: Some(id.into()), ..s.clone() }
}
