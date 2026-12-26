//! What a name leads to, as far as the source alone says. These follow the Lean model in formal/RackFormal/Names.lean, case for
//! case: [`nearer`], [`beside`] and [`Finds::told`] are its `nearer`, `beside` and `told`. tests/model checks the two against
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

impl<T> Finds<T> {
    /// The item that is shown.
    pub fn told(self) -> Option<T> {
        match self {
            Finds::Sure(a) | Finds::Maybe(a) => Some(a),
            Finds::Nothing | Finds::Unclear => None,
        }
    }

    /// The same of what is under a condition.
    pub(crate) fn if_there(self) -> Finds<T> {
        if let Finds::Sure(a) = self { Finds::Maybe(a) } else { self }
    }
}
