---
title: Limit a Rattle crate to Linux or macOS
description: Say in a Rattle crate that it is for Linux or macOS alone, or give one crate a part for each system.
order: 19
---

This guide is for a crate that needs something only one system has, or that does one thing differently on each. It assumes
[rack and its toolchain](install-rack.md).

A crate that says nothing is for both systems, unless [a crate that it uses](#when-a-crate-that-you-use-names-one) is for one.

## Limit the whole crate

Name the system at the top of the crate's root file, `src/lib.rt`, or `src/main.rt` in a program:

```rust
//! How long this computer has been on.

#![targets("x86_64-linux")]
#![dialect(Rust)]

use std::fs;

/// The whole seconds since the computer was started, from the file where Linux says it.
pub fn seconds() -> Option<u64> {
    let text = fs::read_to_string("/proc/uptime").ok()?;
    let (whole, _) = text.split_once('.')?;
    whole.parse().ok()
}

#[test]
fn the_computer_is_on() {
    assert!(seconds().is_some());
}
```

It reads a file, so in a project that `rack init uptime --kind lib` made, write `unrestricted` in place of `no_more` in the `allowances` of `specs/Allows.antt`: [what its functions may
do](../reference/registry.md#what-a-cans-functions-may-do) is more than nothing.

| The line | The crate is for |
|---|---|
| `#![targets("x86_64-linux")]` | Linux |
| `#![targets("aarch64-macos")]` | macOS |
| `#![targets("x86_64-linux", "aarch64-macos")]` | both, and it does not build if a crate that it uses leaves one out |
| none | each system that all the crates it uses are for |

rack builds a crate for the computer that it runs on. On a Mac, `rack build` and `rack test` refuse this one: "this crate doesn't support `aarch64-macos`". `rack check` does not
say so.

A program for one system can also say in `rack.toml` [what it needs of the computer](../reference/cli.md#what-a-program-needs-of-the-computer), such as the oldest Linux that will do. That table is no
substitute for the line: `rack build` does not read it.

## When a crate that you use names one

A crate is for no more systems than the crates it uses. This program names none, and is for Linux alone, since `uptime`, the crate above, is:

```rust
//! Prints how long this computer has been on.

#![dialect(Rust)]

fn main() {
    match uptime::seconds() {
        Some(seconds) => println!("{seconds} seconds"),
        None => println!("unknown"),
    }
}
```

If it says that it is for both, with `#![targets("x86_64-linux", "aarch64-macos")]`, it does not build at all:

```text
error: status does not compile
  error: this crate's dependency `uptime` doesn't support `aarch64-macos`: it supports only `x86_64-linux`
```

So you can put what only Linux has into a crate of its own, and use that in every crate and program that is for Linux. **A crate for both systems cannot use it**, not even
for its Linux part: what `[dependencies]` names is used on each system. Give such a crate a part for each system instead.

## Give a crate a part for each system

In a `.rt` file no condition can ask for the system: `#[cfg(test)]` is the only one there. [A build script](write-a-build-script.md) can. It
picks the source for the system that the crate is built for, and the crate takes that in.

1. Write each system's part in a file of its own, outside `src`. Give both the same functions. This is `systems/linux.rt`:

   ```rust
   /// The bytes in a page of memory.
   #[total]
   pub fn page_size() -> u32
       ensures { result ≡ 4096 }
   {
       4096
   }
   ```

   And this is `systems/macos.rt`:

   ```rust
   /// The bytes in a page of memory.
   #[total]
   pub fn page_size() -> u32
       ensures { result ≡ 16384 }
   {
       16384
   }
   ```

2. Pick one in `build.rt`, beside `rack.toml`. `CARGO_CFG_TARGET_OS` is `linux` or `macos`:

   ```rust
   #![dialect(Rust)]
   use std::{env, fs};

   fn main() {
       let system = env::var("CARGO_CFG_TARGET_OS").unwrap();
       let out = env::var("OUT_DIR").unwrap();
       fs::copy(format!("systems/{system}.rt"), format!("{out}/system.rt")).unwrap();
       println!("cargo::rerun-if-changed=systems");
   }
   ```

3. Take it in, in `src/lib.rt`, and use it as if it stood there:

   ```rust
   //! How many pages of memory hold something.

   include!(concat!(env!("OUT_DIR"), "/system.rt"));

   /// The pages that `bytes` bytes take.
   #[total]
   pub fn pages(bytes: u32) -> u32 {
       let size = page_size();
       if bytes % size == 0 { bytes / size } else { bytes / size + 1 }
   }

   #[test]
   fn counts_pages() {
       assert!(pages(0) == 0);
       assert!(pages(page_size() + 1) == 2);
   }
   ```

4. Run `rack lock`, since the crate has a script now, and then `rack test`.

The part for your system is compiled and proved as the rest of the crate is. **The other part is not even read**, so a mistake or a false contract in it shows only on
the other system: run `rack test` on both before you publish. What the crate's other code relies on has to hold with either part.

## What users of a published crate see

| Your crate is for | Beside its name on [rattlerack.com](https://rattlerack.com/cans) | On Linux | On a Mac |
|---|---|---|---|
| both | a badge for each system, which says whether the registry has checked the proofs there | builds | builds. Until the registry has checked it on macOS, rack [warns that it is not proved there](../explanation/trust-and-proofs.md#a-can-without-published-proofs) |
| Linux alone, by its own line or a crate that it uses | a badge for Linux, and none for macOS | builds | is refused |

The registry checks each crate's proofs and runs its tests on Linux before it publishes it, and on macOS after that, where the crate allows macOS. **So a crate for macOS alone cannot be published.**

On a Mac, `rack add` takes a crate that is for Linux alone, and `rack build`, `rack test` and `rack run` then stop before they build anything:

```text
error: your project uses a can that does not support aarch64-macos. uptime 0.1.0: line 3 of its src/lib.rt names x86_64-linux alone, in #![targets(…)]. Its author has to add "aarch64-macos" to that line, in a new version
```

`rack install` refuses a program in the same way.

## Support the other system later

Add its name to the line, or take the line out, and run `rack test` on that system. Then raise the version and [publish it](publish-a-can.md). A version that is published stays as it is.
