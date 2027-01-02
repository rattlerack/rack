//! Which cans a project or a workspace gets, and what keeps it from getting any, against the Lean model (`formal/RackFormal/Selection.lean`), run
//! through the Rust package lungo generates from it: what `rack_registry::discover` reads and refuses, and what `rack_registry::select` takes of it.

use std::collections::{BTreeMap, BTreeSet};

use rack_failure::{Code, Error};
use rack_model::catalog::UseVerdict;
use rack_model::project as versions_of;
use rack_model::selection as formal;
use rack_registry::{Catalogs, Mode, RootMember, Roots, Running, discover, select};
use rack_schema::{Archive, CanRecord, Payload, Status, Time, ToolchainRecord, version::bare};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_of;

const TOOLCHAIN: &str = "0.1.0";
const OTHER: &str = "0.9.0";

/// A catalog lists every toolchain that it says a release was checked with.
fn toolchain(id: &str) -> ToolchainRecord {
    ToolchainRecord {
        id: id.into(),
        toolchain_module_version: id.into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        archive: Archive { url: String::new(), sha256: String::new(), size_bytes: 1 },
        status: Status::Active,
        created_at: Time::now(),
        proof_report_sha256: String::new(),
        notes: String::new(),
    }
}

type Asks = BTreeMap<String, String>;

fn release(name: &str, version: &str, state: Status, fits: bool, asks: &Asks) -> CanRecord {
    CanRecord {
        name: name.into(),
        version: version.into(),
        owner: "alice".into(),
        description: String::new(),
        homepage: String::new(),
        license: String::new(),
        dependencies: asks.clone(),
        kinds: Default::default(),
        archive: Archive { url: String::new(), sha256: format!("{name}@{version}"), size_bytes: 1 },
        source_repo: String::new(),
        source_commit: String::new(),
        source_path: ".".into(),
        reviewed: true,
        supported_toolchains: vec![if fits { TOOLCHAIN } else { OTHER }.into()],
        proof_report_sha256_by_toolchain: BTreeMap::new(),
        proof_report_url_by_toolchain: BTreeMap::new(),
        state,
        reason: (state != Status::Active).then(|| "a mistake".into()),
        published_at: Time::now(),
    }
}

fn model_asks(asks: &Asks) -> lungo::List<versions_of::Request> {
    asks.iter().map(|(n, v)| versions_of::Request { name: n.clone(), version: model_of(v) }).collect()
}

/// A crate at hand: its name, its version and what it asks for.
type Own = (String, String, Asks);

/// What rack and the model make of these releases for the crates at hand, which are a workspace's members or a project by itself.
fn both(releases: &[CanRecord], own: &[Own], members: bool) -> (Result<Vec<String>, Error>, formal::Verdict) {
    let parsed = Payload { registry_id: String::new(), sequence: 1, issued_at: Time::now(), toolchains: vec![toolchain(TOOLCHAIN), toolchain(OTHER)], cans: releases.to_vec(), owners: BTreeMap::new(), previous_payload_sha256: None };
    let catalog = rack_trust::Catalog { envelope: vec![], payload: vec![], parsed, platforms: None, later: vec![] };
    let roots = if members {
        Roots::Members(own.iter().map(|(name, version, asks)| (name.clone(), RootMember { file: format!("{name}/rack.toml"), version: version.clone(), dependencies: asks.clone() })).collect())
    } else {
        Roots::project(&own[0].0, own[0].2.clone())
    };
    let got = discover(Catalogs { snapshot: &catalog.parsed, latest: &catalog }, &Running::for_registry(TOOLCHAIN), &roots, Mode::ForNewLock).and_then(|d| select(&d, &roots));
    let model = releases.iter().map(|r| formal::Release {
        name: r.name.clone(),
        version: model_of(&r.version),
        r#use: match r.state {
            Status::Active => UseVerdict::Allow,
            Status::Yanked => UseVerdict::RejectYanked,
            Status::Revoked => UseVerdict::RejectRevoked,
        },
        fits: r.supported_toolchains.iter().any(|t| t == TOOLCHAIN),
        dependencies: model_asks(&r.dependencies),
    });
    let at_hand = own.iter().map(|(name, version, asks)| formal::Own { name: name.clone(), version: model_of(version), is_member: members, dependencies: model_asks(asks) });
    let want = formal::select(model.collect(), at_hand.collect());
    (got.map(|cans| cans.iter().map(|c| format!("{}@{}", c.name, bare(&c.version))).collect()), want)
}

