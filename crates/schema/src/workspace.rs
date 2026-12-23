//! The workspace's file, rack-workspace.toml (specification section 7.1): the folders of its
//! members, read from TOML with the line of each, and edited in place when rack init adds one.

use toml_edit::{Item, Value as Toml};

use crate::Error;
use crate::fields::{FieldError, field_error, index};
use crate::manifest::{File, quoted};

/// The most members a workspace may have.
pub const MAX_MEMBERS: usize = 256;
/// The longest path of a member's folder, in bytes.
const MAX_FOLDER_BYTES: usize = 240;
const MEMBERS: &str = "members";

/// A workspace's rack-workspace.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFile {
    /// Each member's folder, relative to the file's own, in the author's order.
    pub members: Vec<String>,
}

/// Checks a member's folder: `.` for the file's own, or names parted by `/`, each a folder below
/// the one before it. One folder has one such path.
pub(crate) fn check_folder(s: &str, path: &str) -> Result<(), Error> {
    if s == "." {
        return Ok(());
    }
    let plain = |c: char| !c.is_control() && !"\\\"*?[]{}".contains(c);
    if s.is_empty() || s.len() > MAX_FOLDER_BYTES || !s.chars().all(plain) || s.split('/').any(|name| matches!(name, "" | "." | "..")) {
        return Err(field_error(
            path,
            format!("must be a folder below rack-workspace.toml's, such as \"crates/wire\", or \".\", with no pattern and at most {MAX_FOLDER_BYTES} bytes, not {s:?}"),
        ));
    }
    Ok(())
}

impl WorkspaceFile {
    /// Reads and validates rack-workspace.toml. An error names the field and its line. That no
    /// folder is listed twice is for the decision about the workspace as a whole.
    pub fn parse(data: &[u8]) -> Result<WorkspaceFile, Error> {
        let file = File::read(data)?;
        if let Some((name, _)) = file.doc.as_table().iter().find(|(name, _)| !["schema", MEMBERS].contains(name)) {
            return Err(file.error(name, "is not a known field"));
        }
        file.schema()?;
        let item = file.item(MEMBERS).ok_or_else(|| file.error(MEMBERS, "is required"))?;
        let list = item.as_array().ok_or_else(|| file.error(MEMBERS, format!("must be a list of folders, not {}", item.type_name())))?;
        if list.len() > MAX_MEMBERS {
            return Err(file.error(MEMBERS, format!("has {} members, more than {MAX_MEMBERS}", list.len())));
        }
        let mut members = Vec::new();
        for (i, value) in list.iter().enumerate() {
            let path = index(MEMBERS, i);
            let line = value.span().map(|at| file.line_of(at.start));
            let checked = match value.as_str() {
                Some(s) => check_folder(s, &path).map(|()| s.to_string()),
                None => Err(field_error(&path, format!("must be a string, not {}", value.type_name()))),
            };
            members.push(checked.map_err(|e| match e {
                Error::Field(f) => Error::Field(FieldError { line, ..f }),
                e => e,
            })?);
        }
        Ok(WorkspaceFile { members })
    }

    /// The text `data` with `folder` listed last, laid out as the entry before it; the rest stays
    /// as its author wrote it.
    pub fn with_member(data: &[u8], folder: &str) -> Result<Vec<u8>, Error> {
        check_folder(folder, MEMBERS)?;
        let mut want = WorkspaceFile::parse(data)?;
        want.members.push(folder.to_string());
        let file = File::read(data)?;
        let list = file.item(MEMBERS).and_then(Item::as_array).expect("a parsed file has its members");
        let place = |v: &Toml| v.span().expect("a parsed value has its place");
        let text = match list.iter().last().map(place) {
            None => {
                let at = file.item(MEMBERS).and_then(Item::span).expect("a parsed value has its place");
                file.spliced(at, &format!("[{}]", quoted(folder)))
            }
            Some(last) => {
                let lead = &file.text[file.line_start(last.start)..last.start];
                // An entry on a line of its own is followed by another such line.
                if lead.trim().is_empty() && last.start > file.line_start(last.start) || lead.is_empty() {
                    let lead = lead.to_string();
                    let (text, end) = match file.comma(last.end) {
                        Some(comma) => (file.text.to_string(), comma + 1),
                        None => (file.spliced(last.end..last.end, ","), last.end + 1),
                    };
                    let at = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
                    format!("{}{lead}{},{}{}", &text[..at], quoted(folder), file.newline(), &text[at..])
                } else {
                    file.spliced(last.end..last.end, &format!(", {}", quoted(folder)))
                }
            }
        };
        if WorkspaceFile::parse(text.as_bytes())? != want {
            return Err(field_error(MEMBERS, "is laid out in a way rack cannot add to: add the folder by hand"));
        }
        Ok(text.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members(text: &str) -> Result<Vec<String>, String> {
        WorkspaceFile::parse(text.as_bytes()).map(|w| w.members).map_err(|e| e.to_string())
    }

    #[test]
    fn a_workspace_lists_its_folders() {
        assert_eq!(members("schema = 1\nmembers = [\"crates/wire\", \".\", \"crates/js/lexer\"]\n").unwrap(), ["crates/wire", ".", "crates/js/lexer"]);
        // Whether a folder is listed twice, or none is, is decided with the members read.
        assert_eq!(members("schema = 1\nmembers = [\"a\", \"a\"]\n").unwrap(), ["a", "a"]);
        assert!(members("schema = 1\nmembers = []\n").unwrap().is_empty());
        for bad in ["", "/a", "a/", "a//b", "./a", "a/.", "../a", "a/../b", "crates/*", "a\\\\b", "a\\nb"] {
            let e = members(&format!("schema = 1\nmembers = [\n  \"ok\",\n  \"{bad}\",\n]\n")).unwrap_err();
            assert!(e.contains("members[1]") && e.contains("line 4"), "{bad:?}: {e}");
        }
        for (text, mention) in [
            ("members = [\"a\"]\n", "schema"),
            ("schema = 2\nmembers = [\"a\"]\n", "must be 1"),
            ("schema = 1\n", "members"),
            ("schema = 1\nmembers = \"a\"\n", "list of folders"),
            ("schema = 1\nmembers = [1]\n", "must be a string"),
            ("schema = 1\nmembers = [\"a\"]\nexclude = [\"b\"]\n", "exclude"),
        ] {
            let e = members(text).unwrap_err();
            assert!(e.contains(mention), "{text:?}: {e}");
        }
    }

    #[test]
    fn a_member_is_added_in_the_layout_it_finds() {
        for (before, after) in [
            ("schema = 1\nmembers = [\"a\"] # few\n", "schema = 1\nmembers = [\"a\", \"b\"] # few\n"),
            ("schema = 1\nmembers = []\n", "schema = 1\nmembers = [\"b\"]\n"),
            ("schema = 1\nmembers = [\n    \"a\", # the first\n]\n", "schema = 1\nmembers = [\n    \"a\", # the first\n    \"b\",\n]\n"),
            ("schema = 1\nmembers = [\n    \"a\" # no comma\n]\n", "schema = 1\nmembers = [\n    \"a\", # no comma\n    \"b\",\n]\n"),
            ("schema = 1\r\nmembers = [\r\n\t\"a\",\r\n]\r\n", "schema = 1\r\nmembers = [\r\n\t\"a\",\r\n\t\"b\",\r\n]\r\n"),
        ] {
            assert_eq!(String::from_utf8(WorkspaceFile::with_member(before.as_bytes(), "b").unwrap()).unwrap(), after);
        }
    }
}
