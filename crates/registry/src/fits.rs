//! What it means for a release that the registry checked it with other toolchains than the one that runs, as the Lean model states it
//! (`formal/RackFormal/Fits.lean`): [`fit`], [`Asker::takes`] for its `taken`, [`proposed`] and [`update`]. A defect is fixed in the model first.
//!
//! None of it says that a release is proved with the toolchain that runs: `rack_project::library` decides what a build proves and what it
//! leaves out.

use rack_schema::{CanRecord, LINUX_X86_64, Version};
use rack_trust::{Catalog, Status, locked_state};

/// That the registry checked a release with a toolchain, and the state of that toolchain now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub toolchain: Version,
    pub state: Status,
}

/// With which toolchain a release was checked, seen from the one that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    /// With this very one.
    Same,
    /// Not with this one, and this is the newest of the older ones.
    Older(Version),
    /// With newer ones alone, of which this is the oldest.
    Newer(Version),
    /// With none whose check counts: each was revoked.
    Unchecked,
}

impl Fit {
    /// The other toolchain that the release was checked with, where it was not checked with the one that runs.
    pub fn other(&self) -> Option<&Version> {
        match self {
            Fit::Older(v) | Fit::Newer(v) => Some(v),
            Fit::Same | Fit::Unchecked => None,
        }
    }

    /// The model's `likely`: the release was checked with the toolchain that runs, or with an older one.
    fn is_likely(&self) -> bool {
        matches!(self, Fit::Same | Fit::Older(_))
    }
}

pub fn fit(running: &Version, checks: &[Check]) -> Fit {
    let counted = || checks.iter().filter(|c| c.state != Status::Revoked).map(|c| &c.toolchain);
    if counted().any(|t| t == running) {
        return Fit::Same;
    }
    match (counted().filter(|t| *t <= running).max(), counted().min()) {
        (Some(older), _) => Fit::Older(older.clone()),
        (None, Some(newer)) => Fit::Newer(newer.clone()),
        (None, None) => Fit::Unchecked,
    }
}

/// Who asks for a release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// A project of a user's, or a program that one installs.
    User,
    /// The registry, for a can that it is to publish.
    Registry,
}

impl Asker {
    /// The model's `taken`: whether a release is used.
    pub fn takes(self, fit: &Fit) -> bool {
        match (self, fit) {
            (_, Fit::Same) => true,
            (_, Fit::Unchecked) => false,
            (Asker::User, _) => true,
            (Asker::Registry, _) => false,
        }
    }
}

/// With which toolchains a release was checked, by the catalog's record of it, which is of Linux, and by the proofs that the platform list has
/// of it for `platform`.
pub fn checks(cat: &Catalog, r: &CanRecord, platform: &str) -> Vec<Check> {
    let of = |id: &str, on: &str| Some(Check { toolchain: Version::of(id), state: locked_state(cat.toolchain_status(id, on)?) });
    let here = cat.platforms.iter().flat_map(|l| &l.proofs).filter(|p| p.platform == platform && p.name == r.name && p.version == r.version);
    r.supported_toolchains.iter().filter_map(|id| of(id, LINUX_X86_64)).chain(here.filter_map(|p| of(&p.toolchain, platform))).collect()
}

/// The toolchain that runs, on which platform, and for whom.
#[derive(Debug, Clone, Copy)]
pub struct Running<'a> {
    pub toolchain: &'a str,
    pub platform: &'a str,
    pub asker: Asker,
}

impl<'a> Running<'a> {
    pub fn for_user(toolchain: &'a str, platform: &'a str) -> Running<'a> {
        Running { toolchain, platform, asker: Asker::User }
    }

    /// The registry checks its cans on Linux first, and its catalog's records are of that.
    pub fn for_registry(toolchain: &'a str) -> Running<'a> {
        Running { toolchain, platform: LINUX_X86_64, asker: Asker::Registry }
    }

    /// How a release of the catalog fits it.
    pub fn fit(&self, cat: &Catalog, r: &CanRecord) -> Fit {
        fit(&Version::of(self.toolchain), &checks(cat, r, self.platform))
    }

    /// Why a release that fits it so is not used, if it is not.
    pub fn refuses(&self, r: &CanRecord, fit: &Fit) -> Option<String> {
        if self.asker.takes(fit) {
            return None;
        }
        let checked = r.supported_toolchains.join(", ");
        Some(match fit {
            Fit::Unchecked => format!("was checked only with toolchain {checked}, which was revoked since, so no check of it counts"),
            _ => format!("was not checked with toolchain {} (but with {checked})", self.toolchain),
        })
    }
}

/// A version of a can to choose from, and how it fits the toolchain that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered<'a> {
    pub version: &'a str,
    pub fit: Fit,
}

