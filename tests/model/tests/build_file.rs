//! What rack writes into a crate's build file and what it says of an author's own (`rack_project::ask` and `rack_project::verdict`), against
//! the Lean model that they follow (`formal/RackFormal/BuildFile.lean`), run through the Rust package lungo generates from it.

use std::convert::Infallible;

use lungo::{LeanClosure, List};
use rack_model::build_file as formal;
use rack_project::ask::Answer;
use rack_project::{Asked, Fate, Verdict, ask, verdict};
use rack_schema::{LIBRARIES, Libraries};

mod go_rand;
use go_rand::Pcg;

/// The names of a set, as the model has them.
fn names(l: Libraries) -> List<String> {
    l.iter().map(|l| l.name.to_string()).collect()
}

/// The set of the model's names. Each stands there once.
fn set(names: &List<String>) -> Libraries {
    let set: Libraries = names.0.iter().map(|n| Libraries::named(n).expect("the model gives a library that the toolchain has not")).collect();
    assert_eq!(set.iter().count(), names.0.len(), "{names:?} has one twice");
    set
}

/// Those of the toolchain's libraries whose bit is set.
fn some(of: &[Libraries], bits: usize) -> Libraries {
    of.iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1).map(|(_, l)| *l).collect()
}

/// A compiler. It misses what the source names, and tells of some of it at a time. A wild one says anything of a set, the same each time
/// that it is asked.
#[derive(Debug, Clone, Copy)]
struct Compiler {
    needs: [Libraries; 2],
    /// Those of which it tells first, and of the rest only once it has them.
    first: Libraries,
    /// Where these are given it fails, as a crate does whose own module has the name.
    clashes: Libraries,
    /// The source has another fault, of itself or of its tests.
    faulty: [bool; 2],
    wild: Option<u64>,
}

impl Compiler {
    fn say(&self, all: &[Libraries], given: Libraries, tests: bool) -> Answer {
        if let Some(seed) = self.wild {
            let at = all.iter().enumerate().filter(|(_, l)| !given.both(**l).is_empty()).map(|(i, _)| 1 << i).sum::<u64>();
            let mut r = Pcg::new(seed, at << 1 | u64::from(tests));
            return match r.int_n(8) {
                0 => Answer::Compiles,
                1 => Answer::Fails,
                _ => Answer::Asks(some(all, r.int_n(256) & r.int_n(256))),
            };
        }
        let missing = if tests { self.needs[0].and(self.needs[1]) } else { self.needs[0] }.without(given);
        match missing.both(self.first) {
            _ if !given.both(self.clashes).is_empty() => Answer::Fails,
            now if !now.is_empty() => Answer::Asks(now),
            _ if !missing.is_empty() => Answer::Asks(missing),
            _ if self.faulty[0] || tests && self.faulty[1] => Answer::Fails,
            _ => Answer::Compiles,
        }
    }
}

fn model_answer(a: Answer) -> formal::Answer {
    match a {
        Answer::Compiles => formal::Answer::Compiles,
        Answer::Asks(missing) => formal::Answer::Asks { missing: names(missing) },
        Answer::Fails => formal::Answer::Fails,
    }
}

