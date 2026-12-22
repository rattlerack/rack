//! rack's tests of strict JSON and its canonical form.

use crate::json::MAX_DEPTH;
use crate::*;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// RFC 8785 section 3.2.2's input, canonicalized as section 3.2.3 shows and as section 3.2.4
// gives in bytes.
#[test]
fn canonical_rfc8785_example() {
    let input = r#"{
       "numbers": [333333333.33333329, 1E30, 4.50,
                   2e-3, 0.000000000000000000000000001],
       "string": "\u20ac$\u000F\u000aA'\u0042\u0022\u005c\\\"\/",
       "literals": [null, true, false]
     }"#;
    let want = r#"{"literals":[null,true,false],"numbers":[333333333.3333333,1e+30,4.5,0.002,1e-27],"string":"€$\u000f\nA'B\"\\\\\"/"}"#;
    let want_hex: String = "
     7b 22 6c 69 74 65 72 61 6c 73 22 3a 5b 6e 75 6c 6c 2c 74 72
     75 65 2c 66 61 6c 73 65 5d 2c 22 6e 75 6d 62 65 72 73 22 3a
     5b 33 33 33 33 33 33 33 33 33 2e 33 33 33 33 33 33 33 2c 31
     65 2b 33 30 2c 34 2e 35 2c 30 2e 30 30 32 2c 31 65 2d 32 37
     5d 2c 22 73 74 72 69 6e 67 22 3a 22 e2 82 ac 24 5c 75 30 30
     30 66 5c 6e 41 27 42 5c 22 5c 5c 5c 5c 5c 22 2f 22 7d"
        .split_whitespace()
        .collect();
    let got = canonical_bytes(input.as_bytes(), Mode::IJson, 0).unwrap();
    assert_eq!(String::from_utf8(got.clone()).unwrap(), want);
    assert_eq!(hex(&got), want_hex);
}

// RFC 8785 section 3.2.3's sorting test: names are ordered by UTF-16 code units.
#[test]
fn canonical_rfc8785_sorting() {
    let input = r#"{
       "\u20ac": "Euro Sign",
       "\r": "Carriage Return",
       "\ufb33": "Hebrew Letter Dalet With Dagesh",
       "1": "One",
       "\ud83d\ude00": "Emoji: Grinning Face",
       "\u0080": "Control",
       "\u00f6": "Latin Small Letter O With Diaeresis"
     }"#;
    let order = [
        "Carriage Return",
        "One",
        "Control",
        "Latin Small Letter O With Diaeresis",
        "Euro Sign",
        "Emoji: Grinning Face",
        "Hebrew Letter Dalet With Dagesh",
    ];
    let got = canonical_bytes(input.as_bytes(), Mode::IJson, 0).unwrap();
    let Value::Object(members) = parse(&got, Mode::IJson, 0).unwrap() else { panic!("not an object") };
    let values: Vec<Value> = members.into_iter().map(|m| m.value).collect();
    let want: Vec<Value> = order.iter().map(|s| Value::str(*s)).collect();
    assert_eq!(values, want);
}

