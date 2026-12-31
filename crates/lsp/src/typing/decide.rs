//! When what the toolchain's program says of a place is shown, which names are offered where one is being typed, what becomes of a
//! question that nobody waits for any more, and when the program is asked, started again or left alone. They follow the Lean model in
//! formal/RackFormal/Types.lean, case for case: [`shown`], [`usable`], [`offered`], [`whole`], [`turn`], [`step`] and [`put`] are its own of those names. tests/model checks the two against each other; a defect is fixed in the model first.

/// What is known of an answer of the program's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    /// It says something. It says nothing where it was not asked, has ended, or knows nothing of the place.
    pub says: bool,
    /// It is of the toolchain that rack.lock names, and was given the interfaces that a check prepared for this very lock.
    pub fits: bool,
    /// It answered about the text that the editor has, and no other file of the crate has changed since it was given.
    pub current: bool,
    /// The headers that the answer rests on are those of the text, and not from before an error.
    pub headers_now: bool,
    /// It read an item that has changed since those headers.
    pub doubt: bool,
}

/// What is known of a place when its hover or its definition is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// rack's own reader of names settles which item the name there means.
    pub settled: bool,
    pub heard: Heard,
    /// It names the item that rack's reader settled on, or names none.
    pub agrees: bool,
    /// The program was not asked yet: what holds the project now will end.
    pub coming: bool,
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
    /// It is said that the type is on its way.
    pub says_coming: bool,
}

/// Whether the program's answer may be used at all.
pub fn usable(h: Heard) -> bool {
    h.says && h.fits && h.current && (h.headers_now || !h.doubt)
}

/// What the names settle stands, and the program only adds the type. If it means another item, its type is that one's, and is
/// left out too. Where the program was not asked yet, that is said.
pub fn shown(f: Facts) -> Shown {
    let nothing = Shown { item: Item::None, ty: false, says_before: false, logs: false, says_coming: false };
    match (f.settled, usable(f.heard)) {
        (true, false) => Shown { item: Item::OfNames, says_coming: f.coming, ..nothing },
        (true, true) if f.agrees => Shown { item: Item::OfNames, ty: true, says_before: !f.heard.headers_now, ..nothing },
        (true, true) => Shown { item: Item::OfNames, logs: true, ..nothing },
        (false, false) => Shown { says_coming: f.coming, ..nothing },
        (false, true) => Shown { item: Item::OfProgram, ty: true, says_before: !f.heard.headers_now, ..nothing },
    }
}

/// What the program's list has of a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    Fits,
    /// It fits but for the `mut` that its variable lacks.
    LacksMut,
    NotListed,
}

/// A name that may be offered where one is being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    /// It is a macro's, which the program never lists.
    pub is_macro: bool,
    /// rack's own reader settles that the name is there, and can stand there.
    pub settled: bool,
    pub listed: Listed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    No,
    Yes,
    /// With the words that it needs a `mut`.
    NeedsMut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offered {
    pub offer: Offer,
    /// It is said that this is from before the error.
    pub says_before: bool,
}

/// Whether a name is offered. The program has tried each with the compiler's checker, so where its list may be used, that decides of
/// all but the macros. The rest is offered by what the source settles.
pub fn offered(h: Heard, c: Candidate) -> Offered {
    let by_source = Offered { offer: if c.settled { Offer::Yes } else { Offer::No }, says_before: false };
    if !usable(h) {
        return by_source;
    }
    match c.listed {
        Listed::Fits => Offered { offer: Offer::Yes, says_before: !h.headers_now },
        Listed::LacksMut => Offered { offer: Offer::NeedsMut, says_before: !h.headers_now },
        Listed::NotListed if c.is_macro => by_source,
        Listed::NotListed => Offered { offer: Offer::No, says_before: false },
    }
}

/// Whether the editor is told that the list is whole, so that it need not ask again as the name goes on. `programs` says that the
/// program's own is, and `cut` that rack left out what was too much.
pub fn whole(h: Heard, programs: bool, cut: bool) -> bool {
    usable(h) && programs && !cut
}

/// What the editor asked for, that waits for the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// What is at a place: a hover, or a go to definition.
    Place,
    List,
}

/// Whether the editor has its answer. The program answers in order, so a question that was let go keeps its place until its own
/// answer comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Waits,
    LetGo,
    Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comes {
    /// The program's answer, or that there will be none.
    Answer,
    /// The editor asks for another list in the same document.
    NewerList,
    Cancel,
}

/// What the editor is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Nothing,
    /// What there is to say, with the program's answer or without.
    Found,
    /// A list with nothing in it, that is not whole.
    EmptyList,
    Cancelled,
}

pub fn turn(asked: Asked, wait: Wait, comes: Comes) -> (Wait, Reply) {
    match (asked, wait, comes) {
        (_, Wait::Waits, Comes::Answer) => (Wait::Over, Reply::Found),
        (_, Wait::LetGo, Comes::Answer) => (Wait::Over, Reply::Nothing),
        (_, Wait::Waits, Comes::Cancel) => (Wait::LetGo, Reply::Cancelled),
        (Asked::List, Wait::Waits, Comes::NewerList) => (Wait::LetGo, Reply::EmptyList),
        (_, wait, _) => (wait, Reply::Nothing),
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

/// What is known when a question comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asking {
    /// Nothing says that the lock's toolchain has no such program.
    pub has: bool,
    pub life: Life,
    /// It runs, with the interfaces that were prepared for this very lock.
    pub runs: bool,
    /// A check of the project runs. It holds the project, which the program has to read before it can begin.
    pub checking: bool,
    /// Nothing says that no check has prepared those interfaces.
    pub prepared: bool,
    /// It once ended at a question about this very text of the file.
    pub ended_on_this: bool,
}

/// What becomes of a question that comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    Asked,
    /// It is not asked now, and will be when it comes again after the check.
    NotYet,
    No,
}

/// Whether a question is put to the program. Where the toolchain has none, no check brings one, so nothing is held back for it. It is not started while a check runs, for which it would wait: it would be late, and the text would
/// be taken to be at fault.
pub fn put(a: Asking) -> Put {
    if !a.has || a.life == Life::Off || a.ended_on_this {
        Put::No
    } else if a.runs {
        Put::Asked
    } else if a.checking {
        Put::NotYet
    } else if a.prepared {
        Put::Asked
    } else {
        Put::No
    }
}
