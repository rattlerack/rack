//! A small table of licences, for rack and for the model.

use rack_licenses::{File, Standing, Table};
use rack_model::licences as formal;
use rack_schema::Expr;

pub fn table() -> Table {
    Table::read("V 0 0\nL MIT free mit\nL Apache-2.0 free apache\nL GPL-3.0-only asks gpl\nL LGPL-3.0-only asks lgpl,gpl\nL Twice free mit,mit\nU GPL-3.0 GPL-3.0-only,GPL-3.0-or-later\nW Old\nN BUSL-1.1\nX Classpath classpath\n")
}

fn list(l: &[String]) -> lungo::List<String> {
    l.iter().cloned().collect()
}

pub fn model_table(t: &Table) -> formal::Table {
    let standing = |s: &Standing| match s {
        Standing::Taken { texts, asks } => formal::Standing::Taken { texts: list(texts), asks: *asks },
        Standing::Unclear { choices } => formal::Standing::Unclear { choices: list(choices) },
        Standing::NotOpen => formal::Standing::NotOpen,
    };
    formal::Table {
        licences: t.licences.iter().map(|(id, s)| (id.clone(), standing(s))).collect(),
        exceptions: t.exceptions.iter().map(|(id, key)| (id.clone(), key.clone())).collect(),
    }
}

pub fn model_expr(e: &Expr) -> formal::Expr {
    match e {
        Expr::Term(x) => formal::Expr::Term { t: formal::Term { licence: x.licence.clone(), exception: x.exception.clone() } },
        Expr::Both(a, b) => formal::Expr::Both(model_expr(a).into(), model_expr(b).into()),
        Expr::Either(a, b) => formal::Expr::Either(model_expr(a).into(), model_expr(b).into()),
    }
}

pub fn model_file(f: &File) -> formal::File {
    formal::File { name: f.name.clone(), holds: list(&f.holds) }
}
