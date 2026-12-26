//! What the toolchain's own program, `bin/rattle-names`, knows of a Rattle file as it is being typed: the type of an expression, and
//! which method, field or variable a name means, and which can stand where one is being typed.
//!
//! [`program`] has one run for a crate, asks it and reads what it answers; [`confined`] is that run, in rack's sandbox. [`question`]
//! frames what is asked, and [`answer`] reads an answer. [`decide`] says when one is shown, and when the program is left alone, and
//! `join` what hover and go to definition then show, and `offer` what is offered where a name is typed.
//!
//! The program is not proved, and the text that it reads may be a stranger's. So it is given no file and no network, an answer is read as
//! a stranger's text, and no check, build or edit rests on one.

pub mod answer;
pub mod confined;
pub mod decide;
pub(crate) mod join;
pub(crate) mod offer;
pub mod program;
pub mod question;
