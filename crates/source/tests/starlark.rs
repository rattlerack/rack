//! What a BUILD.bazel of an author's says, by its text alone.

use rack_source::starlark::{Argument, Call, File, Given, MAX_BYTES, MAX_NESTING, Value, read, unquoted};

mod cpu;

fn file(text: &str) -> File {
    read(text.as_bytes()).unwrap_or_else(|why| panic!("{why}\n{text}"))
}

/// The value of an expression, where `before` stands above it.
fn value_after(before: &str, expression: &str) -> Value {
    let call = file(&format!("{before}\nf(x = {expression})\n")).calls.pop().expect("a call");
    let [Argument { value, .. }] = <[_; 1]>::try_from(call.arguments).expect("one argument");
    value
}

fn value(expression: &str) -> Value {
    value_after("", expression)
}

#[test]
fn a_file_is_read_as_its_author_wrote_it() {
    let text = r#"
"""What it is."""
load("@rattle//bazel:rules.bzl", "rattle_binary", lib = "rattle_library")
load(":defs.bzl", "COPTS")

STD = "@rattle//library/std"  # A constant.
DEPS = [
    STD,
    'it\'s # no comment',
]

lib(
    name = "json",
    deps = DEPS + [":more"],
    const_eval = True,
    crate_env = {"A": "1", 'B': "two" + "three"},
    threads = -4,
)

rattle_binary("app", deps = [STD]); package(default_visibility = ["//visibility:public"])
"#;
    let f = file(text);
    let loads: Vec<_> = f.loads.iter().map(|l| (l.from.as_str(), l.name.as_str(), l.theirs.as_str())).collect();
    assert_eq!(loads, [("@rattle//bazel:rules.bzl", "rattle_binary", "rattle_binary"), ("@rattle//bazel:rules.bzl", "lib", "rattle_library"), (":defs.bzl", "COPTS", "COPTS")]);
    let shown = |c: &Call| {
        let of = |a: &Argument| match &a.given {
            Given::Named(name) => format!("{}: {name} = {}", a.line, a.value),
            other => format!("{}: {other:?} {}", a.line, a.value),
        };
        (c.function.clone(), c.line, c.arguments.iter().map(of).collect::<Vec<_>>())
    };
    let calls: Vec<_> = f.calls.iter().map(shown).collect();
    let args = |all: &[&str]| all.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    assert_eq!(
        calls,
        [
            ("lib".into(), 12, args(&["13: name = \"json\"", "14: deps = [\"@rattle//library/std\", \"it's # no comment\", \":more\"]", "15: const_eval = True", "16: crate_env = {\"A\": \"1\", \"B\": \"twothree\"}", "17: threads = -4"])),
            ("rattle_binary".into(), 20, args(&["20: At(0) \"app\"", "20: deps = [\"@rattle//library/std\"]"])),
            ("package".into(), 20, args(&["20: default_visibility = [\"//visibility:public\"]"])),
        ]
    );
}

