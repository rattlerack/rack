//! What was seen on GitHub of the cans that the registry packages by a recipe, for `rack registry
//! news` (specification section 8.5): the tags of each one's repository, which of them are
//! pre-releases, and the versions that pull requests on the index bring.

use std::collections::BTreeMap;

use crate::documents::parse_document;
use crate::fields::*;
use crate::{Error, Value};

pub const MAX_SEEN_BYTES: usize = 64 << 20;
const MAX_SEEN_CANS: usize = 10_000;
const MAX_SEEN_TAGS: usize = 100_000;
const MAX_TAG_NAME: usize = 1024;

/// A tag of a repository, and the commit it points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenTag {
    pub name: String,
    pub commit: String,
}

/// What was seen of one can.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeenCan {
    pub tags: Vec<SeenTag>,
    /// The names of the tags whose release is marked as a pre-release.
    pub pre_releases: Vec<String>,
    /// The versions of the can that an open pull request on the index brings, whoever opened it, or that
    /// one of RattleRack's own brought and was closed unmerged.
    pub pulls: Vec<String>,
}

/// What was seen of each can, by its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub cans: BTreeMap<String, SeenCan>,
}

impl Seen {
    pub fn parse(data: &[u8]) -> Result<Seen, Error> {
        let v = parse_document(data, MAX_SEEN_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let (cans, path) = o.array("cans", MAX_SEEN_CANS)?;
        o.done()?;
        let mut seen = Seen::default();
        for (i, can) in cans.iter().enumerate() {
            let mut o = as_object(can, &index(&path, i))?;
            let name = o.string("name", &check_can_name)?;
            let at = join(&o.path, "name");
            let can = SeenCan::read(&mut o)?;
            o.done()?;
            if seen.cans.insert(name.clone(), can).is_some() {
                return Err(field_error(&at, format!("gives {name} again")));
            }
        }
        Ok(seen)
    }
}

impl SeenCan {
    fn read(o: &mut Object) -> Result<SeenCan, Error> {
        let tag_name = bounded_bytes(MAX_TAG_NAME);
        let (tags, path) = o.array("tags", MAX_SEEN_TAGS)?;
        let mut can = SeenCan::default();
        for (i, tag) in tags.iter().enumerate() {
            let mut t = as_object(tag, &index(&path, i))?;
            can.tags.push(SeenTag { name: t.string("name", &tag_name)?, commit: t.string("commit", &check_commit)? });
            t.done()?;
        }
        can.pre_releases = strings(o, "preReleases", &tag_name)?;
        can.pulls = strings(o, "pulls", &check_can_version)?;
        Ok(can)
    }
}

fn strings(o: &mut Object, name: &str, check: Check) -> Result<Vec<String>, Error> {
    let (items, path) = o.array(name, MAX_SEEN_TAGS)?;
    items.iter().enumerate().map(|(i, v): (usize, &Value)| as_string(v, &index(&path, i), check)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"schema":1,"cans":[{"name":"wire","tags":[{"name":"v1.0.0","commit":"0123456789abcdef0123456789abcdef01234567"}],"preReleases":["v1.0.0"],"pulls":["1.0.0"]}]}"#;

    #[test]
    fn reads_what_was_seen_and_refuses_anything_else() {
        let seen = Seen::parse(GOOD.as_bytes()).unwrap();
        let tag = SeenTag { name: "v1.0.0".into(), commit: "0123456789abcdef0123456789abcdef01234567".into() };
        assert_eq!(seen.cans, [("wire".to_string(), SeenCan { tags: vec![tag], pre_releases: vec!["v1.0.0".into()], pulls: vec!["1.0.0".into()] })].into());
        for (old, new, want) in [
            (r#""schema":1"#, r#""schema":2"#, "schema"),
            ("0123456789abcdef01234567\"", "\"", "cans[0].tags[0].commit"),
            (r#""pulls":["1.0.0"]"#, r#""pulls":["v1.0.0"]"#, "cans[0].pulls[0]"),
            (r#","pulls":["1.0.0"]"#, "", "cans[0].pulls"),
            (r#""pulls":"#, r#""more":1,"pulls":"#, "cans[0].more"),
            (r#""name":"wire""#, r#""name":"Wire""#, "cans[0].name"),
        ] {
            assert!(GOOD.contains(old), "{old}");
            let e = Seen::parse(GOOD.replacen(old, new, 1).as_bytes()).unwrap_err().to_string();
            assert!(e.contains(want), "{new}: {e}");
        }
        let twice = GOOD.replace("}]}", r#"},{"name":"wire","tags":[],"preReleases":[],"pulls":[]}]}"#);
        assert!(Seen::parse(twice.as_bytes()).unwrap_err().to_string().contains("gives wire again"));
    }
}
