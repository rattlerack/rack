//! What is proved of three published cans, whose archives and proof reports are in testdata/proved: what rack derives is what a person read in
//! their source, and a statement that says otherwise is refused.

use std::collections::BTreeMap;
use std::io::Read;

use rack_failure::Code;
use rack_schema::{LockedCan, Manifest, ProofReport, Statement};

use crate::{Derived, TRUSTED, derive};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/proved/");

struct Can {
    files: BTreeMap<String, String>,
    report: ProofReport,
    statement: String,
}

impl Can {
    fn read(name: &str) -> Can {
        let read = |ending: &str| std::fs::read(format!("{DATA}{name}{ending}")).unwrap();
        let mut files = BTreeMap::new();
        for e in tar::Archive::new(flate2::read::GzDecoder::new(&read(".tar.gz")[..])).entries().unwrap() {
            let mut e = e.unwrap();
            let path = e.path().unwrap().to_str().unwrap().split_once('/').unwrap().1.to_string();
            let mut text = String::new();
            if e.header().entry_type().is_file() {
                e.read_to_string(&mut text).unwrap();
                files.insert(path, text);
            }
        }
        Can { files, report: ProofReport::parse(&read(".json")).unwrap(), statement: String::from_utf8(read(".toml")).unwrap() }
    }

    fn derived(&self) -> Derived {
        derive(&self.files, &self.report).unwrap()
    }

    /// The same can with a piece of a file replaced.
    fn with(mut self, file: &str, from: &str, to: &str) -> Can {
        let text = &self.files[file];
        assert!(text.contains(from), "{file} has no {from:?}");
        let text = text.replacen(from, to, 1);
        self.files.insert(file.into(), text);
        self
    }

    /// What the can's statement is refused for, once this is replaced in it.
    fn refused(&self, from: &str, to: &str) -> String {
        assert!(self.statement.contains(from));
        let s = Statement::parse(self.statement.replacen(from, to, 1).as_bytes()).unwrap();
        let e = self.derived().check(&s).unwrap_err();
        assert_eq!(e.code, Code::Policy);
        e.to_string()
    }
}

const TOTAL: &str = "Under Rattle's assumptions, every function gives a result for every input. None runs forever, panics (stops the program with an error) or accesses an array out of bounds.";
const BUT: &str = "Under Rattle's assumptions, every function but those named under Not proved gives a result for every input. None of them runs forever or panics (stops the program with an error). No function at all accesses an array out of bounds.";
const MEMORY: &str = "The functions may use memory, and do nothing else: they reach no file, network or clock.";
const NO_UNSAFE: &str = "There is no `unsafe` code.";

const NO_LIMIT: &str = "What the functions do beside giving their results: the crate sets them no limit.";
const NO_IO: &str = "That the functions use no heap memory. They do no IO of their own, but the crate has no `specs/Allows.antt`, so a crate that limits its own functions cannot call them.";

/// A can: its name, version, how many functions it has and how many of them are public, those with a contract on their result, the types that keep a
/// promise, and what is said of the cans that it is built on.
type Reading<'a> = (&'a str, &'a str, usize, usize, &'a [&'a str], &'a [&'a str], Option<&'a str>);

// The functions are those that a person found in the source, by the paths that users have for them.
#[test]
fn what_is_derived_is_what_was_read_by_hand() {
    let crumbs = [
        "Options::max_cookies", "Options::max_per_domain", "Options::refuse_when_full", "Jar::with", "Jar::options", "Jar::receive", "Jar::header",
        "Jar::receive_in", "Jar::header_in", "Jar::cookies", "Jar::insert", "Jar::purge", "Jar::end_session", "Jar::clear", "Jar::load",
    ];
    let cases: [Reading; 3] = [
        ("shed", "0.3.73", 36, 26, &[], &["words32::Hasher", "words64::Hasher"], None),
        ("crumbs", "0.4.91", 93, 48, &crumbs, &["Jar"], Some("The crate almanac 0.3.54. Its proofs were checked together with these.")),
        ("hexbite", "0.6.42", 5, 3, &["encode", "decode", "decode_digits"], &[], None),
    ];
    for (name, version, functions, public, contracts, promises, relies) in cases {
        let d = Can::read(name).derived();
        assert_eq!((d.name.as_str(), d.version.as_str(), d.toolchain.as_str(), d.checked.as_str()), (name, version, "0.27.376", "2026-12-28"));
        // hexbite marks its functions and not the crate, so nothing holds the comparison that its error derives.
        let (all, not): (&str, &[&str]) = if name == "hexbite" { (BUT, &["That what `HexError` derives, such as a comparison, ends and never panics."]) } else { (TOTAL, &[]) };
        assert_eq!(d.proved, [all, MEMORY, NO_UNSAFE], "{name}");
        assert_eq!(d.not_proved, not, "{name}");
        assert!(d.held.unsettled.is_empty(), "{name}: {:?}", d.held.unsettled);
        assert_eq!(d.relies_on().as_deref(), relies);
        assert_eq!(d.checked_by(), "Proofs checked by the registry on 28 December 2026, with Rattle toolchain 0.27.376.");
        let own = |f: &&rack_source::HeldFunction| f.public && f.of_trait.is_none();
        assert_eq!((d.held.functions.len(), d.held.functions.iter().filter(own).count()), (functions, public), "{name}");
        assert_eq!(d.held.functions.iter().filter(|f| f.public && f.ensures).map(|f| f.name.as_str()).collect::<Vec<_>>(), contracts);
        assert_eq!(d.held.promises.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), promises);
    }
}

