use super::*;

fn expr(s: &str) -> Expr {
    Expr::parse(s).unwrap_or_else(|why| panic!("{s:?} {why}"))
}

#[test]
fn every_open_licence_of_the_list_is_taken_and_no_other() {
    let t = table();
    assert_eq!(t.version, "3.29.0");
    let count = |f: &dyn Fn(&Standing) -> bool| t.licences.values().filter(|s| f(s)).count();
    assert_eq!(t.fedora, "1.75");
    assert_eq!(count(&|s| matches!(s, Standing::Taken { .. })), 456, "the licences that the OSI approved, the FSF calls free or Fedora allows for code, and Libpng");
    assert_eq!(t.licences.len(), 740);
    for id in rack_schema::FIRST_LICENCES {
        assert_eq!(t.refuse(&expr(id)), None, "{id}");
    }
    for s in ["GPL-3.0-or-later", "LGPL-2.1-only", "MIT OR Apache-2.0", "GPL-2.0-only WITH Classpath-exception-2.0", "MPL-2.0 AND (ISC OR 0BSD)", "PSF-2.0", "bzip2-1.0.6", "libpng-2.0", "Libpng", "blessing", "GPL-1.0-or-later", "AGPL-1.0-or-later", "Info-ZIP"] {
        assert_eq!(t.refuse(&expr(s)), None, "{s}");
    }
    for (s, want) in [
        ("GPL-3.0", "GPL-3.0 does not say which licence is meant: say GPL-3.0-only or GPL-3.0-or-later"),
        ("MIT OR LGPL-2.1", "say LGPL-2.1-only or LGPL-2.1-or-later"),
        ("BUSL-1.1", "BUSL-1.1 is not known to rack as an open-source licence: the OSI has not approved it, the FSF does not list it as free, and Fedora does not allow it for code"),
        ("BSD-2-Clause-FreeBSD", "SPDX has withdrawn the identifier BSD-2-Clause-FreeBSD"),
        ("any-OSI", "any-OSI is not known"),
        ("MIT AND Proprietary", "Proprietary is no licence of the SPDX list 3.29.0"),
        ("GPL-2.0-only WITH Classpath", "Classpath is no exception of the SPDX list"),
    ] {
        let why = t.refuse(&expr(s)).unwrap_or_else(|| panic!("{s} is taken")).to_string();
        assert!(why.contains(want), "{s}: {why}");
    }
}

// Licences that keep a use, a field or a user out, and those that Fedora allows for content alone.
#[test]
fn what_is_not_open_source_stays_out() {
    for id in ["SSPL-1.0", "BUSL-1.1", "Elastic-2.0", "FSL-1.1-MIT", "PolyForm-Noncommercial-1.0.0", "CC-BY-NC-4.0", "CC-BY-ND-4.0", "Hippocratic-2.1", "JSON", "CC-BY-3.0", "PDDL-1.0"] {
        assert_eq!(table().refuse(&expr(id)), Some(Refusal::NotOpen(id.into())), "{id}");
        assert_eq!(table().refuse(&expr(&format!("MIT OR {id}"))), Some(Refusal::NotOpen(id.into())), "MIT OR {id}");
    }
}

#[test]
fn files_of_terms_are_known_by_the_names_that_people_use() {
    for name in [
        "LICENSE", "LICENSE-MIT", "LICENSE.txt", "license.md", "Licence", "COPYING.LESSER", "UNLICENSE", "COPYRIGHT", "NOTICE", "NOTICE.md", "Notices.txt", "THIRD_PARTY.md", "THIRD-PARTY-NOTICES.txt",
        "ThirdPartyNotices.txt", "AUTHORS", "CONTRIBUTORS.md", "PATENTS", "CREDITS", "ACKNOWLEDGEMENTS.md", "Acknowledgments", "ATTRIBUTION.txt",
    ] {
        assert_eq!(terms(name), Some(name));
    }
    assert_eq!((terms("licenses/zlib.txt"), terms("LICENSES/MIT.txt"), terms("notices/fonts/OFL")), (Some("licenses"), Some("LICENSES"), Some("notices")));
    for other in ["README.md", "CONTRIBUTING.md", "CHANGELOG.md", "rack.toml", "src/LICENSE", "vendor/LICENSE", "LICENSE/x", "third_party/zlib/zlib.h", "my-license", ""] {
        assert_eq!(terms(other), None, "{other}");
    }
}

#[test]
fn what_a_licence_asks_is_said_unless_a_choice_asks_nothing() {
    let asks = |s: &str| table().asks(&expr(s));
    for s in ["MIT", "Unlicense", "MIT OR GPL-3.0-only", "Apache-2.0 AND BSD-3-Clause"] {
        assert!(asks(s).is_nothing(), "{s}");
    }
    for id in ["GPL-2.0-or-later", "LGPL-3.0-only", "AGPL-3.0-or-later", "MPL-2.0", "EPL-2.0", "EUPL-1.2"] {
        assert_eq!(asks(&format!("MIT AND {id}")).asking, [id]);
    }
    assert_eq!(asks("Later-1.0"), Asks { asking: vec![], unknown: vec!["Later-1.0".into()] });
    // The two lines of says.txt, which the registry's site reads too: each has its places and no other.
    let lines: Vec<&str> = include_str!("../spdx/says.txt").split_terminator('\n').collect();
    let places = |line: &str| line.split('{').skip(1).map(|p| p.split_once('}').map(|(name, _)| name.to_string())).collect::<Vec<_>>();
    let of = |names: &[&str]| names.iter().map(|n| Some(n.to_string())).collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    assert_eq!((places(lines[0]), places(lines[1])), (of(&["can", "licence"]), of(&["can", "licence", "unknown"])));
    assert!(lines.iter().all(|l| l.matches('{').count() == l.matches('}').count() && l.trim() == *l), "{lines:?}");
    let remark = |licence: &str| Asks::of(licence).remark("gnu 1.0.0", licence);
    assert_eq!(remark("MIT OR GPL-3.0-only"), None);
    assert_eq!(remark("GPL-3.0-only").unwrap(), "gnu 1.0.0 is under GPL-3.0-only, which asks something of whoever passes on a program made with it: read its licence before you do");
    assert_eq!(remark("Later-1.0 AND Next-2.0").unwrap(), "gnu 1.0.0 is under Later-1.0 AND Next-2.0, and this rack does not know what Later-1.0 and Next-2.0 asks: read it before you pass on a program made with it");
}
