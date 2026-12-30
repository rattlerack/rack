//! Which crate brings which C library, and what a build script is told of those below its crate. It follows the Lean model in
//! formal/RackFormal/Links.lean: [`clash`] is its clash and [`told`] its told. tests/model checks them against each other; a defect is
//! fixed in the model first.
//!
//! A library is named here as a variable spells it ([`rack_schema::in_variable`]).

use rack_schema::Manifest;

/// A crate that brings a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub name: String,
    pub library: String,
}

/// The first two crates that bring the same library. A program would have only one of the two.
pub fn clash(owners: &[Owner]) -> Option<(&Owner, &Owner)> {
    let (first, rest) = owners.split_first()?;
    match rest.iter().find(|p| p.library == first.library && p.name != first.name) {
        Some(second) => Some((first, second)),
        None => clash(rest),
    }
}

/// A crate whose script ran, with the words that it said for the scripts above: each a key and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    pub name: String,
    /// The library that it says is its own.
    pub links: Option<String>,
    pub words: Vec<(String, String)>,
}

/// A word as a script above finds it: its library, its key and its value.
pub type Told<'a> = (&'a str, &'a str, &'a str);

/// What the script of a crate is told that itself uses the crates named `uses`.
pub fn told<'a>(speakers: &'a [Speaker], uses: &[&str]) -> Vec<Told<'a>> {
    let heard = speakers.iter().filter(|s| uses.contains(&s.name.as_str()));
    heard.filter_map(|s| s.links.as_deref().map(|library| (library, s))).flat_map(|(library, s)| s.words.iter().map(move |(key, value)| (library, key.as_str(), value.as_str()))).collect()
}

/// What is wrong with a rack.toml that says `links` of a crate without a build script, or nothing.
pub fn links_without_script(m: &Manifest, has_script: bool) -> Option<String> {
    let library = m.links.as_ref().filter(|_| !has_script)?;
    Some(format!("links: says that {} brings the library {library:?}, and it has no build.rt that would link it: write one, or take the line out", m.name))
}
