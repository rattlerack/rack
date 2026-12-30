//! The constants and statics whose values Rattle works out only for a crate whose rule says `const_eval`. Without it the compiler says nothing
//! of them: a proof knows of such a value no more than its type, in the crate itself and in those above it.
//!
//! What is one was tried on the compiler, form by form: a value that needs work, such as `3 + 4`, and has in it a tuple, a range or something of
//! a type of another crate, such as `Some`. Either alone is known without it.

use crate::items::{Kind, Place, Source, Unread, read_crate};
use crate::lex::{Lexeme, Lexed, is_name, lex};

/// A constant or a static of a crate whose value its proofs do not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unvalued {
    pub name: String,
    pub place: Place,
}

/// Those that the crate declares, in the order of its modules, with the constants of its traits and types. What a macro writes is not among them.
pub fn read_unvalued(source: Source) -> Result<Vec<Unvalued>, Unread> {
    let c = read_crate(source)?;
    let items = || c.modules.iter().flat_map(|m| &m.module.items);
    let own: Vec<&str> = items().filter(|i| i.kind.is_type()).map(|i| i.name.as_str()).collect();
    let mut found = Vec::new();
    for i in items() {
        let members = i.members.iter().filter(|m| m.kind == Kind::Const).map(|m| (&m.name, &m.text, &m.place));
        let itself = matches!(i.kind, Kind::Const | Kind::Static).then_some((&i.name, &i.text, &i.place));
        for (name, text, place) in itself.into_iter().chain(members) {
            if !name.is_empty() && value(text).is_some_and(|v| is_unvalued(&v, &own)) {
                found.push(Unvalued { name: name.clone(), place: place.clone() });
            }
        }
    }
    Ok(found)
}

fn is(t: Option<&Lexed>, text: &str) -> bool {
    t.is_some_and(|t| t.text == text && matches!(t.kind, Lexeme::Mark | Lexeme::Word))
}

