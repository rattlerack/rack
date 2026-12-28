---
title: Read and write JSON in Rattle
description: Parse a JSON text in a Rattle program, take values from it, refuse what does not fit, and write JSON, with the crate jaws.
order: 5
---

This guide takes values out of a JSON text and writes one, with the crate [jaws](https://rattlerack.com/cans/jaws). It assumes
[rack](install-rack.md) and a project; `rack init prices --kind bin` makes one.

## Add the crate

```sh
rack add jaws@0.4.395
rack lock
```

## Read values

`jaws::parse` takes the bytes of a text and gives a document, or an error that says where the text stops being JSON. This program adds up the
prices of an order. Put it in `src/main.rt`:

```rattle
//! Adds up the prices of an order, and writes the answer as JSON.

/// The sum of the numbers under "prices", or None if there are none, one is no whole number, or the sum is too large.
fn total(text: &[u8]) -> Result<Option<u64>, jaws::JsonError> {
    let document = jaws::parse(text)?;
    let Some(prices) = document.root().get("prices") else {
        return Ok(None);
    };
    let mut sum: u64 = 0;
    for price in prices.elements() {
        let Some(price) = price.as_u64() else {
            return Ok(None);
        };
        let Some(more) = sum.checked_add(price) else {
            return Ok(None);
        };
        sum = more;
    }
    Ok(Some(sum))
}

/// {"ok":true,"total":...}
fn answer(total: u64) -> Result<String, jaws::JsonError> {
    let mut out = jaws::Writer::new();
    out.begin_object();
    out.name("ok");
    out.bool(true);
    out.name("total");
    out.u64(total);
    out.end_object();
    Ok(out.finish()?.into_string())
}

#[unconfined]
fn main() -> u8 {
    match total(b"{\"prices\": [250, 1200, 75]}") {
        Ok(Some(sum)) => match answer(sum) {
            Ok(text) => {
                println!("{}", text);
                0
            }
            Err(_) => 1,
        },
        _ => 1,
    }
}

#[test]
fn adds_up_whole_numbers_alone() {
    assert!(total(b"{\"prices\": [1, 2]}").unwrap() == Some(3));
    assert!(total(b"{\"prices\": [1.5]}").unwrap() == None);
    assert!(total(b"{}").unwrap() == None);
}
```

What `total` uses:

| To | Call |
|---|---|
| Find a member of an object | `get("prices")`, which is `None` when there is no such name |
| Go through an array, or the members of an object | `elements()`, `members()` |
| Take a value as what you need | `as_str()`, `as_u64()`, `as_i64()`, `as_f64()`, `as_bool()`, each `None` when the value is of another kind |

The sum goes through `checked_add`, since a plain `+` on numbers from outside could overflow, and Rattle refuses to build that.

## Write JSON

`answer` writes piece by piece: a name before each member's value, and an end for each beginning. The `Writer` puts the commas and escapes the strings.
`Writer::indented(2)` in place of `new` puts each member on a line of its own.

`finish` gives the text, or an error if the pieces make no JSON value, such as a value without its name.

## Try it

```sh
rack test
rack run
```

```text
{"ok":true,"total":1525}
```

## Say what was wrong

A `JsonError` prints as a sentence with the byte where the text goes wrong. In a program that reads a file of settings,
`eprintln!("settings.json: {}", error)` says of `{"host": "example.org",}`:

```text
settings.json: unexpected byte at byte 23
```

[Read files and arguments](read-files-and-arguments.md) has the part that reads the file.

A text from a stranger can be large or deep. `jaws::Options::new().max_values(10000).parse(text)` refuses one with more values than that; nesting is limited to 128
unless you say otherwise.

## What is proved

The build proves that your own code never overflows and never reads out of bounds. Of jaws it is proved that no text makes it panic, and that strings are read as
RFC 8259 says; that it reads arrays, objects and numbers as they are meant is tested. [Its page](https://rattlerack.com/cans/jaws) has the whole list.
