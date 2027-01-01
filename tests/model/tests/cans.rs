//! rack's decisions about the list of cans beside the catalog (`rack_trust::split` and `decide_cans`) against the Lean model
//! they follow (`formal/RackFormal/Cans.lean`), run through the Rust package lungo generates from it: on 10,000 random
//! orders of releases and 20,000 generated lists, drawn from a random source of fixed seed.

use std::collections::BTreeMap;

use lungo::{List, Nat};
use rack_model::{cans as formal, catalog, dependencies, platforms, project};
use rack_schema::{Archive, CanKind, CanRecord, Expr, Need, Status as RecordStatus, Time};
use rack_trust::{CanFact, CansCandidate, CansListing, CansReason, FileFact, ProofFact, Reason, Snapshot, Status, ToolchainFact, decide_cans, split};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_of;
#[allow(dead_code)] // the table and files of the module are other tests'
mod licence;
use licence::model_expr;

const NAMES: [&str; 4] = ["a", "b", "c", "d"];

fn nat(n: i64) -> Nat {
    Nat::from(u64::try_from(n).expect("the model's numbers are naturals"))
}

fn record(name: &str, version: &str, license: &str, dependencies: BTreeMap<String, String>) -> CanRecord {
    CanRecord {
        name: name.into(),
        version: version.into(),
        owner: "alice".into(),
        description: "d".into(),
        homepage: "https://example.test/x".into(),
        license: license.into(),
        dependencies,
        kinds: Default::default(),
        archive: Archive { url: String::new(), sha256: String::new(), size_bytes: 1 },
        source_repo: String::new(),
        source_commit: String::new(),
        source_path: ".".into(),
        reviewed: true,
        supported_toolchains: vec![],
        proof_report_sha256_by_toolchain: Default::default(),
        proof_report_url_by_toolchain: Default::default(),
        state: RecordStatus::Active,
        reason: None,
        published_at: Time::from_unix(0),
    }
}

fn model_release(r: &CanRecord) -> formal::Release {
    // Three numbers of nine digits at the most, by which a rack from before the list reads a version.
    let plain = |v: &String| v.split('.').count() == 3 && v.split('.').all(|p| p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()));
    let dependencies = r.dependencies.iter().map(|(n, v)| project::Request { name: n.clone(), version: model_of(v) }).collect();
    formal::Release {
        crate_: dependencies::Crate { name: r.name.clone(), version: model_of(&r.version), dependencies, build_dependencies: List(vec![]), test_dependencies: List(vec![]) },
        licence: model_expr(&Expr::parse(&r.license).unwrap()),
        needs: model_of(rack_schema::rack_for(r)),
        // A record says of its can's files of terms no more than that one of them needs a later rack.
        terms: List(if r.kinds.contains(&CanKind::Terms) { vec![formal::TermsFile::Later] } else { vec![] }),
        readable: r.kinds.iter().all(|k| *k == CanKind::Terms) && r.dependencies.values().chain([&r.version]).all(plain),
    }
}

#[test]
fn files_of_terms_are_told_as_the_model_says() {
    use rack_licenses::{TermsFile, names_terms, terms};
    let paths = ["LICENSE", "NOTICE", "LICENSE-MIT", "license", "COPYING", "NOTICE.md", "THIRD_PARTY.md", "licenses/MIT"];
    let model = |f: &TermsFile| match f {
        TermsFile::Always => formal::TermsFile::Always,
        TermsFile::WithTheList => formal::TermsFile::WithTheList,
        TermsFile::Later => formal::TermsFile::Later,
    };
    let mut told = 0;
    for set in 0..1usize << paths.len() {
        let files: Vec<TermsFile> = paths.iter().enumerate().filter(|(i, _)| set & (1 << i) != 0).map(|(_, p)| TermsFile::of(terms(p).map(|_| *p).unwrap())).collect();
        for licence in ["MIT", "GPL-3.0-only", "MIT OR Apache-2.0"] {
            let e = Expr::parse(licence).unwrap();
            let got = names_terms(&e, &files);
            assert_eq!(got, formal::names_terms(model_expr(&e), files.iter().map(model).collect()), "{licence}, {files:?}");
            told += usize::from(got);
        }
    }
    assert!(told > 100 && told < 3 << paths.len(), "{told}");
}