/// The tokens of the value in the declaration of a constant, if it has one.
fn value(declaration: &str) -> Option<Vec<Lexed<'_>>> {
    let tokens: Vec<Lexed> = lex(declaration).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc)).collect();
    let (mut depth, mut i) = (0i32, tokens.iter().position(|t| matches!(t.text, "const" | "static"))?);
    // A type may name a type of its own by `=`, inside its angle brackets.
    while let Some(t) = tokens.get(i) {
        match t.text {
            "<" | "(" | "[" => depth += 1,
            ">" | ")" | "]" => depth -= 1,
            ">>" => depth -= 2,
            "=" if depth == 0 => return Some(tokens[i + 1..].iter().take_while(|t| t.text != ";" || t.kind != Lexeme::Mark).copied().collect()),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Whether proofs do not know this value. `own` are the names of the crate's types.
fn is_unvalued(value: &[Lexed], own: &[&str]) -> bool {
    (0..value.len()).any(|i| is_work(value, i)) && (0..value.len()).any(|i| is_made(value, i, own))
}

/// Whether what stands before the token at `i` is a value, so that a mark there is between two.
fn after_value(value: &[Lexed], i: usize) -> bool {
    i.checked_sub(1).map(|i| &value[i]).is_some_and(|t| match t.kind {
        Lexeme::Number | Lexeme::Quoted => true,
        Lexeme::Word => is_name(t) || matches!(t.text, "true" | "false" | "self" | "Self"),
        Lexeme::Mark => matches!(t.text, ")" | "]" | "}"),
        _ => false,
    })
}

/// Whether the token at `i` has something worked out. A sign before a number and a reference do not.
fn is_work(value: &[Lexed], i: usize) -> bool {
    let t = &value[i];
    match t.kind {
        Lexeme::Word => t.text == "as",
        Lexeme::Mark => match t.text {
            "!" => !after_value(value, i),
            "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | "==" | "!=" | "<=" | ">=" | "&&" | "||" => after_value(value, i),
            // Between angle brackets of a path they are none.
            "<" | ">" | ">>" => after_value(value, i) && !value.windows(2).any(|w| w[0].text == "::" && w[1].text == "<"),
            _ => false,
        },
        _ => false,
    }
}

/// Whether the token at `i` starts a tuple, or a value of a type that is not the crate's: `Some(..)`, `Point { .. }`, or a range.
fn is_made(value: &[Lexed], i: usize, own: &[&str]) -> bool {
    let t = &value[i];
    if t.kind != Lexeme::Mark || !matches!(t.text, "(" | "{" | ".." | "..=") {
        return false;
    }
    if t.text.starts_with("..") {
        return true;
    }
    let made_by = i.checked_sub(1).map(|i| &value[i]).filter(|t| t.kind == Lexeme::Word && t.text.starts_with(|c: char| c.is_ascii_uppercase()));
    if let Some(by) = made_by {
        // A variant is the enum's that its path names.
        let of = if i >= 3 && is(value.get(i - 2), "::") { value[i - 3].text } else { by.text };
        return ![by.text, of].iter().any(|name| *name == "Self" || own.contains(name));
    }
    t.text == "(" && !after_value(value, i) && has_comma(&value[i + 1..])
}

/// Whether a comma stands in the brackets that were opened before these tokens, outside any others.
fn has_comma(rest: &[Lexed]) -> bool {
    let mut depth = 0;
    for t in rest.iter().filter(|t| t.kind == Lexeme::Mark) {
        match t.text {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" if depth == 0 => return false,
            ")" | "]" | "}" => depth -= 1,
            "," if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn unvalued(source: &str) -> Vec<(String, usize)> {
        let files = BTreeMap::from([("src/lib.rt".to_string(), source.to_string())]);
        read_unvalued(Source { name: "c", files: &files, program: false, tests: true }).unwrap().into_iter().map(|u| (u.name, u.place.line)).collect()
    }

    /// Of each, toolchain 0.33.440 proves the claim of its value with `const_eval`, and fails without a word of the setting where it has none.
    #[test]
    fn a_value_that_needs_work_and_holds_a_tuple_or_anothers_type_is_not_known() {
        for source in [
            "const K: Option<u8> = Some(3 + 4);",
            "const K: Option<u32> = Some(7u8 as u32);",
            "const K: Option<bool> = Some(!true);",
            "const K: (u8, u8) = (1, 1 + 1);",
            "static K: (u8, u8) = (1, 1 + 1);",
            "const K: [(u8, u8); 1] = [(1, 1 + 1)];",
            "const K: std::ops::Range<u8> = 1..1 + 1;",
            "pub struct T { pub o: Option<u8> } const K: T = T { o: Some(1 + 1) };",
            "pub struct T { pub o: (u8, u8), pub n: u8 } const K: T = T { o: (1, 2), n: 1 + 1 };",
            "pub struct T(pub u8); impl T { pub const K: (u8, u8) = (1, 1 + 1); }",
            "const K: other::P = other::P { x: 1 << 3 };",
        ] {
            assert_eq!(unvalued(source), [("K".to_string(), 1)], "{source}");
        }
        assert_eq!(unvalued("/// Two.\npub const A: u8 = 2;\n\nmod m {\n    pub static B: (u8, u8) = (A - 1, 2);\n}\n#[cfg(test)]\nmod tests { const C: Option<u8> = Some(1 * 2); }\n"), [("B".to_string(), 5), ("C".to_string(), 8)]);
    }

    /// Of each, it proves the claim without the setting too.
    #[test]
    fn a_value_with_only_one_of_the_two_is_known() {
        for source in [
            "const K: u8 = 7;",
            "const K: u8 = 1 + 2 * 3;",
            "const K: u8 = (1 + 2) * 3;",
            "const K: u32 = u32::MAX;",
            "const A: u8 = 7; const K: u8 = A + 1;",
            "const K: u32 = 7u8 as u32;",
            "const K: bool = !false;",
            "const K: Option<u8> = Some(7);",
            "const K: Option<i8> = Some(-5);",
            "const K: Option<u8> = Some((7));",
            "const K: Option<(u8, u8)> = Some((1, 2));",
            "const A: u8 = 7; const K: Option<u8> = Some(A);",
            "const K: Option<u8> = None;",
            "const K: (u8, u8) = (1, 2);",
            "const K: (u8, &u8) = (1, &2);",
            "const K: (&str, u8) = (\"a + b\", 2);",
            "const K: (u8, u8) = (1, u8::MAX);",
            "const K: [u8; 3] = [1, 1 + 1, 3];",
            "const K: Ordering = Ordering::Less;",
            "pub struct P { pub x: u8, pub y: u8 } const K: P = P { x: 1, y: 1 + 1 };",
            "pub struct T(pub u8); const K: T = T(1 + 1);",
            "pub enum E { A(u8), B } const K: E = E::A(1 + 1);",
            "const fn two() -> u8 { 2 } const K: u8 = two();",
            "const K: u8 = { let a = 1; a + 1 };",
            "const K: &str = \"abc\";",
            "const _: () = assert!(1 + 1 == 2);",
            "trait T { const K: (u8, u8); }",
            "fn f() -> (u8, u8) { (1, 1 + 1) }",
        ] {
            assert_eq!(unvalued(source), [], "{source}");
        }
    }
}
