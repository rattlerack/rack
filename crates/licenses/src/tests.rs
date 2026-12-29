use super::*;

fn expr(s: &str) -> Expr {
    Expr::parse(s).unwrap_or_else(|why| panic!("{s:?} {why}"))
}

fn keys(k: &[&str]) -> Vec<String> {
    k.iter().map(|s| s.to_string()).collect()
}

/// A licence as its maker publishes it, not as SPDX has it (testdata/published).
fn published(id: &str) -> String {
    let path = format!("{}/testdata/published/{id}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn made_of(needed: &str, text: &str) -> Result<Vec<String>, usize> {
    table().made_of(&table().texts(&expr(needed)), text.as_bytes())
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
fn licences_as_their_makers_publish_them_are_known() {
    for (id, keys_of) in [
        ("AGPL-3.0-only", vec!["AGPL-3.0"]),
        ("BSL-1.0", vec!["BSL-1.0"]),
        ("CC0-1.0", vec!["CC0-1.0"]),
        ("GPL-2.0-only", vec!["GPL-2.0"]),
        ("GPL-3.0-only", vec!["GPL-3.0"]),
        ("LGPL-2.1-only", vec!["LGPL-2.1"]),
        ("LGPL-3.0-only", vec!["LGPL-3.0"]),
        ("MIT", vec!["MIT"]),
        ("MPL-2.0", vec!["MPL-2.0"]),
        ("Unlicense", vec!["Unlicense"]),
    ] {
        let text = published(id);
        let got = made_of(id, &text);
        let line = got.as_ref().err().and_then(|n| text.lines().nth(n - 1));
        assert_eq!(got, Ok(keys(&keys_of)), "{id} is not known from {line:?} on");
    }
}

#[test]
fn a_file_may_hold_several_texts_and_the_lgpl_3_needs_the_gpl_3() {
    let both = published("MIT") + "\n---\n\n" + std::str::from_utf8(apache2()).unwrap();
    assert_eq!(made_of("MIT OR Apache-2.0", &both), Ok(keys(&["MIT", "Apache-2.0"])));
    let lgpl = published("LGPL-3.0-only") + &published("GPL-3.0-only");
    assert_eq!(made_of("LGPL-3.0-or-later", &lgpl), Ok(keys(&["LGPL-3.0", "GPL-3.0"])));
    let file = |name: &str, holds: &[&str]| File { name: name.into(), holds: keys(holds) };
    let e = expr("LGPL-3.0-or-later");
    assert_eq!(fault(table(), &e, &[file("COPYING.LESSER", &["LGPL-3.0"])]), Some(Fault::Missing(keys(&["GPL-3.0"]))));
    assert_eq!(fault(table(), &e, &[file("COPYING.LESSER", &["LGPL-3.0"]), file("COPYING", &["GPL-3.0"])]), None);
}

// A place of a template is the author's to fill, so a condition of theirs could stand in it.
#[test]
fn no_condition_hides_in_a_licence_text() {
    let bsd = String::from_utf8(include_bytes!("../testdata/BSD-3-Clause").to_vec()).unwrap();
    let mit = published("MIT");
    let mit = if mit.contains("Copyright") { mit } else { format!("Copyright (c) 2026 Example Authors\n\n{mit}") };
    for (id, text) in [("MIT", &mit), ("BSD-3-Clause", &bsd)] {
        assert_eq!(made_of(id, text), Ok(keys(&[id])), "{id} as it is");
        let line = text.lines().find(|l| l.contains("Copyright")).unwrap();
        for condition in [
            "This software may not be used for commercial purposes.",
            "Commercial use is prohibited.",
            "For non-commercial purposes only.",
            "Selling the software requires a paid agreement.",
            "Not for companies.",
            "Companies pay.",
            "Whoever earns money with it sends half to the author.",
            "The software belongs to everyone who votes for us.",
        ] {
            let places = [
                ("before the text", format!("{condition}\n\n{text}")),
                ("after the text", format!("{text}\n{condition}\n")),
                ("after the copyright line", text.replacen(line, &format!("{line}\n{condition}"), 1)),
                ("in the copyright line", text.replacen(line, &format!("{line} {condition}"), 1)),
                ("before the copyright line", text.replacen(line, &format!("{condition}\n{line}"), 1)),
            ];
            for (place, changed) in places {
                assert!(changed != *text);
                let got = made_of(id, &changed);
                assert!(got.is_err(), "{id} with {condition:?} {place} is taken for {got:?}");
            }
        }
    }
    // The name of the holder is a place of BSD-3-Clause's too.
    let name = bsd.replacen("the copyright holder nor", "the copyright holder, whose software is not for commercial use, nor", 1);
    assert!(name != bsd && made_of("BSD-3-Clause", &name).is_err());
}

#[test]
fn names_and_layout_do_not_matter() {
    let mit = published("MIT");
    let body = &mit[mit.find("Permission").unwrap()..];
    for head in ["Copyright © 2019–2026 Zoë Müller <zoe@example.org>, Example GmbH & Co. KG\nCopyright (c) 2020 The Example Developers\nAll rights reserved.", "The MIT License (MIT)\n\nCopyright (c) 2026 株式会社例", "MIT License\n\nCopyright 2026 A, B, and other contributors (https://example.org/authors)", "Copyright (c) 2014 zkat", "Copyright (c) 2010-2011, Pieter Noordhuis <pcnoordhuis at gmail dot com>", "MIT License\n\nCopyright (c) 2026 rattle-network contributors", "Copyright (c) 2015-present, the example developers and its respective authors <a.b@example.org>"] {
        let text = format!("{head}\n\n{}", body.split_whitespace().collect::<Vec<_>>().join("\n * "));
        assert_eq!(made_of("MIT", &text), Ok(keys(&["MIT"])), "{head}");
    }
    let changed = mit.replacen("without restriction", "with restriction", 1);
    assert!(changed != mit && made_of("MIT", &changed).is_err());
}

#[test]
fn an_unknown_text_is_told_by_its_line() {
    let text = published("MPL-2.0") + "\n\nExhibit C\nYou owe the author a coffee.\n";
    let line = made_of("MPL-2.0", &text).unwrap_err();
    let said: String = text.lines().skip(line - 1).take(3).collect();
    assert!(said.contains("Exhibit C") || said.contains("coffee"), "line {line}: {said:?}");
}

#[test]
fn one_of_the_first_stands_in_license_alone() {
    let file = |name: &str, holds: &[&str]| File { name: name.into(), holds: keys(holds) };
    let of = |e: &str, files: &[File]| fault(table(), &expr(e), files);
    assert_eq!(of("MIT", &[file("LICENSE", &["MIT"])]), None);
    assert_eq!(of("MIT", &[file("LICENSE-MIT", &["MIT"])]), Some(Fault::NotInLicense("LICENSE-MIT".into())));
    assert_eq!(of("MIT OR Apache-2.0", &[file("LICENSE-MIT", &["MIT"]), file("LICENSE-APACHE", &["Apache-2.0"])]), None);
    assert_eq!(of("MIT OR Apache-2.0", &[file("LICENSE", &["MIT"])]), Some(Fault::Missing(keys(&["Apache-2.0"]))));
    assert_eq!(of("MIT", &[file("LICENSE", &["Apache-2.0"])]), Some(Fault::OtherText("LICENSE".into())));
    assert_eq!(of("MIT", &[file("LICENSE", &[])]), Some(Fault::OtherText("LICENSE".into())));
    let offered: Vec<String> = table().offers(&keys(&["MIT"]), &expr("MIT OR Apache-2.0")).iter().map(Expr::to_string).collect();
    assert_eq!(offered, ["MIT"]);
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