#[test]
fn split_agrees_with_model() {
    let mut r = Pcg::new(29, 1);
    let (mut catalog, mut beside_for_dependency) = (0, 0);
    for i in 0..10_000 {
        let mut all: Vec<CanRecord> = Vec::new();
        for _ in 0..r.int_n(9) {
            let license = r.pick(&["MIT", "MIT", "MIT", "Apache-2.0", "GPL-3.0-only", "MIT OR Apache-2.0", "MIT WITH X", "0BSD"]);
            let deps = (0..r.int_n(3)).map(|_| if all.is_empty() || r.int_n(12) == 0 { (r.pick(&NAMES).to_string(), "9.0.0".to_string()) } else { let d = &all[r.int_n(all.len())]; (d.name.clone(), d.version.clone()) }).collect();
            let (name, version) = (r.pick(&NAMES), format!("1.{}.0{}", all.len(), r.pick(&["", "", "", "", "-rc.1", "+a", "-20231215120000"])));
            let mut one = record(name, &version, license, deps);
            one.kinds.extend(CanKind::ALL.into_iter().filter(|_| r.int_n(12) == 0));
            all.push(one);
        }
        let got = split(&all);
        let want = formal::split(all.iter().map(model_release).collect());
        let model = |l: &[CanRecord]| l.iter().map(model_release).collect::<List<_>>();
        let beside: List<_> = got.beside.iter().map(|(r, rack)| (model_release(r), model_of(rack))).collect();
        assert_eq!((model(&got.catalog), beside), (want.catalog, want.beside), "case {i}: {all:?}");
        catalog += got.catalog.len();
        beside_for_dependency += got.beside.iter().filter(|(r, _)| r.license == "MIT").count();
    }
    assert!(catalog > 1000 && beside_for_dependency > 1000, "{catalog} in the catalog, {beside_for_dependency} beside it for a dependency");
}

fn status(s: Status) -> catalog::Status {
    match s {
        Status::Active => catalog::Status::Active,
        Status::Yanked => catalog::Status::Yanked,
        Status::Revoked => catalog::Status::Revoked,
    }
}

fn can(c: &CanFact) -> catalog::CanRec {
    catalog::CanRec { name: c.name.clone(), version: c.version.clone(), immutable: c.immutable.clone(), reviewed: c.reviewed, state: status(c.state), supported: List(c.supported.clone()), reports: List(vec![]) }
}

fn owners(o: &BTreeMap<String, String>) -> List<(String, String)> {
    o.iter().map(|(n, l)| (n.clone(), l.clone())).collect()
}

fn need(n: &Need) -> formal::Need {
    formal::Need { name: n.name.clone(), version: n.version.clone(), rack: model_of(&n.rack) }
}

fn listing(l: &CansListing) -> formal::Listing {
    let proof = |p: &ProofFact| platforms::Proof { name: p.name.clone(), version: p.version.clone(), toolchain: p.toolchain.clone(), platform: p.platform.clone(), report: p.report.clone() };
    formal::Listing {
        sequence: nat(l.sequence),
        payload_hash: l.payload_hash.clone(),
        previous_hash: l.previous_hash.clone(),
        catalog_hash: l.catalog_hash.clone(),
        cans: l.cans.iter().map(can).collect(),
        needs: l.needs.iter().map(need).collect(),
        owners: owners(&l.owners),
        proofs: l.proofs.iter().map(proof).collect(),
    }
}

