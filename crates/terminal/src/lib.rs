//! How a rack command speaks to a person (specification section 8.1): its progress as a live view
//! or as lines, the questions it asks, its colours and marks, and what Ctrl-C does.

mod ask;
mod block;
mod decide;
mod keys;
mod lines;
mod live;
mod raw;
mod style;

pub use ask::{Asker, Choice};
pub use block::{give_back, in_background, suspend};

pub use decide::{
    Act, Asked, ColorChoice, Conflict, Form, LINE_EVERY, Outcome, Phase, Place, ProgressChoice, RECORD_EVERY, Settled, Stream, Ways, can_ask, can_draw, colour, form, interrupt, outcome, settle,
    worth_telling,
};
pub use lines::{Clock, Lines, Out, Warnings, count_text};
pub use live::Live;
pub use raw::{hand_on, rows_and_columns, typed};
pub use style::{Paint, Style, time_text, utf8_locale};
