//! Constructors of JSON values, for writing documents.

use std::collections::BTreeMap;

use crate::json::{Member, Value};

impl Value {
    /// A string value.
    pub fn str(s: impl Into<String>) -> Value {
        Value::String(s.into())
    }

    /// An integer value.
    pub fn int(n: i64) -> Value {
        Value::Number(n as f64)
    }

    /// An object with the given members; [`crate::canonical`] sorts them.
    pub fn obj(members: Vec<Member>) -> Value {
        Value::Object(members)
    }

    /// An array of values.
    pub fn arr(values: Vec<Value>) -> Value {
        Value::Array(values)
    }
}

/// A member of an object.
pub fn m(name: &str, value: Value) -> Member {
    Member { name: name.to_string(), value }
}

/// A string, or null.
pub fn nullable(s: &Option<String>) -> Value {
    match s {
        Some(s) => Value::str(s.clone()),
        None => Value::Null,
    }
}

/// An object of string values, in the order of their names.
pub fn string_map(map: &BTreeMap<String, String>) -> Value {
    Value::obj(map.iter().map(|(k, v)| m(k, Value::str(v.clone()))).collect())
}

/// An array of string values.
pub(crate) fn strings(list: &[String]) -> Value {
    Value::arr(list.iter().map(|s| Value::str(s.clone())).collect())
}