// RFC 8785 appendix B: ECMAScript-compatible number serialization samples.
#[test]
fn format_number_rfc8785_appendix_b() {
    let samples = [
        ("0000000000000000", "0"),
        ("8000000000000000", "0"),
        ("0000000000000001", "5e-324"),
        ("8000000000000001", "-5e-324"),
        ("7fefffffffffffff", "1.7976931348623157e+308"),
        ("ffefffffffffffff", "-1.7976931348623157e+308"),
        ("4340000000000000", "9007199254740992"),
        ("c340000000000000", "-9007199254740992"),
        ("4430000000000000", "295147905179352830000"),
        ("44b52d02c7e14af5", "9.999999999999997e+22"),
        ("44b52d02c7e14af6", "1e+23"),
        ("44b52d02c7e14af7", "1.0000000000000001e+23"),
        ("444b1ae4d6e2ef4e", "999999999999999700000"),
        ("444b1ae4d6e2ef4f", "999999999999999900000"),
        ("444b1ae4d6e2ef50", "1e+21"),
        ("3eb0c6f7a0b5ed8c", "9.999999999999997e-7"),
        ("3eb0c6f7a0b5ed8d", "0.000001"),
        ("41b3de4355555553", "333333333.3333332"),
        ("41b3de4355555554", "333333333.33333325"),
        ("41b3de4355555555", "333333333.3333333"),
        ("41b3de4355555556", "333333333.3333334"),
        ("41b3de4355555557", "333333333.33333343"),
        ("becbf647612f3696", "-0.0000033333333333333333"),
        ("43143ff3c1cb0959", "1424953923781206.2"),
    ];
    for (ieee, want) in samples {
        let f = f64::from_bits(u64::from_str_radix(ieee, 16).unwrap());
        assert_eq!(format_number(f).unwrap(), want, "{ieee}");
    }
    // NaN and Infinity, the table's empty rows, must be refused.
    for ieee in ["7fffffffffffffff", "7ff0000000000000", "fff0000000000000"] {
        let f = f64::from_bits(u64::from_str_radix(ieee, 16).unwrap());
        assert_eq!(format_number(f), Err(Error::NotFinite), "{ieee}");
    }
}