/// The version to propose: the newest that was checked with the toolchain that runs or an older one, and only where there is none, the
/// newest of the others. No pre-release is proposed while there is a release.
pub fn proposed<'a>(all: &[Offered<'a>]) -> Option<&'a str> {
    let may: Vec<(Version, &Offered)> = all.iter().filter(|o| Asker::User.takes(&o.fit)).map(|o| (Version::of(o.version), o)).collect();
    let release = may.iter().any(|(v, _)| v.is_release());
    let newest = |likely: bool| may.iter().filter(|(v, o)| v.is_release() == release && (o.fit.is_likely() || !likely)).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, o)| o.version);
    newest(true).or_else(|| newest(false))
}

/// What an update proposes for a dependency that is at `current`: one that gives it.
pub fn update<'a>(current: &str, all: &[Offered<'a>]) -> Option<&'a str> {
    let current = Version::of(current);
    proposed(&all.iter().filter(|o| Version::of(o.version).gives(&current)).cloned().collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(version: &str) -> Offered<'_> {
        Offered { version, fit: Fit::Same }
    }

    fn with<'a>(version: &'a str, older: bool, toolchain: &str) -> Offered<'a> {
        let v = Version::of(toolchain);
        Offered { version, fit: if older { Fit::Older(v) } else { Fit::Newer(v) } }
    }

    #[test]
    fn the_nearest_toolchain_is_named_and_a_revoked_one_never() {
        let check = |toolchain: &str, state| Check { toolchain: Version::of(toolchain), state };
        let all = [check("0.3.0", Status::Active), check("0.10.0", Status::Yanked), check("0.20.0", Status::Revoked), check("0.30.0", Status::Active), check("0.40.0", Status::Active)];
        for (running, want) in [
            ("0.10.0", Fit::Same),
            ("0.20.0", Fit::Older(Version::of("0.10.0"))),
            ("0.35.0", Fit::Older(Version::of("0.30.0"))),
            ("0.2.0", Fit::Newer(Version::of("0.3.0"))),
        ] {
            assert_eq!(fit(&Version::of(running), &all), want, "{running}");
        }
        assert_eq!(fit(&Version::of("0.20.0"), &all[2..3]), Fit::Unchecked);
    }

    // `cargo add NAME` and `cargo update` of cargo 1.100.1, with these versions in the registry, where each was checked with the toolchain that runs.
    #[test]
    fn what_is_proposed_is_what_cargo_takes_where_the_toolchain_makes_no_difference() {
        for (all, cargo_add) in [
            (&["0.1.0-preview.9", "0.1.0-preview.23"][..], "0.1.0-preview.23"),
            (&["1.0.0", "1.1.0-rc.1"], "1.0.0"),
            (&["1.2.0-rc.1", "1.2.0-rc.2", "1.2.1-rc.1", "1.3.0-rc.1"], "1.3.0-rc.1"),
        ] {
            assert_eq!(proposed(&all.iter().map(|v| same(v)).collect::<Vec<_>>()), Some(cargo_add), "{all:?}");
        }
        assert_eq!(proposed(&[]), None);
        for (current, all, cargo_update) in [
            ("0.1.0-preview.9", &["0.1.0-preview.9", "0.1.0-preview.23"][..], "0.1.0-preview.23"),
            ("0.1.0-preview.23", &["0.1.0-preview.23", "0.1.0", "0.2.0-rc.1"], "0.1.0"),
            ("1.2.0-rc.1", &["1.2.0-rc.1", "1.2.0-rc.2", "1.2.1-rc.1", "1.3.0-rc.1"], "1.2.0-rc.2"),
            ("1.1.0-rc.1", &["1.0.0", "1.1.0-rc.1"], "1.1.0-rc.1"),
            ("1.0.0", &["1.0.0", "1.1.0-rc.1", "2.0.0"], "1.0.0"),
        ] {
            assert_eq!(update(current, &all.iter().map(|v| same(v)).collect::<Vec<_>>()), Some(cargo_update), "from {current} among {all:?}");
        }
    }

    #[test]
    fn a_version_that_an_older_toolchain_checked_is_proposed_before_one_of_a_newer() {
        let (older, newer) = (|v| with(v, true, "0.1.0"), |v| with(v, false, "0.9.0"));
        assert_eq!(proposed(&[same("1.0.0"), older("1.1.0"), newer("1.2.0")]), Some("1.1.0"));
        assert_eq!(proposed(&[newer("1.1.0"), newer("1.2.0")]), Some("1.2.0"));
        assert_eq!(proposed(&[same("1.2.0-rc.1"), newer("1.1.0")]), Some("1.1.0"), "no pre-release while there is a release");
        assert_eq!(proposed(&[Offered { version: "1.0.0", fit: Fit::Unchecked }]), None);
        assert_eq!(update("1.1.0", &[same("1.0.0"), older("1.1.0"), newer("1.2.0")]), Some("1.1.0"));
        assert_eq!(update("1.1.0", &[same("1.0.0"), newer("1.1.0"), newer("1.2.0")]), Some("1.2.0"), "never back");
    }
}
