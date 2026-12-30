//! What rattle-names is asked, as names/src/input.rs of rattle-toolchain reads it: a line with a word and numbers, and then the names and
//! texts that it is about, each as many bytes as its number says. So no name, whatever it holds, ends a line or begins a question.

use std::io::{self, Write};

/// The longest name, the largest file and the largest crate that the program takes.
pub const MAX_NAME: usize = 4096;
pub const MAX_FILE: usize = 4 << 20;
pub const MAX_CRATE: usize = 64 << 20;

/// Where the files that a build script wrote are, to the compiler. No file of a crate has such a path.
pub const OUT_DIR: &str = "/OUT_DIR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question<'a> {
    /// The commit of the Rattle fork that the toolchain was made from. It is the first, and answered.
    Hello(&'a str),
    /// What the crate is called, and its root's path from the crate's folder.
    Crate { name: &'a str, root: &'a str },
    /// A dependency's, in the order that the compiler is given them.
    Interface { name: &'a str, contents: &'a [u8] },
    /// What a build script said of the crate's conditions, as the compiler takes it.
    Option { word: &'a str, value: &'a str },
    /// A file, as it is from now on. One that the build script wrote is in the folder [`OUT_DIR`].
    File { path: &'a str, text: &'a str },
    /// A file that is gone.
    Drop(&'a str),
    /// What is at this byte of a file. `number` comes back with the answer, and so does `version`.
    At { path: &'a str, number: u64, version: i64, offset: usize },
    /// What can stand at this byte of a file, as far as so many milliseconds tell. A newer one ends it.
    List { path: &'a str, number: u64, version: i64, offset: usize, within: u64 },
}

impl Question<'_> {
    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let too_long = |what: &str, n: usize| Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{what} of {n} bytes is longer than rattle-names takes")));
        let names: &[&str] = match self {
            Question::Hello(a) | Question::Drop(a) => &[a],
            Question::Crate { name, root } => &[name, root],
            Question::Interface { name, .. } => &[name],
            Question::Option { word, value } => &[word, value],
            Question::File { path, .. } | Question::At { path, .. } | Question::List { path, .. } => &[path],
        };
        if let Some(long) = names.iter().find(|n| n.len() > MAX_NAME) {
            return too_long("a name", long.len());
        }
        match self {
            Question::Hello(commit) => write!(w, "hello {}\n{commit}", commit.len()),
            Question::Crate { name, root } => write!(w, "crate {} {}\n{name}{root}", name.len(), root.len()),
            Question::Interface { name, contents } => {
                write!(w, "interface {} {}\n{name}", name.len(), contents.len())?;
                w.write_all(contents)
            }
            Question::Option { word, value } => write!(w, "option {} {}\n{word}{value}", word.len(), value.len()),
            Question::File { text, .. } if text.len() > MAX_FILE => too_long("a file", text.len()),
            Question::File { path, text } => write!(w, "file {} {}\n{path}{text}", path.len(), text.len()),
            Question::Drop(path) => write!(w, "drop {}\n{path}", path.len()),
            Question::At { path, number, version, offset } => write!(w, "at {} {number} {version} {offset}\n{path}", path.len()),
            Question::List { path, number, version, offset, within } => write!(w, "list {} {number} {version} {offset} {within}\n{path}", path.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(q: Question) -> Vec<u8> {
        let mut out = Vec::new();
        q.write(&mut out).unwrap();
        out
    }

    /// Reads questions as the program does, by their numbers alone.
    fn read(mut from: &[u8]) -> Vec<(String, Vec<String>)> {
        let mut out = Vec::new();
        while !from.is_empty() {
            let end = from.iter().position(|b| *b == b'\n').unwrap();
            let line = std::str::from_utf8(&from[..end]).unwrap();
            from = &from[end + 1..];
            let mut words = line.split(' ');
            let word = words.next().unwrap();
            let numbers: Vec<i64> = words.map(|w| w.parse().unwrap()).collect();
            let lengths = match word {
                "crate" | "interface" | "option" | "file" => &numbers[..2],
                _ => &numbers[..1],
            };
            let texts = lengths.iter().map(|n| {
                let (text, rest) = from.split_at(*n as usize);
                from = rest;
                String::from_utf8(text.to_vec()).unwrap()
            });
            out.push((word.to_string(), texts.collect()));
        }
        out
    }

    #[test]
    fn no_name_or_text_is_a_question_of_its_own() {
        let evil = "a\tb\nat 1 1 1 1\nx\r\n\"\u{1b}[31m «";
        let all = [
            Question::Hello("c0"),
            Question::Crate { name: evil, root: evil },
            Question::Interface { name: evil, contents: evil.as_bytes() },
            Question::File { path: evil, text: evil },
            Question::Drop(evil),
            Question::At { path: evil, number: 7, version: -1, offset: 3 },
            Question::List { path: evil, number: 8, version: -1, offset: 3, within: 60 },
            Question::Option { word: evil, value: evil },
        ];
        let stream: Vec<u8> = all.iter().flat_map(|q| written(*q)).collect();
        let e = || evil.to_string();
        let want = [("hello", vec!["c0".into()]), ("crate", vec![e(), e()]), ("interface", vec![e(), e()]), ("file", vec![e(), e()]), ("drop", vec![e()]), ("at", vec![e()]), ("list", vec![e()]), ("option", vec![e(), e()])];
        assert_eq!(read(&stream), want.map(|(w, t)| (w.to_string(), t)));
        assert!(written(all[5]).starts_with(format!("at {} 7 -1 3\n", evil.len()).as_bytes()));
        assert!(written(all[6]).starts_with(format!("list {} 8 -1 3 60\n", evil.len()).as_bytes()));
    }

    #[test]
    fn what_is_too_long_is_not_sent() {
        let (name, text) = ("x".repeat(MAX_NAME + 1), "x".repeat(MAX_FILE + 1));
        for q in [Question::Drop(&name), Question::File { path: "a", text: &text }, Question::At { path: &name, number: 1, version: 1, offset: 1 }, Question::List { path: &name, number: 1, version: 1, offset: 1, within: 1 }] {
            let mut out = Vec::new();
            assert!(q.write(&mut out).unwrap_err().to_string().contains("longer than rattle-names takes") && out.is_empty());
        }
    }
}