fn reason(r: &formal::Reason) -> CansReason {
    match r {
        formal::Reason::WrongKey => CansReason::WrongKey,
        formal::Reason::BadSignature => CansReason::BadSignature,
        formal::Reason::WrongRegistry => CansReason::WrongRegistry,
        formal::Reason::OtherCatalog => CansReason::OtherCatalog,
        formal::Reason::Unreviewed => CansReason::Unreviewed,
        formal::Reason::ListedTwice => CansReason::ListedTwice,
        formal::Reason::OtherOwner => CansReason::OtherOwner,
        formal::Reason::UnlistedToolchain => CansReason::UnlistedToolchain,
        formal::Reason::UnlistedRelease => CansReason::UnlistedRelease,
        formal::Reason::Rollback => CansReason::Rollback,
        formal::Reason::Equivocation => CansReason::Equivocation,
        formal::Reason::BrokenChain => CansReason::BrokenChain,
        formal::Reason::CanBroken { why } => CansReason::CanBroken(match why {
            catalog::Reason::CanRemoved => Reason::CanRemoved,
            catalog::Reason::CanMutated => Reason::CanMutated,
            catalog::Reason::CanUnrevoked => Reason::CanUnrevoked,
            catalog::Reason::SupportWithdrawn => Reason::SupportWithdrawn,
            other => panic!("the model breaks a can by {other:?}"),
        }),
        formal::Reason::NeedChanged => CansReason::NeedChanged,
        formal::Reason::ProofWithdrawn => CansReason::ProofWithdrawn,
    }
}

struct Gen(Pcg);

impl Gen {
    /// True `n - 1` times of `n`.
    fn mostly(&mut self, n: usize) -> bool {
        self.0.int_n(n) > 0
    }

    fn can(&mut self, name: &str) -> CanFact {
        let supported = if self.mostly(25) { "0.1.0" } else { "9.9.9" };
        CanFact { name: name.into(), version: "1.0.0".into(), immutable: "i".into(), reviewed: self.mostly(12), state: self.0.pick(&[Status::Active, Status::Active, Status::Yanked, Status::Revoked]), supported: vec![supported.into()], reports: vec![] }
    }

    fn proof(&mut self, cans: &[CanFact]) -> ProofFact {
        let name = if cans.is_empty() || !self.mostly(15) { "nobody".to_string() } else { cans[self.0.int_n(cans.len())].name.clone() };
        ProofFact { name, version: "1.0.0".into(), toolchain: "0.1.0".into(), platform: if self.mostly(20) { "macos-arm64" } else { "plan9-riscv64" }.into(), report: self.0.pick(&["r", "s"]).to_string() }
    }

    fn listing(&mut self, sequence: i64) -> CansListing {
        let mut names: Vec<&str> = NAMES[..3].iter().copied().filter(|_| self.0.int_n(2) == 0).collect();
        if !self.mostly(15) {
            names.push("listed");
        }
        let cans: Vec<CanFact> = names.into_iter().map(|n| self.can(n)).collect();
        // A can that the catalog has other releases of, mostly with its owner.
        let mut owners: BTreeMap<String, String> = cans.iter().map(|c| (c.name.clone(), "alice".into())).collect();
        if self.0.int_n(4) == 0 {
            owners.insert("listed".into(), if self.mostly(3) { "bob" } else { "mallory" }.into());
        }
        // Every record's, and now and then one of a release that needs a later rack.
        let mut needs: Vec<Need> = cans.iter().map(|c| Need { name: c.name.clone(), version: c.version.clone(), rack: "1.0.0".into() }).collect();
        if self.0.int_n(3) == 0 {
            needs.push(Need { name: if self.mostly(8) { "later" } else { "listed" }.into(), version: "1.0.0".into(), rack: "9.0.0".into() });
        }
        let proofs = (0..self.0.int_n(3)).map(|_| self.proof(&cans)).collect();
        CansListing { sequence, payload_hash: format!("l{sequence}"), previous_hash: None, catalog_hash: format!("c{sequence}"), cans, needs, owners, proofs }
    }