#[test]
fn canonical_escapes_control_characters() {
    let got = canonical_bytes(br#""\u0000\u0001\u001f\b\t\n\f\r\u007f\u2028/""#, Mode::IJson, 0).unwrap();
    assert_eq!(String::from_utf8(got).unwrap(), "\"\\u0000\\u0001\\u001f\\b\\t\\n\\f\\r\u{7f}\u{2028}/\"");
}

#[test]
fn canonical_is_idempotent_and_strict_integers() {
    let input = br#"{"b": [1, -2, 9007199254740991, -9007199254740991, 0], "a": {"z": null, "y": "x"}}"#;
    let once = canonical_bytes(input, Mode::Strict, 0).unwrap();
    assert_eq!(String::from_utf8(once.clone()).unwrap(), r#"{"a":{"y":"x","z":null},"b":[1,-2,9007199254740991,-9007199254740991,0]}"#);
    assert_eq!(canonical_bytes(&once, Mode::Strict, 0).unwrap(), once, "not idempotent");
}

// Malformed and rejected input: RFC 8785 requires refusing lone surrogates and duplicate names;
// rack's strict JSON also refuses every non-integer and every integer outside ±(2^53-1).
#[test]
fn parse_rejects_malformed() {
    let cases: &[(&str, &[u8], Mode)] = &[
        ("duplicate name", br#"{"a":1,"a":2}"#, Mode::IJson),
        ("duplicate name by escape", br#"{"a":1,"\u0061":2}"#, Mode::Strict),
        ("nested duplicate", br#"{"x":{"k":1,"k":1}}"#, Mode::Strict),
        ("lone high surrogate", br#""\ud800""#, Mode::IJson),
        ("lone low surrogate", br#""\udc00""#, Mode::IJson),
        ("high then non-low", br#""\ud800\u0041""#, Mode::IJson),
        ("high then text", br#""\ud83dx""#, Mode::IJson),
        ("invalid UTF-8", b"\"\xff\"", Mode::IJson),
        ("overlong UTF-8", b"\"\xc0\xaf\"", Mode::IJson),
        ("encoded surrogate in UTF-8", b"\"\xed\xa0\x80\"", Mode::IJson),
        ("byte order mark", b"\xef\xbb\xbf{}", Mode::IJson),
        ("unescaped control", b"\"a\x01b\"", Mode::IJson),
        ("invalid escape", br#""\x41""#, Mode::IJson),
        ("leading zero", b"01", Mode::IJson),
        ("bare fraction", b".5", Mode::IJson),
        ("missing exponent digit", b"1e", Mode::IJson),
        ("plus sign", b"+1", Mode::IJson),
        ("overflow", b"1e400", Mode::IJson),
        ("NaN literal", b"NaN", Mode::IJson),
        ("trailing comma array", b"[1,]", Mode::IJson),
        ("trailing comma object", br#"{"a":1,}"#, Mode::IJson),
        ("trailing data", b"{} {}", Mode::IJson),
        ("empty", b"", Mode::IJson),
        ("unterminated", br#""abc"#, Mode::IJson),
        ("single quotes", b"'a'", Mode::IJson),
        ("strict fraction", b"1.0", Mode::Strict),
        ("strict exponent", b"1e2", Mode::Strict),
        ("strict float in object", br#"{"n":0.5}"#, Mode::Strict),
        ("strict minus zero", b"-0", Mode::Strict),
        ("strict above safe", b"9007199254740992", Mode::Strict),
        ("strict below safe", b"-9007199254740992", Mode::Strict),
        ("strict huge", b"123456789012345678901234567890", Mode::Strict),
    ];
    for (name, input, mode) in cases {
        assert!(parse(input, *mode, 0).is_err(), "{name}: {:?} parsed as {:?}", String::from_utf8_lossy(input), parse(input, *mode, 0));
    }
}

#[test]
fn parse_rejects_deep_nesting() {
    let deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
    assert!(parse(deep.as_bytes(), Mode::Strict, 0).is_err(), "nesting deeper than the limit parsed");
    let ok = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
    parse(ok.as_bytes(), Mode::Strict, 0).expect("nesting at the limit");
}

#[test]
fn parse_enforces_size_limit() {
    assert_eq!(parse(br#""abcdef""#, Mode::Strict, 4), Err(Error::TooLarge { size: 8, limit: 4 }));
    parse(br#""ab""#, Mode::Strict, 4).expect("within the limit");
}

#[test]
fn parse_decodes_surrogate_pairs() {
    assert_eq!(parse(br#""\ud83d\ude00\u00e9""#, Mode::Strict, 0).unwrap(), Value::str("😀é"));
}

// The json fuzz target's seeds: any input either fails to parse or has a canonical
// form that parses back to itself.
#[test]
fn parse_seeds_canonicalize_stably() {
    let seeds: &[&[u8]] = &[
        br#"{"b":[1,-2,9007199254740991],"a":{"z":null,"y":"x\u00e9\ud83d\ude00"}}"#,
        br#"{"a":1,"a":2}"#,
        br#""\ud800""#,
        b"1.5",
        b"[[[[]]]]",
        b"\"\xff\"",
        br#"{"\u0000":"\b\f\n\r\t"}"#,
    ];
    for seed in seeds {
        for mode in [Mode::Strict, Mode::IJson] {
            let Ok(v) = parse(seed, mode, 1 << 20) else { continue };
            let once = canonical(&v).expect("parsed but cannot canonicalize");
            let twice = canonical_bytes(&once, mode, 0).expect("canonical form does not parse");
            assert_eq!(once, twice, "canonical form is not stable");
        }
    }
}

// The uri fuzz target's seeds: an accepted URL is https, has a host, carries no user
// information or fragment, and a release URL also has no port and no query.
#[test]
fn https_url_seeds() {
    for seed in [
        "https://releases.example.org/p/release/1.0.0/f.tar.gz",
        "https://example.org/x?y=1",
        "http://example.org",
        "https://user@host/",
        "https://h/#f",
        "https:///x",
        "https://h:8443/x",
        "javascript:alert(1)",
    ] {
        if let Ok(u) = parse_https_url(seed) {
            assert!(u.scheme == "https" && !u.hostname().is_empty() && !u.has_user && u.fragment.is_empty(), "accepted {seed:?} as {u:?}");
        }
        if let Ok(u) = parse_release_url(seed) {
            assert!(u.host == u.hostname() && u.raw_query.is_empty(), "accepted release URL {seed:?}");
        }
    }
    assert!(parse_https_url("https://example.org/x?y=1").is_ok());
    assert!(parse_https_url("https://h:8443/x").is_ok());
    for refused in ["http://example.org", "https://user@host/", "https://h/#f", "https:///x", "javascript:alert(1)"] {
        assert!(parse_https_url(refused).is_err(), "{refused} accepted");
    }
}
