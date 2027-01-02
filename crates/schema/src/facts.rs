//! facts.json of specification section 7.2: what a toolchain's archive says of the toolchain beyond toolchain.json, which has to keep the form that the
//! racks from before know. It may grow by the rules of [`growing`](crate::growing). A toolchain from before it has none, and needs nothing beyond what its
//! toolchain.json says.

use crate::Error;
use crate::encode::m;
use crate::fields::*;
use crate::growing::{UNDERSTANDS, heading, open, parse_growing};
use crate::json::{Member, Value};

/// Its name in the toolchain, whose files.sha256 lists it.
pub const TOOLCHAIN_FACTS_NAME: &str = "facts.json";
pub const MAX_TOOLCHAIN_FACTS_BYTES: usize = 64 << 10;
const KIND: &str = "toolchain";

/// What a toolchain says of itself.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolchainFacts {
    /// What a rack has to understand to use the toolchain, by name.
    pub needs: Vec<String>,
    pub toolchain: String,
    /// The fields that this rack does not know.
    pub others: Vec<Member>,
}

impl ToolchainFacts {
    /// Reads facts.json as this rack does.
    pub fn parse(data: &[u8]) -> Result<ToolchainFacts, Error> {
        ToolchainFacts::read(data, UNDERSTANDS)
    }

    /// Reads it as a rack does that understands these names.
    pub fn read(data: &[u8], understands: &[&str]) -> Result<ToolchainFacts, Error> {
        let v = parse_growing(data, MAX_TOOLCHAIN_FACTS_BYTES)?;
        let (mut o, needs) = open(&v, KIND, understands)?;
        Ok(ToolchainFacts { needs, toolchain: o.string("toolchain", &check_version)?, others: o.others() })
    }

    /// The facts as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = heading(KIND, &self.needs);
        members.push(m("toolchain", Value::str(&self.toolchain)));
        members.extend(self.others.iter().cloned());
        Value::obj(members)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_toolchain_needs_is_read_and_what_is_not_known_passed_over() {
        let text = br#"{"schema":1,"kind":"toolchain","needs":["feathers"],"toolchain":"0.40.2","wings":{"span":[1,2]}}"#;
        assert_eq!(ToolchainFacts::parse(text), Err(Error::NeedsNewerRack(vec!["feathers".into()])));
        let f = ToolchainFacts::read(text, &["feathers"]).unwrap();
        assert_eq!((f.toolchain.as_str(), f.others[0].name.as_str()), ("0.40.2", "wings"));
        assert_eq!(ToolchainFacts::read(&crate::canonical(&f.value()).unwrap(), &["feathers"]).unwrap(), f);
        for (bad, why) in [(r#"{"schema":1,"kind":"toolchain","needs":[]}"#, "toolchain: is required"), (r#"{"schema":1,"kind":"promotions","needs":[],"toolchain":"0.40.2"}"#, "kind:")] {
            assert!(ToolchainFacts::parse(bad.as_bytes()).unwrap_err().to_string().contains(why), "{bad}");
        }
    }
}