    /// A list after `t`, with one thing or another of it changed.
    fn after(&mut self, t: &CansListing) -> CansListing {
        let mut l = t.clone();
        l.sequence = 0.max(t.sequence + self.0.int_n(4) as i64 - 1);
        (l.payload_hash, l.catalog_hash) = (format!("l{}", l.sequence), format!("c{}", l.sequence));
        if l.sequence == t.sequence && !self.mostly(3) {
            l.payload_hash = "another".into();
        }
        l.previous_hash = self.mostly(5).then(|| t.payload_hash.clone());
        if !l.cans.is_empty() && !self.mostly(3) {
            let i = self.0.int_n(l.cans.len());
            match self.0.int_n(4) {
                0 => drop(l.cans.remove(i)),
                1 => l.cans[i].immutable = "j".into(),
                2 => l.cans[i].supported.clear(),
                _ => l.cans[i].state = Status::Active,
            }
        }
        if !l.needs.is_empty() && !self.mostly(8) {
            let i = self.0.int_n(l.needs.len());
            if self.mostly(2) { drop(l.needs.remove(i)) } else { l.needs[i].rack = "8.0.0".into() }
        }
        if !l.proofs.is_empty() && !self.mostly(6) {
            l.proofs.remove(0);
        }
        l
    }
}

#[test]
fn decide_agrees_with_model() {
    let mut g = Gen(Pcg::new(29, 2));
    let catalog_owners = BTreeMap::from([("listed".to_string(), "bob".to_string())]);
    let files = [FileFact { toolchain: "0.1.0".into(), platform: "macos-arm64".into(), immutable: "f".into(), status: Status::Active }];
    let model_files = || files.iter().map(|f| platforms::File { toolchain: f.toolchain.clone(), platform: f.platform.clone(), immutable: f.immutable.clone(), status: status(f.status) }).collect::<List<_>>();
    let listed = CanFact { name: "listed".into(), version: "1.0.0".into(), immutable: "c".into(), reviewed: true, state: Status::Active, supported: vec![], reports: vec![] };
    let (mut taken, mut reasons) = (0, BTreeMap::new());
    for i in 0..20_000 {
        let prior = g.mostly(5).then(|| g.listing(5));
        let l = match &prior {
            Some(t) if g.mostly(6) => g.after(t),
            _ => g.listing(5),
        };
        let sequence = if g.mostly(12) { l.sequence } else { l.sequence + 1 };
        let beside = Snapshot { sequence, payload_hash: format!("c{sequence}"), previous_hash: None, toolchains: vec![ToolchainFact { id: "0.1.0".into(), immutable: "t".into(), status: Status::Active }], cans: vec![listed.clone()] };
        let c = CansCandidate { key_matches: g.mostly(15), signature_valid: g.mostly(15), registry_matches: g.mostly(15), review_optional: g.mostly(3), listing: l };
        let got = decide_cans(prior.as_ref(), &beside, &catalog_owners, &files, &c);
        let model_catalog = catalog::Snapshot {
            sequence: nat(beside.sequence),
            payload_hash: beside.payload_hash.clone(),
            previous_hash: None,
            toolchains: beside.toolchains.iter().map(|t| catalog::ToolchainRec { id: t.id.clone(), immutable: t.immutable.clone(), status: status(t.status) }).collect(),
            cans: beside.cans.iter().map(can).collect(),
        };
        let candidate = formal::Candidate { key_matches: c.key_matches, signature_valid: c.signature_valid, registry_matches: c.registry_matches, review_optional: c.review_optional, listing: listing(&c.listing) };
        let want = match formal::decide(prior.as_ref().map(listing), model_catalog, owners(&catalog_owners), model_files(), candidate) {
            formal::Verdict::Accept => None,
            formal::Verdict::Reject { reason: r } => Some(reason(&r)),
        };
        assert_eq!(got, want, "case {i}\nprior {prior:?}\ncandidate {c:?}");
        match got {
            None => taken += 1,
            Some(r) => *reasons.entry(format!("{r:?}")).or_insert(0) += 1,
        }
    }
    // Fourteen reasons, and a can broken in each of four ways.
    assert!(taken > 0 && reasons.len() == 18, "taken {taken}; refused by reason {reasons:?}");
}

