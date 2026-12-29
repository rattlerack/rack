//! rack's decisions about a can's licence (`rack_licenses`) against the Lean model they follow
//! (`formal/RackFormal/Licences.lean`), run through the Rust package lungo generates from it: on 20,000 random
//! expressions, each with random licence files, drawn from a random source of fixed seed.

use std::collections::BTreeSet;

use rack_licenses::{Fault, File, Refusal, fault};
use rack_model::licences as formal;
use rack_schema::{Expr, Term};

mod go_rand;
use go_rand::Pcg;
mod licence;
use licence::{model_expr, model_file, model_table, table};

fn expr(r: &mut Pcg, depth: usize) -> Expr {
    const IDS: [&str; 12] = ["MIT", "MIT", "MIT", "Apache-2.0", "Apache-2.0", "GPL-3.0-only", "GPL-3.0-only", "LGPL-3.0-only", "Twice", "GPL-3.0", "BUSL-1.1", "Nobody-1.0"];
    match if depth == 0 { 0 } else { r.int_n(4) } {
        0 | 1 => {
            let exception = match r.int_n(8) {
                0 => Some("Classpath".to_string()),
                1 => Some("Nothing".to_string()),
                _ => None,
            };
            Expr::Term(Term { licence: IDS[r.int_n(IDS.len())].into(), exception })
        }
        2 => Expr::Both(expr(r, depth - 1).into(), expr(r, depth - 1).into()),
        _ => Expr::Either(expr(r, depth - 1).into(), expr(r, depth - 1).into()),
    }
}

#[test]
fn licences_agree_with_model() {
    const TEXTS: [&str; 6] = ["mit", "apache", "gpl", "lgpl", "classpath", "other"];
    let t = table();
    let mut r = Pcg::new(29, 12);
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let list = |l: &[String]| l.iter().cloned().collect::<lungo::List<_>>();
    for _ in 0..20_000 {
        let e = expr(&mut r, 3);
        let refused = t.refuse(&e);
        seen.insert(match &refused {
            None => "taken",
            Some(Refusal::UnknownLicence(_)) => "unknown licence",
            Some(Refusal::UnclearLicence(..)) => "unclear",
            Some(Refusal::NotOpen(_)) => "not open",
            Some(Refusal::UnknownException(_)) => "unknown exception",
        });
        let want = refused.map(|why| match why {
            Refusal::UnknownLicence(id) => formal::Refusal::UnknownLicence { id },
            Refusal::UnclearLicence(id, choices) => formal::Refusal::UnclearLicence { id, choices: list(&choices) },
            Refusal::NotOpen(id) => formal::Refusal::NotOpen { id },
            Refusal::UnknownException(id) => formal::Refusal::UnknownException { id },
        });
        assert_eq!(formal::refuse(model_table(&t), model_expr(&e)), want, "{e}");

        // Mostly the texts that the expression needs, so that a can without fault is met often.
        let needed = t.texts(&e);
        let mut files = Vec::new();
        for name in ["LICENSE", "COPYING"].iter().take(1 + r.int_n(2)) {
            let mut holds: Vec<String> = needed.iter().filter(|_| r.int_n(5) > 0).cloned().collect();
            if r.int_n(8) == 0 {
                holds.push(TEXTS[r.int_n(6)].into());
            }
            files.push(File { name: name.to_string(), holds });
        }
        let wrong = fault(&t, &e, &files);
        seen.insert(match &wrong {
            None => "whole",
            Some(Fault::NotInLicense(_)) => "not in LICENSE",
            Some(Fault::OtherText(_)) => "other text",
            Some(Fault::Missing(_)) => "missing",
        });
        let want = wrong.map(|why| match why {
            Fault::NotInLicense(file) => formal::Fault::NotInLicense { file },
            Fault::OtherText(file) => formal::Fault::OtherText { file },
            Fault::Missing(texts) => formal::Fault::Missing { texts: list(&texts) },
        });
        assert_eq!(formal::fault(model_table(&t), model_expr(&e), files.iter().map(model_file).collect()), want, "{e}, {files:?}");

        let there: Vec<String> = files.iter().flat_map(|f| f.holds.clone()).collect();
        let offers = t.offers(&there, &e);
        if !offers.is_empty() {
            seen.insert("offers");
        }
        assert_eq!(formal::offers(model_table(&t), list(&there), model_expr(&e)), offers.iter().map(model_expr).collect::<lungo::List<_>>(), "{e}, {there:?}");
        let asks = t.asks(&e);
        seen.insert(if asks.is_nothing() { "asks nothing" } else { "asks" });
        assert_eq!(formal::asks(model_table(&t), model_expr(&e)), formal::Asks { asking: list(&asks.asking), unknown: list(&asks.unknown) }, "{e}");
    }
    assert_eq!(seen.len(), 12, "not every answer was met: {seen:?}");
}