#[test]
fn a_statement_is_shown_that_names_each_contract_and_nothing_else() {
    for name in ["shed", "crumbs", "hexbite"] {
        let can = Can::read(name);
        can.derived().check(&Statement::parse(can.statement.as_bytes()).unwrap()).unwrap();
    }
}

#[test]
fn a_statement_of_another_archive_is_refused() {
    // The one that was written of the version before says nothing of this one, whatever it says.
    let old = "6782778cac68e88cbf154328e517c8c33a8481eda9a7149985b7120dc79dea4c";
    let e = Can::read("crumbs").refused("51edc5602a23fda8c75b7adba82f0337df1018cbf5a20490d5ff249660dfa4bb", old);
    assert!(e.contains(&format!("the statement is of the archive {old}, and that of crumbs@0.4.91 is 51edc560")), "{e}");
}

#[test]
fn a_statement_that_names_a_function_without_a_contract_is_refused() {
    let e = Can::read("crumbs").refused("\"Jar::cookies\"", "\"Jar::cookies\", \"Jar::save\"");
    assert!(e.contains("Jar::save (src/saved.rt:") && e.contains("has no contract on its result"), "{e}");
    let e = Can::read("crumbs").refused("\"Jar::cookies\"", "\"Jar::cookies\", \"Jar::eat\"");
    assert!(e.contains("names Jar::eat, and crumbs@0.4.91 has no public function of that path"), "{e}");
    // An inner function has a contract, and users cannot call it.
    let e = Can::read("hexbite").refused("[\"encode\"]", "[\"encode\", \"digit\"]");
    assert!(e.contains("names digit, and hexbite@0.6.42 has no public function"), "{e}");
}

#[test]
fn a_statement_that_leaves_out_a_contract_is_refused() {
    let e = Can::read("crumbs").refused("\"Jar::end_session\", ", "");
    assert!(e.contains("does not say what is proved of Jar::end_session (src/jar.rt:224)") && !e.contains("Jar::clear"), "{e}");
}

#[test]
fn a_source_that_does_not_settle_everything_has_no_statement() {
    let made = Can::read("hexbite").with("src/lib.rt", "/// Why text", "make_more!(u8);\n\n/// Why text");
    let e = made.refused("schema", "schema");
    assert!(e.contains("src/lib.rt:14: the macro `make_more!` is called, and what it writes is not known here"), "{e}");
    let allows = Can::read("shed").with("specs/Allows.antt", "Allowance, allocations", "Allowance, unrestricted as allocations");
    let e = allows.refused("schema", "schema");
    assert!(e.contains("specs/Allows.antt:6: expected a word of RattleDescriptions.Mode, by its own name"), "{e}");
}

#[test]
fn what_is_not_proved_is_said() {
    let d = |can: Can| {
        let d = can.derived();
        (d.proved, d.not_proved)
    };
    let (proved, not) = d(Can::read("shed").with("src/lib.rt", "/// The SHA-224 digest of `data`.", "#[partial]").with("src/words32.rt", "    /// Adds a byte", "    #[partial]\n    /// Adds a byte"));
    assert_eq!(proved, [BUT, MEMORY, NO_UNSAFE]);
    assert_eq!(not, ["That `sha224` ends and never panics.", "That 1 of the crate's inner functions ends and never panics."]);
    let (proved, not) = d(Can::read("crumbs").with("src/jar.rt", "impl Debug for Jar {", "impl Debug for Jar {\n    #[partial]"));
    assert_eq!((proved[0].as_str(), not), (BUT, vec!["That writing a value as text, by `Debug`, for `<Jar as Debug>::fmt`, ends and never panics.".to_string()]));
    let (_, not) = d(Can::read("shed").with("specs/Allows.antt", "(\"\", allocations)", "(\"words32\", allocations)"));
    assert_eq!(not, [NO_LIMIT]);
    let (proved, _) = d(Can::read("shed").with("src/lib.rt", "pub fn sha224(data: &[u8]) -> [u8; 28] {", "pub fn sha224(data: &[u8]) -> [u8; 28] requires { ⊤ } {\n    unsafe {}"));
    assert!(proved[0].contains("for every input that its contract allows") && proved[2] == "There is `unsafe` code, in `src/lib.rt`. It is proved as all the other code is.", "{proved:?}");
}