// What a rack reads of a list: the records whose rack is no later than its own, or nothing where one of those is not of its form.
#[test]
fn read_agrees_with_model() {
    let mut r = Pcg::new(29, 3);
    let racks = ["1.0.0", "1.9.0", "1.10.0", "2.0.0"];
    let (mut whole, mut passed, mut refused) = (0, 0, 0);
    for case in 0..5_000 {
        let own = r.pick(&racks);
        let (mut texts, mut entries) = (vec![], vec![]);
        for i in 0..r.int_n(4) {
            let (rack, good) = (r.pick(&racks), r.int_n(5) != 0);
            let c = record(&format!("can{i}"), "1.0.0", "MIT", BTreeMap::new());
            let mut fields = format!(r#""archive":{{"sha256":"{0}","sizeBytes":1,"url":"https://cans.example.test/can{i}/release/1.0.0/a.tar.gz"}},"dependencies":{{}},"description":"a","homepage":"https://example.test/x","license":"MIT","name":"can{i}","owner":"alice","proofReportSha256ByToolchain":{{"0.1.0":"{0}"}},"proofReportUrlByToolchain":{{"0.1.0":"https://cans.example.test/can{i}/release/1.0.0/b.json"}},"publishedAt":"2026-12-19T00:00:00Z","rack":"{rack}","reason":null,"sourceCommit":"{1}","sourcePath":".","sourceRepo":"https://github.com/alice/a","state":"active","supportedToolchains":["0.1.0"],"version":"1.0.0""#, "a".repeat(64), "b".repeat(40));
            if !good {
                fields.push_str(r#","zeal":1"#);
            }
            texts.push(format!("{{{fields}}}"));
            let need = formal::Need { name: c.name.clone(), version: c.version.clone(), rack: model_of(rack) };
            let known = catalog::CanRec { name: c.name.clone(), version: c.version.clone(), immutable: String::new(), reviewed: true, state: catalog::Status::Active, supported: List(vec![]), reports: List(vec![]) };
            entries.push(formal::Entry { need, can: good.then_some(known) });
        }
        let owners: Vec<String> = (0..texts.len()).map(|i| format!(r#""can{i}":"alice""#)).collect();
        let list = format!(r#"{{"cans":[{}],"catalogPayloadSha256":"{}","kind":"cans","owners":{{{}}},"previousPayloadSha256":null,"proofs":[],"registryId":"3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42","schema":1,"sequence":1}}"#, texts.join(","), "a".repeat(64), owners.join(","));
        let got = rack_schema::Cans::read(list.as_bytes(), &rack_schema::Version::of(own));
        let want = formal::read(model_of(own), entries.into_iter().collect());
        let names = |l: List<catalog::CanRec>| l.0.into_iter().map(|c| c.name).collect::<Vec<_>>();
        match (&got, want.map(names)) {
            (Ok(l), Some(want)) => {
                assert_eq!(l.cans.iter().map(|c| c.name.clone()).collect::<Vec<_>>(), want, "case {case}: rack {own} of {list}");
                if l.later().next().is_some() { passed += 1 } else { whole += 1 }
            }
            (Err(_), None) => refused += 1,
            (got, want) => panic!("case {case}: rack {own} of {list}: {got:?}, and the model {want:?}"),
        }
    }
    assert!(whole > 300 && passed > 300 && refused > 300, "{whole} {passed} {refused}");
}
