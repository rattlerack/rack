//! A crate whose functions the compiler keeps apart, so that a trace of the program can show each.

use std::collections::BTreeMap;

use crate::items::{Source, Unread, declared};

/// What keeps a function apart. It goes before the function on its own line, so that every line keeps its number.
const MARK: &str = "#[inline(never)] ";

/// A crate's files with its functions marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apart {
    /// Every file, by its path from the crate's folder.
    pub files: BTreeMap<String, String>,
    /// How many functions were marked.
    pub marked: usize,
    /// How many calls of macros stand where items do. Each may write functions, which are not marked.
    pub calls: usize,
}

/// Marks each function of a crate that has a body and says nothing of inlining itself. One inside another's body is not marked.
pub fn keep_apart(source: Source) -> Result<Apart, Unread> {
    let c = declared(source, false)?;
    let mut files = source.files.clone();
    let mut places = c.apart;
    // From the last on, so that each place is still where it was read. A file may be two modules'.
    places.sort_unstable();
    places.dedup();
    for (file, at) in places.iter().rev() {
        files.get_mut(file).expect("a file that was read is one of the crate's").insert_str(*at, MARK);
    }
    let calls = c.modules.iter().map(|m| m.module.calls.len()).sum();
    Ok(Apart { files, marked: places.len(), calls })
}
