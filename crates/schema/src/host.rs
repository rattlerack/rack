//! What a program needs of the computer it runs on: the table `host` of its rack.toml (specification section 7.1).

use toml_edit::Item;

use crate::Error;
use crate::encode::m;
use crate::fields::{UNKNOWN, field_error, join, one_of};
use crate::json::Value;
use crate::manifest::{File, quoted};

pub(crate) const HOST: &str = "host";

const SYSTEM: &str = "system";
const PROCESSOR: &str = "processor";
const FEATURES: &str = "features";
const KERNEL: &str = "kernel";
const ALLOWS: &str = "allows";
const TOOLS: &str = "tools";

pub const LINUX: &str = "linux";
pub const X86_64: &str = "x86_64";
/// What `allows` may name.
pub const USER_NAMESPACES: &str = "user-namespaces";

/// The features of an x86-64 processor that a program may need: as `features` names each, and as Linux does.
pub const FEATURES_X86_64: [(&str, &str); 13] = [
    ("aes", "aes"),
    ("avx", "avx"),
    ("avx2", "avx2"),
    ("avx512bw", "avx512bw"),
    ("avx512f", "avx512f"),
    ("avx512vl", "avx512vl"),
    ("bmi1", "bmi1"),
    ("bmi2", "bmi2"),
    ("fma", "fma"),
    ("pclmulqdq", "pclmulqdq"),
    ("popcnt", "popcnt"),
    ("sha", "sha_ni"),
    ("sse4.2", "sse4_2"),
];

/// What a program needs of the computer it runs on. What it does not name, it does not need.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostNeeds {
    /// `linux` or `macos`.
    pub system: Option<String>,
    /// `x86_64` or `arm64`.
    pub processor: Option<String>,
    /// Of [`FEATURES_X86_64`].
    pub features: Vec<String>,
    /// The oldest Linux that will do.
    pub kernel: Option<(u64, u64)>,
    /// What the system has to let the program do, though it may forbid it to others.
    pub allows: Vec<String>,
    /// The commands that its build script starts, each to be found on PATH.
    pub tools: Vec<String>,
}

/// Reads `MAJOR.MINOR`.
fn kernel(s: &str) -> Option<(u64, u64)> {
    let part = |p: &str| p.parse::<u64>().ok().filter(|n| n.to_string() == p);
    let (major, minor) = s.split_once('.')?;
    Some((part(major)?, part(minor)?))
}

impl HostNeeds {
    pub(crate) fn read(file: &File, item: &Item) -> Result<HostNeeds, Error> {
        let table = item.as_table_like().ok_or_else(|| file.error(HOST, format!("must be a table, not {}", item.type_name())))?;
        let mut needs = HostNeeds::default();
        for (name, value) in table.iter() {
            let path = join(HOST, name);
            let string = |item: &Item| item.as_str().map(str::to_string).ok_or_else(|| file.error(&path, format!("must be a string, not {}", item.type_name())));
            let list = || {
                let all = value.as_array().ok_or_else(|| file.error(&path, format!("must be a list of strings, not {}", value.type_name())))?;
                all.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| file.error(&path, format!("must be a list of strings, and has {} in it", v.type_name())))).collect::<Result<Vec<_>, _>>()
            };
            match name {
                SYSTEM => needs.system = Some(string(value)?),
                PROCESSOR => needs.processor = Some(string(value)?),
                FEATURES => needs.features = list()?,
                KERNEL => {
                    let s = string(value)?;
                    needs.kernel = Some(kernel(&s).ok_or_else(|| file.error(&path, format!("{s:?} is not MAJOR.MINOR, such as \"6.8\"")))?);
                }
                ALLOWS => needs.allows = list()?,
                TOOLS => needs.tools = list()?,
                _ => return Err(file.error(&path, UNKNOWN)),
            }
        }
        Ok(needs)
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        let at = |name: &str| join(HOST, name);
        if let Some(s) = &self.system {
            one_of(&[LINUX, "macos"])(s, &at(SYSTEM))?;
        }
        if let Some(s) = &self.processor {
            one_of(&[X86_64, "arm64"])(s, &at(PROCESSOR))?;
        }
        let known: Vec<&str> = FEATURES_X86_64.iter().map(|(name, _)| *name).collect();
        for (name, list, known) in [(FEATURES, &self.features, &known[..]), (ALLOWS, &self.allows, &[USER_NAMESPACES])] {
            for (i, s) in list.iter().enumerate() {
                one_of(known)(s, &at(name))?;
                if list[..i].contains(s) {
                    return Err(field_error(&at(name), format!("names {s:?} twice")));
                }
            }
        }
        for (i, s) in self.tools.iter().enumerate() {
            if s.is_empty() || s.starts_with('.') || !s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+')) {
                return Err(field_error(&at(TOOLS), format!("{s:?} is not the name of a command")));
            }
            if self.tools[..i].contains(s) {
                return Err(field_error(&at(TOOLS), format!("names {s:?} twice")));
            }
        }
        if !self.features.is_empty() && self.processor.as_deref() != Some(X86_64) {
            return Err(field_error(&at(FEATURES), format!("are those of an {X86_64} processor: give {PROCESSOR} = \"{X86_64}\" with them")));
        }
        for (name, given) in [(KERNEL, self.kernel.is_some()), (ALLOWS, !self.allows.is_empty())] {
            if given && self.system.as_deref() != Some(LINUX) {
                return Err(field_error(&at(name), format!("is of Linux: give {SYSTEM} = \"{LINUX}\" with it")));
            }
        }
        Ok(())
    }

    fn kernel_text(&self) -> Option<String> {
        self.kernel.map(|(major, minor)| format!("{major}.{minor}"))
    }

    pub(crate) fn value(&self) -> Value {
        let strings = |list: &[String]| Value::Array(list.iter().map(Value::str).collect());
        let mut members = vec![];
        for (name, value) in [(SYSTEM, &self.system), (PROCESSOR, &self.processor), (KERNEL, &self.kernel_text())] {
            members.extend(value.as_ref().map(|s| m(name, Value::str(s))));
        }
        for (name, list) in [(FEATURES, &self.features), (ALLOWS, &self.allows), (TOOLS, &self.tools)] {
            if !list.is_empty() {
                members.push(m(name, strings(list)));
            }
        }
        Value::obj(members)
    }

    /// The table as rack writes it in a new rack.toml.
    pub(crate) fn text(&self) -> String {
        let mut out = format!("[{HOST}]\n");
        for (name, value) in [(SYSTEM, &self.system), (PROCESSOR, &self.processor), (KERNEL, &self.kernel_text())] {
            if let Some(s) = value {
                out.push_str(&format!("{name} = {}\n", quoted(s)));
            }
        }
        for (name, list) in [(FEATURES, &self.features), (ALLOWS, &self.allows), (TOOLS, &self.tools)] {
            if !list.is_empty() {
                out.push_str(&format!("{name} = [{}]\n", list.iter().map(|s| quoted(s)).collect::<Vec<_>>().join(", ")));
            }
        }
        out
    }
}
