---
title: Read files and arguments in a Rattle program
description: Write a small command-line program in Rattle that takes a file's name, reads the file, says what went wrong, and has its core proved.
order: 7
---

This guide writes a command-line program: it takes the name of a file, reads it, and prints how many lines it has. It assumes
[rack](install-rack.md). Make the project:

```sh
rack init lines --kind bin
cd lines
```

## Keep the part that is proved apart

A function that reads files, prints or exits is marked `#[unconfined]`, and the build proves of it that it is memory safe, and not what it prints. So let `main` only
fetch and print, and put what the program works out in a function with a contract. Put this in `src/main.rt`:

```rattle
//! Prints how many lines a file has.

/// How many of `items` are `wanted`.
#[total]
fn count(items: &[u8], wanted: u8) -> usize
    ensures { result ≡ specs.count wanted items.now }
    ensures bound { result ≤ length items.now }
{
    let mut found = 0;
    for &x in items {
        if x == wanted {
            found += 1;
        }
    }
    found
}

#[unconfined]
fn main() -> u8 {
    let mut arguments = std::env::args();
    arguments.next();
    let Some(path) = arguments.next() else {
        eprintln!("usage: lines FILE");
        return 2;
    };
    match std::fs::read(&path) {
        Ok(bytes) => {
            println!("{}", count(&bytes, b'\n'));
            0
        }
        Err(error) => {
            eprintln!("lines: {}: {}", path, error);
            1
        }
    }
}

#[test]
fn counts_the_ends_of_lines() {
    assert!(count(b"one\ntwo\n", b'\n') == 2);
    assert!(count(b"", b'\n') == 0);
}
```

`count` is the function of [the example with a loop](../tutorials/examples.md#a-loop-with-an-invariant), which explains its specification and its invariant.
Put the first in `specs/Lib.antt`:

```antt
-- What the program's contracts say, in AnTT.

from Prim.Native.Nat use ℕ, ◌+◌
from RattleGenerated.Prelude use List, [], ◌∷◌, cond, eqb

abbrev pub count : ℕ → List ℕ → ℕ
count _ [] = 0
count wanted (x ∷ rest) = cond (eqb x wanted) 1 0 + count wanted rest
```

And the second in `proofs/Invariants.antt`:

```antt
from RattleGenerated.Prelude use ThisTarget

mod invariants ⦃this_target : ThisTarget⦄ where

from Rattle.lines.crate.given use count-given
from Rattle.lines.specs use count as occurrences
from RattleGenerated.Prelude use length, ◌+◌, ◌≡◌, ◌≤◌

abbrev pub count {𝓁} : count-given {𝓁, _}
count = record {
  loop-x = λ now. (now.found + occurrences now.wanted now.x-iterator ≡ occurrences now.wanted now.items.now) × (now.found + length now.x-iterator ≤ length now.items.now);
}
```

## Run it on your files

```sh
rack lock
rack test
rack build
printf 'one\ntwo\nthree\n' > poem.txt
"$(rack path)" poem.txt
```

It prints `3`. Start the program itself, as here, and not with `rack run`: that runs it in [a sandbox](../explanation/trust-and-proofs.md#why-builds-are-confined) with
none of your files, where it says `No such file or directory`.

What `main` returns is the program's exit status, so a script can tell what happened:

| You start | It prints | Status |
|---|---|---|
| `"$(rack path)" poem.txt` | `3` | 0 |
| `"$(rack path)"` | `usage: lines FILE` | 2 |
| `"$(rack path)" nothing.txt` | `lines: nothing.txt: No such file or directory (os error 2)` | 1 |

## Other things to read and write

| To | Use |
|---|---|
| Read a file as text | `std::fs::read_to_string(&path)`, an error if it is not UTF-8 |
| Write a file, in place of what is there | `std::fs::write(&path, text)` |
| Take an argument that may not be UTF-8 | `std::env::args_os()` |
| Read a variable of the environment | `std::env::var("HOME")`, an error if there is none |
| Print an error | `eprintln!`, which goes to standard error |

## Next

- [Read and write JSON](read-and-write-json.md), such as a file of settings
- [Install a program written in Rattle](install-a-program.md), and [publish](publish-a-can.md) yours for others to install