/// The words of a model's version, as rack writes them.
fn text(v: &versions_of::Version) -> String {
    let parts = v.pre.0.iter().map(|p| match p {
        versions_of::Part::Number { n } => n.to_string(),
        versions_of::Part::Word { codes } => codes.0.iter().map(|c| c.to_string().parse::<u8>().unwrap() as char).collect(),
    });
    let pre: Vec<String> = parts.collect();
    format!("{}.{}.{}{}{}", v.major, v.minor, v.patch, if pre.is_empty() { "" } else { "-" }, pre.join("."))
}

fn key(q: &versions_of::Request) -> String {
    format!("{}@{}", q.name, text(&q.version))
}

/// The name of a refusal of the model's, and what rack says for it: its code, and words that its message has to have.
fn says(why: &formal::Refusal) -> (&'static str, &'static [Code], Vec<String>) {
    const RESOLUTION: &[Code] = &[Code::Resolution];
    match why {
        formal::Refusal::OnProject { asked } => ("on project", RESOLUTION, vec![format!(" asks for {}, and {} is the project itself", key(asked), asked.name)]),
        formal::Refusal::MemberNotGiven { asked } => ("member not given", RESOLUTION, vec![format!(" asks for {}, and {}/rack.toml is ", key(asked), asked.name)]),
        formal::Refusal::Unknown { asked } => ("unknown", RESOLUTION, vec![format!(" asks for {}, which the catalog does not list", key(asked))]),
        formal::Refusal::NotUsable { asked } => ("not usable", &[Code::Yanked, Code::Revoked], vec![format!("{} is ", key(asked))]),
        formal::Refusal::DoesNotFit { asked } => ("does not fit", RESOLUTION, vec![format!(" asks for {}, which was not checked with toolchain", key(asked))]),
        formal::Refusal::ReadsTooMany => ("reads too many", RESOLUTION, vec!["reads more than 500 releases".into()]),
        formal::Refusal::TwoMajors { first, second } => ("two majors", RESOLUTION, vec![format!(" asks for {} and ", key(first)), format!(" asks for {}: a graph holds one major version", key(second))]),
        formal::Refusal::NotGiven { asked } => ("not given", RESOLUTION, vec![format!(" asks for {}, which takes a release", key(asked))]),
        formal::Refusal::Circle { .. } => ("circle", RESOLUTION, vec!["depend on each other in a cycle: ".into()]),
        formal::Refusal::TooMany => ("too many", RESOLUTION, vec!["cans, more than 256".into()]),
    }
}

/// Holds what rack makes of a case to what the model does, and gives the name of the outcome.
fn agree(releases: &[CanRecord], own: &[Own], members: bool) -> &'static str {
    let at = || format!("members {members}, own {own:?}, releases {:?}", releases.iter().map(|r| (&r.name, &r.version, r.state, &r.supported_toolchains, &r.dependencies)).collect::<Vec<_>>());
    match both(releases, own, members) {
        (Ok(got), formal::Verdict::Locked { cans }) => {
            let want: BTreeSet<String> = cans.0.iter().map(|r| format!("{}@{}", r.name, text(&r.version))).collect();
            assert_eq!((got.len(), got.into_iter().collect::<BTreeSet<_>>()), (cans.0.len(), want), "{}", at());
            "locked"
        }
        (Err(e), formal::Verdict::Refused { why }) => {
            let (name, codes, words) = says(&why);
            // rack writes a release's version with its build metadata, which the model does not have.
            let said = e.to_string().replace("+built.1", "");
            assert!(codes.contains(&e.code) && words.iter().all(|w| said.contains(w.as_str())), "{name}, {words:?}: {said}\n{}", at());
            if let formal::Refusal::Circle { names } = &why {
                // The circle is the end of the way to it that rack shows, from where its last crate is met first.
                let way: Vec<&str> = said.split("cycle: ").nth(1).unwrap().split(" → ").map(|k| k.split('@').next().unwrap()).collect();
                let from = way.iter().position(|n| n == way.last().unwrap()).unwrap();
                assert!(from + 1 < way.len() && way[from..].iter().all(|n| names.0.iter().any(|m| m == n)), "{said}: {names:?}");
                for pair in way[from..].windows(2) {
                    let needs = |asks: &Asks| asks.contains_key(pair[1]);
                    assert!(own.iter().any(|(n, _, asks)| n == pair[0] && needs(asks)) || releases.iter().any(|r| r.name == pair[0] && needs(&r.dependencies)), "{said}");
                }
            }
            name
        }
        (got, want) => panic!("rack: {got:?}\nthe model: {want:?}\n{}", at()),
    }
}

