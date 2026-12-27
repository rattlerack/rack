//! What a program's verdict says that it does not cover. On macOS the compiler writes it beside each program that
//! it proves, as NAME.verdict.reach.json; on Linux there is no such file, since there a verdict covers the whole program.

use std::path::Path;

use rack_failure::{Code, Error, Result};
use serde::Deserialize;

/// The form of the file that this rack reads.
const FORMAT: u32 = 1;

/// How far a program's verdict reaches, in the compiler's own words. A field that rack does not know is
/// passed over: what a person has to know stands in the notes, and another form has another number.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Reach {
    format: u32,
    /// The target the program was proved for, as the compiler names it.
    pub target: String,
    /// Whether the program can start a thread.
    pub starts_threads: bool,
    /// Sentences that hold for every program of the target.
    pub notes: Vec<String>,
    /// Sentences on the threads of a program that can start one; the file of any other program has no such list.
    thread_notes: Option<Vec<String>>,
}

impl Reach {
    /// The file of the program `name`, beside it.
    pub(crate) fn file_name(name: &str) -> String {
        format!("{name}.verdict.reach.json")
    }

    /// Reads the file of the program `name`. One that is missing, or does not say what it has to, is an error: a
    /// build that kept quiet of it would claim more than was proved.
    pub(crate) fn read(name: &str, file: &Path) -> Result<Reach> {
        let data = std::fs::read(file).map_err(|e| Reach::bad(name, format!("cannot be read: {e}")))?;
        Reach::parse(name, &data)
    }

    fn bad(name: &str, why: String) -> Error {
        Error::new(Code::BuildFailed, format!("{name} was proved, and rack cannot tell what its verdict does not cover on macOS: {} {why}", Reach::file_name(name))).with("program", name)
    }

    /// [`Reach::read`], of what the file holds.
    pub(crate) fn parse(name: &str, data: &[u8]) -> Result<Reach> {
        let bad = |why: String| Reach::bad(name, why);
        let reach: Reach = serde_json::from_slice(data).map_err(|e| bad(format!("does not parse: {e}")))?;
        if reach.format != FORMAT {
            return Err(bad(format!("has the form {}, and this rack reads {FORMAT}: the project's toolchain is newer than rack", reach.format)));
        }
        if reach.notes.is_empty() || reach.all_notes().any(|n| n.trim().is_empty() || n.contains(char::is_control)) {
            return Err(bad("has no note, or one that is no sentence".into()));
        }
        if reach.starts_threads && reach.thread_notes().is_empty() {
            return Err(bad("says that the program can start threads, and nothing of what holds for them".into()));
        }
        if !reach.starts_threads && reach.thread_notes.is_some() {
            return Err(bad("says that the program can start no thread, and has notes on its threads".into()));
        }
        Ok(reach)
    }

    /// What the compiler says of the program's threads.
    pub fn thread_notes(&self) -> &[String] {
        self.thread_notes.as_deref().unwrap_or_default()
    }

    /// Everything the compiler says: of every program, and then of this one's threads.
    pub(crate) fn all_notes(&self) -> impl Iterator<Item = &String> {
        self.notes.iter().chain(self.thread_notes())
    }
}
