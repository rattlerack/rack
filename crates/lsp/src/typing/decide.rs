//! When what the toolchain's program says of a place is shown, and when it is asked, started again or left alone. They follow the
//! Lean model in formal/RackFormal/Types.lean, case for case: [`shown`], [`usable`], [`step`] and [`asks`] are its own of those
//! names. tests/model checks the two against each other; a defect is fixed in the model first.

/// What is known of a place when its hover or its definition is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// rack's own reader of names settles which item the name there means.
    pub settled: bool,
    /// The program answered with a type, and perhaps an item. It says nothing where it was not asked, has ended, or knows nothing.
    pub says: bool,
    /// It is of the toolchain that rack.lock names, and was given the interfaces that a check prepared for this very lock.
    pub fits: bool,
    /// It answered about the text that the editor has, and no other file of the crate has changed since it was given.
    pub current: bool,
    /// The headers that the answer rests on are those of the text, and not from before an error.
    pub headers_now: bool,
    /// It read an item that has changed since those headers.
    pub doubt: bool,
    /// It names the item that rack's reader settled on, or names none.
    pub agrees: bool,
}

/// Whose word it is that the name means the item shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    None,
    OfNames,
    OfProgram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub item: Item,
    /// The program's type is shown.
    pub ty: bool,
    /// It is said that this is from before the error.
    pub says_before: bool,
    /// The log gets a line: the two name different items.
    pub logs: bool,
}

/// Whether the program's answer may be used at all.
pub fn usable(f: Facts) -> bool {
    f.says && f.fits && f.current && (f.headers_now || !f.doubt)
}

/// What the names settle stands, and the program only adds the type. If it means another item, its type is that one's, and is
/// left out too.
pub fn shown(f: Facts) -> Shown {
    let nothing = Shown { item: Item::None, ty: false, says_before: false, logs: false };
    match (f.settled, usable(f)) {
        (true, false) => Shown { item: Item::OfNames, ..nothing },
        (true, true) if f.agrees => Shown { item: Item::OfNames, ty: true, says_before: !f.headers_now, ..nothing },
        (true, true) => Shown { item: Item::OfNames, logs: true, ..nothing },
        (false, false) => nothing,
        (false, true) => Shown { item: Item::OfProgram, ty: true, says_before: !f.headers_now, ..nothing },
    }
}

/// The program for one crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Life {
    /// It runs, or is started at the next question.
    #[default]
    On,
    /// It ended too often, and is left alone until a file is saved.
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// It ended by itself, or was ended for its time or its memory. `lately` counts the ends of the last minute, this one among them.
    Ended { lately: usize },
    Saved,
}

/// How many ends in a minute are too many.
pub const TOO_MANY: usize = 3;

/// The program's life after an event, and whether the log says why hover shows less from now on.
pub fn step(life: Life, event: Event) -> (Life, bool) {
    match (life, event) {
        (Life::On, Event::Ended { lately }) if lately < TOO_MANY => (Life::On, false),
        (Life::On, Event::Ended { .. }) => (Life::Off, true),
        (Life::Off, Event::Ended { .. }) => (Life::Off, false),
        (_, Event::Saved) => (Life::On, false),
    }
}

/// Whether a question is put to the program. `ended_on_this` says that it once ended at a question about this very text of the file.
pub fn asks(life: Life, fits: bool, ended_on_this: bool) -> bool {
    life == Life::On && fits && !ended_on_this
}