#[test]
fn selection_model_agrees() {
    const CANS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    const MEMBERS: [&str; 3] = ["x", "y", "z"];
    // What is listed, what is asked for, and a version that is asked for and not listed.
    const LISTED: [&str; 7] = ["1.0.0", "1.1.0-rc.2", "1.1.0", "1.2.0+built.1", "1.9.0", "1.10.0", "2.0.0"];
    let mut r = Pcg::new(41, 7);
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for run in 0..20_000 {
        // Each run is as strict as another is lax, so that deep graphs are locked and every refusal comes up.
        let faults = run % 4 == 0;
        let version = |r: &mut Pcg| -> String {
            match r.int_n(if faults { 24 } else { 400 }) {
                0 => "2.0.0".into(),
                1 | 3 | 4 => "1.1.0-rc.2".into(),
                2 => "1.3.0".into(),
                _ => r.pick(&["1.0.0", "1.1.0", "1.2.0", "1.9.0", "1.10.0"]).to_string(),
            }
        };
        let asks = |r: &mut Pcg, names: &[&str], own: &str, one_in: i64| -> Asks {
            let mut out = Asks::new();
            for n in names.iter().filter(|n| **n != own) {
                if r.int_n(one_in as _) == 0 {
                    out.insert(n.to_string(), version(r));
                }
            }
            out
        };
        let members = r.int_n(2) == 0;
        let near: Vec<&str> = CANS.iter().chain(&MEMBERS).copied().collect();
        // Where circles are not looked for, a can asks only for later ones.
        let releases: Vec<CanRecord> = CANS.iter().enumerate().flat_map(|(i, n)| LISTED.map(|v| (i, *n, v))).map(|(i, n, v)| {
            let circles = r.int_n(8) == 0;
            let mut needs = asks(&mut r, if circles { &CANS } else { &CANS[i + 1..] }, n, 4);
            if r.int_n(if faults { 40 } else { 300 }) == 0 {
                needs.insert("x".into(), r.pick(&["1.0.0", "1.9.0"]).to_string());
            }
            let state = match r.int_n(if faults { 40 } else { 2000 }) {
                0 => Status::Yanked,
                1 => Status::Revoked,
                _ => Status::Active,
            };
            let fits = r.int_n(if faults { 40 } else { 2000 }) != 0;
            release(n, v, state, fits, &needs)
        }).collect();
        let own: Vec<Own> = if members {
            MEMBERS.iter().map(|n| (n.to_string(), "1.2.0".to_string(), asks(&mut r, if faults { &near } else { &CANS }, n, 4))).collect()
        } else {
            vec![("x".into(), "1.2.0".into(), asks(&mut r, &CANS, "x", 2))]
        };
        *seen.entry(agree(&releases, &own, members)).or_default() += 1;
    }
    assert!(seen["locked"] > 7_000, "{seen:?}");
    for name in ["on project", "member not given", "unknown", "not usable", "does not fit", "two majors", "not given", "circle"] {
        assert!(seen.get(name).copied().unwrap_or(0) > 50, "{name} came up {:?} times: the cases do not exercise it. {seen:?}", seen.get(name));
    }
}

/// As many cans as a lock holds, and as many releases as are read, and one more of each.
#[test]
fn selection_model_agrees_at_its_bounds() {
    let none = Asks::new();
    let own = |asks: Asks| vec![("x".to_string(), "1.0.0".to_string(), asks)];
    for (n, want) in [(256, "locked"), (257, "too many")] {
        let releases: Vec<CanRecord> = (0..n).map(|i| release(&format!("n{i}"), "1.0.0", Status::Active, true, &none)).collect();
        let asks = releases.iter().map(|r| (r.name.clone(), r.version.clone())).collect();
        assert_eq!(agree(&releases, &own(asks), false), want, "{n} cans");
    }
    // Twenty cans, each of which asks for its own version of the same twenty-four, are five hundred releases read.
    let version = |i: usize| format!("1.{i}.0");
    let mut releases: Vec<CanRecord> = (0..24).flat_map(|j| (0..20).map(move |i| (j, i))).map(|(j, i)| release(&format!("below{j}"), &version(i), Status::Active, true, &none)).collect();
    releases.extend((0..20).map(|i| release(&format!("asks{i}"), "1.0.0", Status::Active, true, &(0..24).map(|j| (format!("below{j}"), version(i))).collect())));
    releases.push(release("more", "1.0.0", Status::Active, true, &none));
    let mut asks: Asks = (0..20).map(|i| (format!("asks{i}"), "1.0.0".to_string())).collect();
    assert_eq!(agree(&releases, &own(asks.clone()), false), "locked");
    asks.insert("more".into(), "1.0.0".into());
    assert_eq!(agree(&releases, &own(asks), false), "reads too many");
}
