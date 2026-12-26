//! What a name leads to, as far as the source alone says. These follow the Lean model in formal/RackFormal/Names.lean, case for
//! case: [`nearer`], [`beside`], [`imported`], [`brought`], [`either_there`], [`Finds::if_there`], [`Finds::told`] and [`Finds::there`] are its own of those names. tests/model checks the two against
//! each other; a defect is fixed in the model first.

/// What is known of the item that a place has for a name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Finds<T> {
    /// It has none.
    Nothing,
    /// It has this one.
    Sure(T),
    /// It has this one or none: the item is under a condition.
    Maybe(T),
    /// It may have any: a macro, a local or a part that does not read may declare the name, or several items do.
    Unclear,
}

/// Two finds of one item, or of two.
fn either<T: Eq>(certain: bool, a: T, b: T) -> Finds<T> {
    match a == b {
        true if certain => Finds::Sure(a),
        true => Finds::Maybe(a),
        false => Finds::Unclear,
    }
}

/// What a place and all the places beyond it have together: the compiler takes the nearest.
pub fn nearer<T: Eq>(near: Finds<T>, far: Finds<T>) -> Finds<T> {
    match (near, far) {
        (Finds::Nothing, f) => f,
        (Finds::Sure(a), _) => Finds::Sure(a),
        (Finds::Maybe(a), Finds::Nothing) => Finds::Maybe(a),
        (Finds::Maybe(a), Finds::Sure(b)) => either(true, a, b),
        (Finds::Maybe(a), Finds::Maybe(b)) => either(false, a, b),
        (Finds::Maybe(_), Finds::Unclear) | (Finds::Unclear, _) => Finds::Unclear,
    }
}

/// What two places have together of which neither comes before the other, such as two `use …::*` of one module: the compiler
/// refuses a name that has two items.
pub fn beside<T: Eq>(one: Finds<T>, other: Finds<T>) -> Finds<T> {
    match (one, other) {
        (Finds::Nothing, f) | (f, Finds::Nothing) => f,
        (Finds::Sure(a), Finds::Sure(b) | Finds::Maybe(b)) | (Finds::Maybe(a), Finds::Sure(b)) => either(true, a, b),
        (Finds::Maybe(a), Finds::Maybe(b)) => either(false, a, b),
        (Finds::Unclear, _) | (_, Finds::Unclear) => Finds::Unclear,
    }
}

/// What an import brings for its name, whose path leads to `f` among the names of one kind. `elsewhere` says that it leads to an
/// item of another kind, and `waits` that the path came back to a question which is still open. An import brings something, so one
/// that leads nowhere, as into a crate whose source is not there, may bring any item.
pub fn imported<T>(f: Finds<T>, elsewhere: bool, waits: bool) -> Finds<T> {
    match f {
        Finds::Nothing if elsewhere || waits => Finds::Nothing,
        Finds::Nothing => Finds::Unclear,
        f => f,
    }
}

/// What a `use …::*` brings for a name. `source` is where its path leads, and `inside` what that place has for the name. One whose
/// path leads nowhere may bring any item, unless that `waits`.
pub fn brought<S, T>(source: &Finds<S>, waits: bool, inside: Finds<T>) -> Finds<T> {
    match source {
        Finds::Nothing if waits => Finds::Nothing,
        Finds::Nothing | Finds::Unclear => Finds::Unclear,
        Finds::Sure(_) => inside,
        Finds::Maybe(_) => inside.if_there(),
    }
}

/// Whether a place has something for a name, whichever item that is: enough to offer the name. The library has two macros of some
/// names, and which one a crate sees does not change that it sees one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum There {
    No,
    Perhaps,
    Surely,
}

/// The same of two places together, where the name of one hides the other's.
pub fn either_there(near: There, far: There) -> There {
    match (near, far) {
        (There::Surely, _) | (_, There::Surely) => There::Surely,
        (There::No, There::No) => There::No,
        _ => There::Perhaps,
    }
}

impl<T> Finds<T> {
    /// What is known of whether something is there, by what is known of the item.
    pub fn there(&self) -> There {
        match self {
            Finds::Nothing => There::No,
            Finds::Sure(_) => There::Surely,
            Finds::Maybe(_) | Finds::Unclear => There::Perhaps,
        }
    }

    /// The item that is shown.
    pub fn told(self) -> Option<T> {
        match self {
            Finds::Sure(a) | Finds::Maybe(a) => Some(a),
            Finds::Nothing | Finds::Unclear => None,
        }
    }

    /// The same of what is under a condition.
    pub fn if_there(self) -> Finds<T> {
        if let Finds::Sure(a) = self { Finds::Maybe(a) } else { self }
    }
}
