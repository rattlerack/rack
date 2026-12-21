//! RFC 8785, the JSON Canonicalization Scheme.

use crate::json::{Mode, Value, parse};
use crate::Error;

/// The RFC 8785 form of `v`: no whitespace, object members sorted by the UTF-16 code units of
/// their names, strings escaped as ECMAScript's `JSON.stringify` escapes them, and numbers
/// serialized as ECMAScript's `Number.prototype.toString` does.
pub fn canonical(v: &Value) -> Result<Vec<u8>, Error> {
    let mut out = String::new();
    write_canonical(&mut out, v)?;
    Ok(out.into_bytes())
}

/// Parses `data` in `mode` and returns its canonical form.
pub fn canonical_bytes(data: &[u8], mode: Mode, limit: usize) -> Result<Vec<u8>, Error> {
    canonical(&parse(data, mode, limit)?)
}

fn write_canonical(out: &mut String, v: &Value) -> Result<(), Error> {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(f) => out.push_str(&format_number(*f)?),
        Value::String(s) => write_string(out, s),
        Value::Array(elements) => {
            out.push('[');
            for (i, e) in elements.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(out, e)?;
            }
            out.push(']');
        }
        Value::Object(members) => {
            let keys: Vec<Vec<u16>> = members.iter().map(|m| m.name.encode_utf16().collect()).collect();
            let mut order: Vec<usize> = (0..members.len()).collect();
            // A stable sort, by UTF-16 code units: Vec<u16>'s order is lexicographic.
            order.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
            out.push('{');
            for (n, &i) in order.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                write_string(out, &members[i].name);
                out.push(':');
                write_canonical(out, &members[i].value)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for r in s.chars() {
        match r {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            r if (r as u32) < 0x20 => {
                let b = r as u32 as usize;
                out.push_str("\\u00");
                out.push(HEX_DIGITS[b >> 4] as char);
                out.push(HEX_DIGITS[b & 0xF] as char);
            }
            r => out.push(r),
        }
    }
    out.push('"');
}

/// Serializes `f` as ECMAScript's `Number::toString` does (ECMA-262 section 7.1.12.1, with its
/// Note 2), which RFC 8785 requires: the shortest decimal that reads back as `f`, in plain
/// notation for exponents from -7 to 21 and in exponential notation otherwise. Minus zero is
/// "0".
pub fn format_number(f: f64) -> Result<String, Error> {
    if !f.is_finite() {
        return Err(Error::NotFinite);
    }
    if f == 0.0 {
        return Ok("0".into());
    }
    let (sign, f) = if f < 0.0 { ("-", -f) } else { ("", f) };
    // The shortest round-tripping digits d1.d2...dk and exponent e, with the decimal point
    // after the n-th digit, n = e + 1. Rust's `{:e}` gives the fewest digits k that read back
    // as f, but when two k-digit decimals do, it may not take the one ECMAScript takes: the
    // closest to f, and of two equally close the one whose last digit is even. That one is f
    // correctly rounded to k digits (`{:.*e}` rounds the exact value, ties to even), whenever
    // it reads back as f.
    let shortest = format!("{f:e}");
    let k = shortest.split_once('e').expect("LowerExp writes an exponent").0.replace('.', "").len();
    let nearest = format!("{:.*e}", k - 1, f);
    let e = if nearest.parse::<f64>() == Ok(f) { nearest } else { shortest };
    let (mantissa, exponent) = e.split_once('e').expect("LowerExp writes an exponent");
    let digits = mantissa.replacen('.', "", 1);
    let exp: i32 = exponent.parse().expect("LowerExp writes an integer exponent");
    let k = digits.len() as i32;
    let n = exp + 1;
    let out = if k <= n && n <= 21 {
        digits.clone() + &"0".repeat((n - k) as usize)
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let exp_sign = if n - 1 < 0 { '-' } else { '+' };
        let magnitude = (n - 1).abs();
        if k == 1 {
            format!("{digits}e{exp_sign}{magnitude}")
        } else {
            format!("{}.{}e{exp_sign}{magnitude}", &digits[..1], &digits[1..])
        }
    };
    Ok(format!("{sign}{out}"))
}