#[test]
fn a_string_stands_for_its_text() {
    for (text, want) in [
        (r#""a""#, "a"),
        ("''", ""),
        ("\"\"\"\"\"\"", ""),
        ("'''it's\n\"two\" lines'''", "it's\n\"two\" lines"),
        (r#""\"a\\\n\t\x41\101\u00e9\q""#, "\"a\\\n\tAA\u{e9}\\q"),
        ("\"one \\\nline\"", "one line"),
        (r#"r"\d\"""#, r#"\d\""#),
        (r#""\ud800""#, "ud800"),
        (r#""é\é""#, "é\\é"),
    ] {
        assert_eq!(unquoted(text), want, "{text}");
        assert_eq!(value(text), Value::Text(want.into()), "{text}");
    }
}

#[test]
fn what_is_no_plain_value_is_said_to_be_unread() {
    for (text, want) in [
        ("select({\"a\": 1})", "`select(…)`"),
        ("native.package_name()", "`native.package_name(…)`"),
        ("COPTS", "the name `COPTS`"),
        ("[n for n in [1, 2]]", "[a comprehension]"),
        ("1 if x\n    else 2", "`1 if x else 2`"),
        ("4 << 20", "`4 << 20`"),
        ("\"{}\".format(1)", "`\"{}\".format(1)`"),
        ("\"a\" \"b\"", "`\"a\" \"b\"`"),
        ("[1, not True]", "[1, `not True`]"),
        ("\"a\" + 1", "a sum of two kinds of values"),
        ("1.5", "the number 1.5"),
        ("99999999999999999999", "the number 99999999999999999999"),
        ("X[0].y", "`X…`"),
        ("[\"a\"] + select({}) + [\"b\"]", "[\"a\", `select(…)`, \"b\"]"),
        ("select({}) + [\"b\"]", "[`select(…)`, \"b\"]"),
        ("glob([\"src/**\"] + X)", "`glob(…)`"),
        ("{\"a\": X}", "{\"a\": the name `X`}"),
    ] {
        let read = value(text);
        assert!(read.to_string() == want && read.unread().is_some(), "{text}: {read}");
    }
    for (text, want) in [
        ("glob([\"src/**\", 'gen/*.rt'], exclude = [\"src/x\"]) + [\"a\"]", "[glob([\"src/**\", \"gen/*.rt\"]), \"a\"]"),
        ("native.glob(include = [\"a\"])", "glob([\"a\"])"),
        ("(\"a\")", "\"a\""),
        ("(\"a\",)", "[\"a\"]"),
        ("()", "[]"),
        ("0x10", "16"),
        ("-1 + 3", "2"),
        ("None", "None"),
    ] {
        let read = value(text);
        assert!(read.to_string() == want && read.unread().is_none(), "{text}: {read}");
    }
}

// A name stands for its constant alone: not for a second value, nor for one of a comprehension's own.
#[test]
fn a_name_is_the_constant_that_the_file_gives_above_it() {
    assert_eq!(value_after("A = [1]\nB = A + [2]", "B").to_string(), "[1, 2]");
    assert_eq!(value_after("A = 1\nA = 2", "A").to_string(), "the name `A`, which is given more than one value");
    assert_eq!(value_after("A = [1]\nA += [2]", "A").to_string(), "the name `A`, which is given more than one value");
    let f = file("N = \"n\"\nD = \"d\"\n[f(name = N, deps = [D]) for N in [\"a\", \"b\"]]\nA = f(name = LATER)\nLATER = 1\n");
    let shown: Vec<String> = f.calls.iter().flat_map(|c| &c.arguments).map(|a| a.value.to_string()).collect();
    assert_eq!(shown, ["the name `N`", "[\"d\"]", "the name `LATER`"]);
}

#[test]
fn a_file_that_is_no_build_file_is_not_read() {
    for (text, want) in [
        ("x = \"open\n", "in line 1 a string has no end"),
        ("x = \"a\nb\"", "in line 1 a string has no end"),
        ("\n'''open", "in line 2 a string has no end"),
        ("f(\n[1)\n", "in line 2 `)` closes nothing"),
        ("f(\n", "in line 1 nothing closes `(`"),
        ("x = 1\n)", "in line 2 `)` closes nothing"),
        ("a = $b", "in line 1 there is '$', which has no place in a BUILD file"),
        ("\n\u{feff}f()", "in line 2 there is '\\u{feff}', which has no place in a BUILD file"),
        ("def f():\n    pass\n", "in line 1 there is `def`, which no BUILD file may have"),
        ("f()\nif x: f()\n", "in line 2 there is `if`, which no BUILD file may have"),
        ("f(a; b)", "in line 1 there is ';', which has no place in a BUILD file"),
    ] {
        assert_eq!(read(text.as_bytes()).unwrap_err().to_string(), want, "{text:?}");
    }
    assert_eq!(read(b"f()\n\"\xff\"").unwrap_err().to_string(), "in line 2 there is what is no UTF-8 text");
    let many = format!("f({})", "a, ".repeat(600));
    assert_eq!(read(many.as_bytes()).unwrap_err().to_string(), "in line 1 a call has more than 512 arguments");
    assert_eq!(read(&vec![b'\n'; MAX_BYTES + 1]).unwrap_err().to_string(), "it has 1048577 bytes, and more than 1048576 are not read");
    // These are files without a call.
    for text in ["", "\n\n", "# only a comment", "\r\n;;\n", "\"\"\"Words.\"\"\""] {
        assert_eq!(file(text), File::default(), "{text:?}");
    }
}

// A stranger's file as long as one may be: each of these would take a careless reader minutes, its whole stack or all the memory.
#[test]
fn a_hostile_file_is_read_in_a_moment() {
    let fill = |unit: &str| unit.repeat(MAX_BYTES / unit.len() - 40);
    let half = MAX_BYTES / 2 - 40;
    let nested = |open: &str, close: &str, inner: &str| format!("f(x = {}{inner}{})", open.repeat(half / open.len().max(close.len())), close.repeat(half / open.len().max(close.len())));
    let doubling = format!("A = [\"aaaaaaaaaaaaaaaa\"]\n{}f(x = Z59)\n", (0..60).map(|n| format!("Z{n} = {0} + {0}\n", if n == 0 { "A".into() } else { format!("Z{}", n - 1) })).collect::<String>());
    let deepening = format!("Z0 = []\n{}f(x = Z29999)\n", (1..30000).map(|n| format!("Z{n} = [Z{}]\n", n - 1)).collect::<String>());
    cpu::within(std::time::Duration::from_secs(60), "they", || {
        for (what, text) in [
            ("brackets", nested("[", "]", "1")),
            ("tuples", nested("(", ")", "1")),
            ("dictionaries", nested("{1:", "}", "1")),
            ("calls", nested("f(", ")", "1")),
            ("globs", nested("glob([", "])", "1")),
            ("globs in lists", nested("[glob(", ")]", "1")),
            ("doubled constants", doubling),
            ("constants in constants", deepening),
            ("a sum", format!("f(x = {}1)", fill("1+"))),
            ("a sum of lists", format!("f(x = {}[])", fill("[1]+"))),
            ("a sum of unread", format!("f(x = {}[])", fill("X+"))),
            ("members", format!("f(x = a{})", fill(".a"))),
            ("statements", fill("f()\n")),
            ("commas", format!("f(x = [{}])", fill(","))),
            ("minuses", format!("f(x = {}1)", fill("-"))),
            ("escapes", format!("f(x = \"{}\")", fill("\\\\"))),
            ("quotes", fill("''")),
            ("a name", format!("f(x = {})", fill("a"))),
            ("a use of a long constant", format!("A = \"{}\"\nf(x = [{}])", fill("a").split_at(half).0, "A,".repeat(half / 4))),
        ] {
            assert!(text.len() <= MAX_BYTES, "{what}: {}", text.len());
            let f = file(&text);
            assert!(!f.calls.is_empty() || what == "quotes", "{what}");
            assert!(f.calls.iter().flat_map(|c| &c.arguments).map(|a| a.value.to_string().len()).sum::<usize>() < 16 * MAX_BYTES, "{what}");
        }
    });
    // Constants in constants lie no deeper than a list may.
    let through = |n: usize| value_after(&(1..n).fold("Z0 = []".to_string(), |all, n| format!("{all}\nZ{n} = [Z{}]", n - 1)), &format!("Z{}", n - 1));
    assert_eq!((through(MAX_NESTING).unread(), through(MAX_NESTING + 2).unread().is_some()), (None, true));
    let deep = |n: usize| value(&format!("{}{}", "[".repeat(n), "]".repeat(n)));
    assert_eq!((deep(MAX_NESTING).unread(), deep(MAX_NESTING + 1).unread().is_some()), (None, true));
}

// Whatever is cut off or put in, the file is read or refused.
#[test]
fn a_mangled_file_never_ends_the_reader() {
    let text = "load(\"@r//b:r.bzl\", l = \"x\")\nA = ['é', r\"\\\"\", \"\"\"a\\\n\"\"\"] + glob([\"a\"])\nl(\"n\", *A, **{\"a\": -1}, b = (A, 0x1f), c = [i for i in A])\n";
    let marks = ["", "\"", "'''", "\\", "(", ")", "[", "}", "=", "+", ",", ":", ".", "#", "\n", "for", "-", "**", "0x", "é", "lambda", "b\"", "glob("];
    let places: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    let mut read_whole = 0;
    for (n, at) in places.iter().enumerate() {
        for mark in marks {
            for to in [*at, places[(n + 3).min(places.len() - 1)], text.len()] {
                read_whole += usize::from(read(format!("{}{mark}{}", &text[..*at], &text[to..]).as_bytes()).is_ok());
            }
        }
    }
    assert!(read_whole > 500, "{read_whole}");
}