// Rattle lets a function do input and output only if it is unconfined, and lets only such a function call one. So a crate without a word of it does none,
// though it has no file that says so.
#[test]
fn a_crate_that_sets_no_limit_is_said_to_do_no_io_where_nothing_is_unconfined() {
    let without = |name: &str| {
        let mut can = Can::read(name);
        can.files.remove("specs/Allows.antt").unwrap();
        can
    };
    let of = |can: Can| {
        let d = can.derived();
        assert!(!d.proved.contains(&MEMORY.to_string()), "{:?}", d.proved);
        d.not_proved.last().unwrap().clone()
    };
    assert_eq!(of(without("shed")), NO_IO);
    // The word in a comment is none.
    let sha = "/// The SHA-224 digest of `data`.";
    assert_eq!(of(without("shed").with("src/lib.rt", sha, "/// It is not unconfined.")), NO_IO);
    for (from, to) in [(sha, "#[unconfined]"), (sha, "#[partial]\n#[unconfined]"), ("#![total]", "#![total]\n#![dialect(Rust)]"), (sha, "fn quiet() spec { λ run. limited_to (λ _ _. no_effects) this-clauses run } {}\n")] {
        assert_eq!(of(without("shed").with("src/lib.rt", from, to)), NO_LIMIT, "{to}");
    }
    // In a file of its own too.
    assert_eq!(of(without("shed").with("src/words32.rt", "    /// Adds a byte", "    #[unconfined]\n    /// Adds a byte")), NO_LIMIT);
    // What a type of crumbs derives may be a method of almanac's, and the source of that is not read here.
    assert_eq!(of(without("crumbs")), NO_LIMIT);
}

#[test]
fn a_function_that_never_panics_is_said_to_though_it_may_not_end() {
    let calm = |name: &str| Can::read(name).with("src/lib.rt", "#![total]", "#![never_panics]");
    let d = calm("shed").derived();
    assert_eq!(d.proved[0], "Under Rattle's assumptions, no function panics (stops the program with an error) or accesses an array out of bounds.");
    assert!(d.not_proved.iter().any(|s| s.starts_with("That `") && s.ends_with(" end.")), "{:?}", d.not_proved);
    assert!(d.not_proved.iter().all(|s| !s.contains("panic")), "{:?}", d.not_proved);
    // One with a mark of its own ends, and the others never panic.
    let d = calm("shed").with("src/lib.rt", "/// The SHA-224 digest of `data`.", "#[total]").derived();
    assert_eq!(d.proved[0], "Under Rattle's assumptions, every function but those named under Not proved gives a result for every input. None of them runs forever. No function at all panics (stops the program with an error) or accesses an array out of bounds.");
    // Where only some never panic, they are named.
    let d = Can::read("shed").with("src/lib.rt", "/// The SHA-224 digest of `data`.", "#[partial]\n#[never_panics]").with("src/words32.rt", "    /// Adds a byte", "    #[partial]\n    /// Adds a byte").derived();
    assert_eq!(d.proved[..2], [BUT, "Under Rattle's assumptions, `sha224` never panics (stops the program with an error)."]);
    assert_eq!(d.not_proved, ["That `sha224` ends.", "That 1 of the crate's inner functions ends and never panics."]);
    let d = Can::read("shed").with("src/lib.rt", "/// The SHA-224 digest of `data`.", "#[partial]\n#[never_panics]").with("src/lib.rt", "/// The SHA-256 digest of `data`.", "#[partial]\n#[never_panics]").with("src/words32.rt", "    /// Adds a byte", "    #[partial]\n    /// Adds a byte").derived();
    assert_eq!(d.proved[1], "Under Rattle's assumptions, `sha224` and `sha256` never panic (stop the program with an error).");
    // The crate's mark holds for what its types derive too.
    let d = Can::read("hexbite").with("src/lib.rt", "/// Why text", "#![never_panics]\n/// Why text").derived();
    assert_eq!(d.not_proved, ["That what `HexError` derives, such as a comparison, ends."]);
}

#[test]
fn where_no_function_is_proved_to_end_or_never_to_panic_only_arrays_are_spoken_of() {
    let d = Can::read("shed").with("src/lib.rt", "#![total]", "").derived();
    assert_eq!(d.proved[0], "Under Rattle's assumptions, no function accesses an array out of bounds.");
    assert!(d.not_proved.iter().any(|s| s.starts_with("That `") && s.ends_with(" end and never panic.")), "{:?}", d.not_proved);
}