/// `ask` on random compilers: the same is given, after the same runs in the same order.
#[test]
fn ask_model_agrees() {
    let all: Vec<Libraries> = LIBRARIES.iter().filter_map(|l| Libraries::named(l.name)).collect();
    assert_eq!(all.len(), 8, "the wild compiler's numbers are for eight libraries");
    let toolchain: List<String> = all.iter().flat_map(|l| l.iter().map(|l| l.name.to_string())).collect();
    let mut r = Pcg::new(47, 11);
    let (mut dropped, mut tests_own, mut stuck, mut unsettled_tests, mut longest) = (0, 0, 0, 0, 0);
    for run in 0..20_000 {
        let few = |r: &mut Pcg| some(&all, r.int_n(256) & r.int_n(256));
        let compiler = Compiler {
            needs: [few(&mut r), few(&mut r)],
            first: few(&mut r),
            clashes: if r.int_n(6) == 0 { few(&mut r) } else { Libraries::default() },
            faulty: [r.int_n(6) == 0, r.int_n(6) == 0],
            wild: (r.int_n(2) == 0).then(|| r.uint64()),
        };
        let (had, may_drop) = ((few(&mut r), few(&mut r)), r.int_n(3) != 0);

        let mut runs = Vec::new();
        let Ok(got) = ask(had, may_drop, &mut |given, tests| -> Result<Answer, Infallible> {
            assert!(runs.len() < 100, "run {run}: it does not end: {compiler:?}");
            runs.push((given, tests));
            Ok(compiler.say(&all, given, tests))
        });

        let of = all.clone();
        let say = LeanClosure::<fn(List<String>, bool) -> formal::Answer>::from_fn(move |given, tests| model_answer(compiler.say(&of, set(&given), tests)));
        let model = formal::ask(toolchain.clone(), (names(had.0), names(had.1)), may_drop, say);
        let want = Asked { own: set(&model.own), tests: set(&model.tests), compiles: model.compiles };
        let ran: Vec<_> = model.runs.0.iter().map(|r| (set(&r.libs), r.tests)).collect();
        assert_eq!((got, &runs), (want, &ran), "run {run}: {compiler:?} with {had:?}, may drop: {may_drop}");

        dropped += usize::from(got.compiles && may_drop && !had.0.and(had.1).without(got.own.and(got.tests)).is_empty());
        tests_own += usize::from(got.compiles && !got.tests.is_empty());
        stuck += usize::from(!runs.iter().any(|r| r.1));
        unsettled_tests += usize::from(!got.compiles && runs.iter().any(|r| r.1));
        longest = longest.max(runs.len());
    }
    let seen = [dropped, tests_own, stuck, unsettled_tests];
    assert!(seen.iter().all(|n| *n > 1_000) && longest > 5, "{seen:?} and {longest} runs at most: the cases do not exercise it");
}

const FATES: [Fate; 6] = [Fate::Taken, Fate::Key, Fate::Named, Fate::Refused, Fate::Note, Fate::Silent];

fn model_fate(f: Fate) -> formal::Fate {
    match f {
        Fate::Taken => formal::Fate::Taken,
        Fate::Key => formal::Fate::Key,
        Fate::Named => formal::Fate::Named,
        Fate::Refused => formal::Fate::Refused,
        Fate::Note => formal::Fate::Note,
        Fate::Silent => formal::Fate::Silent,
    }
}

/// `verdict` on random lists, in which a thing may be said more than once, with one fate or with several, and on random names.
#[test]
fn verdict_model_agrees() {
    const NAMES: [&str; 6] = ["processor", "crate_features", "logic", "size", "deps", "lto"];
    let mut r = Pcg::new(53, 13);
    let (mut gone_on, mut told, mut unsettled_seen, mut unknown_seen) = (0, 0, 0, 0);
    for run in 0..20_000 {
        // Half of the lists have nothing that no name settles.
        let fates: &[Fate] = if r.int_n(2) == 0 { &FATES } else { &[Fate::Taken, Fate::Named, Fate::Note, Fate::Silent] };
        let said: Vec<(String, Fate)> = (0..r.int_n(7)).map(|_| (r.pick(&NAMES).to_string(), r.pick(fates))).collect();
        let mut left_out: Vec<String> = said.iter().filter(|(_, f)| *f == Fate::Named).map(|(n, _)| n.clone()).filter(|_| r.int_n(4) != 0).collect();
        left_out.extend((0..r.int_n(3).saturating_sub(1)).map(|_| r.pick(&NAMES).to_string()));
        r.shuffle(&mut left_out);

        let model = said.iter().map(|(name, fate)| formal::Said { name: name.clone(), fate: model_fate(*fate) }).collect::<List<_>>();
        let want = formal::verdict(model, left_out.iter().cloned().collect());
        let got = verdict(&said, &left_out);
        let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let same = match (&got, &want) {
            (Verdict::Go { notes }, formal::Verdict::Go { notes: want }) => own(notes) == want.0,
            (Verdict::Refuse { unsettled, unknown }, formal::Verdict::Refuse { unsettled: open, unknown: not_said }) => own(unsettled) == open.0 && own(unknown) == not_said.0,
            _ => false,
        };
        assert!(same, "run {run}: {got:?}, the model {want:?}, of {said:?} without {left_out:?}");
        match got {
            Verdict::Go { notes } => (gone_on, told) = (gone_on + 1, told + usize::from(!notes.is_empty())),
            Verdict::Refuse { unsettled, unknown } => {
                unsettled_seen += usize::from(!unsettled.is_empty());
                unknown_seen += usize::from(!unknown.is_empty());
            }
        }
    }
    let seen = [gone_on, told, unsettled_seen, unknown_seen];
    assert!(seen.iter().all(|n| *n > 1_000), "{seen:?}: the cases do not exercise it");
}
