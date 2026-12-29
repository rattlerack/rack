//! What a person wrote of one release of a can: proved/NAME/VERSION.toml of the index of cans, whose words the can's page shows under "What is
//! proved". What the source itself says is not in it: rack derives that each time.

use toml_edit::{Item, Value as Toml};

use crate::Error;
use crate::entry::{Fields, toml};
use crate::fields::*;

/// The most bytes of a statement.
pub const MAX_STATEMENT_BYTES: usize = 64 << 10;

/// The most characters of one of its texts.
const MAX_TEXT: usize = 600;
/// The most texts and names of one list.
const MAX_LIST: usize = 256;

/// What a person wrote of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    /// The SHA-256 of the archive that was read for it.
    pub archive: String,
    /// What is proved and what is not, in a sentence or two.
    pub summary: String,
    pub proved: Vec<ProvedPoint>,
    pub not_proved: Vec<String>,
    pub author: Option<AuthorsWord>,
}

/// What the contracts of some functions mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvedPoint {
    /// The functions that it is about, each by the path that the crate's users have for it.
    pub functions: Vec<String>,
    pub says: String,
}

/// That the can's author agrees, for a can of another author than the registry's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorsWord {
    /// The day, `YYYY-MM-DD`.
    pub agreed: String,
    /// Where the answer can be read; none when it came by mail.
    pub link: Option<String>,
    /// What the author adds, word for word.
    pub adds: Option<String>,
}

fn check_day(s: &str, path: &str) -> Result<(), Error> {
    crate::time::parse_time(&format!("{s}T00:00:00Z")).map(|_| ()).map_err(|_| field_error(path, "must be a day, such as 2027-01-31"))
}

impl Fields<'_> {
    /// The strings of an array, each of which `check` takes.
    fn strings(&self, name: &str, check: Check) -> Result<Vec<String>, Error> {
        let item = self.table.get(name).ok_or_else(|| self.error(name, "is required"))?;
        let list = item.as_array().ok_or_else(|| self.error(name, format!("must be an array of strings, not {}", item.type_name())))?;
        if list.is_empty() || list.len() > MAX_LIST {
            return Err(self.error(name, format!("has {} items, not 1 to {MAX_LIST}", list.len())));
        }
        let one = |v: &Toml| {
            let s = v.as_str().ok_or_else(|| self.error(name, format!("must hold strings, not {}", v.type_name())))?;
            check(s, name).map_err(|e| match e {
                Error::Field(f) => self.error(name, f.msg),
                e => e,
            })?;
            Ok(s.to_string())
        };
        list.iter().map(one).collect()
    }
}

impl Statement {
    /// Reads and validates a statement. An error names the field and its line.
    pub fn parse(data: &[u8]) -> Result<Statement, Error> {
        if data.len() > MAX_STATEMENT_BYTES {
            return Err(Error::TooLarge { size: data.len(), limit: MAX_STATEMENT_BYTES });
        }
        let (text, doc) = toml(data)?;
        let words = bounded_text(1, MAX_TEXT);
        let top = Fields { text, table: doc.as_table(), path: String::new() };
        top.known(&["schema", "archive", "summary", "not-proved", "proved", "author"])?;
        match top.integer("schema")? {
            1 => {}
            n => return Err(top.error("schema", format!("must be 1, not {n}"))),
        }
        let archive = top.string("archive", &check_digest)?;
        let summary = top.string("summary", &words)?;
        let not_proved = top.strings("not-proved", &words)?;
        let mut proved = Vec::new();
        match top.table.get("proved") {
            None => {}
            Some(Item::ArrayOfTables(tables)) => {
                for (i, table) in tables.iter().enumerate() {
                    let f = Fields { text, table, path: index("proved", i) };
                    f.known(&["functions", "says"])?;
                    proved.push(ProvedPoint { functions: f.strings("functions", &bounded_text(1, 256))?, says: f.string("says", &words)? });
                }
            }
            Some(_) => return Err(top.error("proved", "must be a [[proved]] table for each point")),
        }
        let author = match top.table.get("author") {
            None => None,
            Some(Item::Table(table)) => {
                let f = Fields { text, table, path: "author".into() };
                f.known(&["agreed", "link", "adds"])?;
                Some(AuthorsWord { agreed: f.string("agreed", &check_day)?, link: f.optional("link", &check_https_url)?, adds: f.optional("adds", &words)? })
            }
            Some(_) => return Err(top.error("author", "must be a table, [author]")),
        };
        Ok(Statement { archive, summary, proved, not_proved, author })
    }

    /// The functions that its sentences name, in their order.
    pub fn named(&self) -> Vec<String> {
        self.proved.iter().flat_map(|p| p.functions.iter().cloned()).collect()
    }
}