#[test]
fn what_every_proof_rests_on_is_said_with_a_link_to_the_security_notes_of_rattle() {
    assert_eq!(
        TRUSTED,
        "The Rattle compiler, proof checker and standard library, and their model of the computer, are trusted: a mistake in one of them could let a false proof pass. [Rattle's security notes](https://github.com/anthropics/rattle#security-considerations) say more about this, and about the holes that are known. A program can still stop when it runs out of memory or stack."
    );
}

#[test]
fn several_types_derive_and_one_derives() {
    let d = Can::read("hexbite").with("src/lib.rt", "/// Why text", "#[derive(PartialEq)]\npub struct Other;\n\n/// Why text").derived();
    assert_eq!(d.not_proved, ["That what `Other` and `HexError` derive, such as a comparison, ends and never panics."]);
}

#[test]
fn an_archive_and_a_report_that_do_not_belong_together_are_refused() {
    let mut can = Can::read("shed");
    can.report.version = "0.3.74".into();
    let e = derive(&can.files, &can.report).unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains("the archive is of shed@0.3.73"), "{e}");
    // What it is built on is what the report's graph has, those of its own dependencies too.
    let mut can = Can::read("crumbs");
    can.report.graph[0].dependencies.insert("base".into(), "1.0.0".into());
    assert!(derive(&can.files, &can.report).unwrap_err().to_string().contains("has no base"));
    can.report.graph.push(LockedCan { name: "base".into(), version: "1.2.0".into(), archive_sha256: can.report.archive_sha256.clone(), dependencies: BTreeMap::new() });
    assert_eq!(can.derived().relies_on().unwrap(), "The crates almanac 0.3.54 and base 1.2.0. Their proofs were checked together with these.");
}

// Each program of a package is read as the crate that it is: its functions by the name of its crate, in the author's files, and its limits as its own.
#[test]
fn what_is_proved_of_several_programs_is_said_of_each() {
    let mut can = Can::read("crumbs");
    let manifest = Manifest::parse(can.files[rack_project::MANIFEST_FILE].as_bytes()).unwrap();
    can.report.graph.clear();
    let program = Manifest::new(&manifest.name, "bin", &manifest.version, &manifest.toolchain);
    let quiet = "from Prim.Native.String use String\nfrom RattleDescriptions.Mode use Allowance, no_more\nfrom std.List use List, [], ◌∷◌\n\nabbrev pub allowances {𝓁} : List (String × Allowance {𝓁})\nallowances = [ (\"\", no_more) ]\n";
    can.files = [
        (rack_project::MANIFEST_FILE, program.text().as_str()),
        ("src/bin/page-worker/main.rt", "#[total]\nfn main() {}\n\nfn odd() {\n    unsafe { }\n}\n"),
        ("src/bin/page-worker/specs/Allows.antt", quiet),
        ("src/bin/tiny.rt", "#[total]\nfn main() {}\n"),
    ]
    .map(|(path, text)| (path.to_string(), text.to_string()))
    .into();
    let d = can.derived();
    assert_eq!(d.held.functions.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["page_worker::main", "page_worker::odd", "tiny::main"]);
    assert_eq!(d.held.unsafe_code[0].file, "src/bin/page-worker/main.rt");
    let said = |all: &[String], words: &str| all.iter().any(|s| s.contains(words));
    assert!(said(&d.proved, "In the program `page-worker`: The functions do nothing but give their results"), "{:?}", d.proved);
    assert!(said(&d.not_proved, "In the program `tiny`: That the functions use no heap memory. They do no IO of their own.") && !said(&d.not_proved, "page-worker`: ") && !said(&d.not_proved, "cannot call them"), "{:?}", d.not_proved);
}

// A large crate's own proof results took 312,111,913 bytes. The bound is 512 MiB, and a report that names more is refused with the field.
#[test]
fn a_report_names_proof_results_of_up_to_512_mib() {
    let report = std::fs::read_to_string(format!("{DATA}hexbite.json")).unwrap();
    let of = |bytes: i64| {
        let large = report.replacen(r#""sizeBytes":5354712"#, &format!(r#""sizeBytes":{bytes}"#), 1);
        assert_ne!(large, report);
        ProofReport::parse(large.as_bytes())
    };
    for bytes in [312_111_913, 536_870_912] {
        assert_eq!(of(bytes).unwrap().results.unwrap().size_bytes, bytes);
    }
    let e = of(536_870_913).unwrap_err().to_string();
    assert!(e.contains("results.sizeBytes") && e.contains("536870912"), "{e}");
}
