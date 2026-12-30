//! What becomes of each thing that an author's own BUILD.bazel says, once rack writes its own in its place. [`verdict`] follows the Lean
//! model in formal/RackFormal/BuildFile.lean, whose verdict it is; tests/model checks them against each other, and a defect is fixed in the
//! model first.

/// What becomes of a thing that is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// rack writes it, or a key of rack.toml has it.
    Taken,
    /// It must be written in rack.toml first.
    Key,
    /// It is lost, and the author has to name it with `--leave-out`.
    Named,
    /// rack cannot take such a crate.
    Refused,
    /// It is lost, and rack says so.
    Note,
    /// It is lost, and concerns nobody.
    Silent,
}

/// Whether rack may write its own file in place of the author's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict<'a> {
    /// It may, and tells of these.
    Go { notes: Vec<&'a str> },
    /// It may not.
    Refuse {
        /// What is said and not settled, in the file's order.
        unsettled: Vec<&'a str>,
        /// What was named with `--leave-out` and is not said, so that a misspelt name is never taken.
        unknown: Vec<&'a str>,
    },
}

/// What to do about a file that says `said`, each thing with its fate, where the author named `left_out` as what may be lost. Each name is
/// told once, however often it is said.
pub fn verdict<'a>(said: &'a [(String, Fate)], left_out: &'a [String]) -> Verdict<'a> {
    let named = |which: &dyn Fn(&str, Fate) -> bool| once(said.iter().filter(|(name, fate)| which(name, *fate)).map(|(name, _)| name.as_str()));
    let unsettled = named(&|name, fate| match fate {
        Fate::Key | Fate::Refused => true,
        Fate::Named => !left_out.iter().any(|n| n == name),
        Fate::Taken | Fate::Note | Fate::Silent => false,
    });
    let unknown = once(left_out.iter().filter(|n| !said.iter().any(|(name, _)| name == *n)).map(String::as_str));
    if unsettled.is_empty() && unknown.is_empty() {
        Verdict::Go { notes: named(&|_, fate| fate == Fate::Note) }
    } else {
        Verdict::Refuse { unsettled, unknown }
    }
}

/// Each once, where it first stands.
fn once<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = Vec::new();
    for name in names {
        if !seen.contains(&name) {
            seen.push(name);
        }
    }
    seen
}
