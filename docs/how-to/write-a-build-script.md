---
title: Write a build script for a Rattle crate
description: Write Rattle source before a crate is built, with a build.rt that works as Cargo's build.rs does.
order: 18
---

This guide is for a crate that needs something done before it is compiled, such as a table to be computed. It assumes
[rack and its toolchain](install-rack.md). [The reference](../reference/cli.md#build-scripts) has every variable and line, and when a script runs again.

## Write a table before the crate is built

1. Put a `build.rt` beside `rack.toml`. `rack.toml` needs no line for it.

   ```rust
   #![dialect(Rust)]
   use std::{env, fs};

   fn main() {
       let mut text = String::from("pub const SQUARES: [u32; 256] = [\n");
       for n in 0u32..256 {
           text.push_str(&format!("    {},\n", n * n));
       }
       text.push_str("];\n");
       fs::write(format!("{}/squares.rt", env::var("OUT_DIR").unwrap()), text).unwrap();
       println!("cargo::rerun-if-changed=build.rt");
   }
   ```

2. Take the file in where the crate needs it, in `src/lib.rt`. This one form of the path works, and `env!("OUT_DIR")` nowhere else.

   ```rust
   include!(concat!(env!("OUT_DIR"), "/squares.rt"));
   ```

3. Run `rack lock`, since the crate has a script now, and then `rack build`.

What the script writes is compiled and proved as the rest of the crate is, contracts included. The script itself is not proved.

## Say when it has to run again

Print a line for each file, folder and variable that the script reads:

```rust
println!("cargo::rerun-if-changed=data");
println!("cargo::rerun-if-env-changed=TABLE_SIZE");
```

If it prints none, it runs again when any file of the crate changes.

## Use a can in it

`rack add --build NAME@VERSION` puts the can in `[build-dependencies]`. The script can use it, and the crate itself cannot, unless `[dependencies]` names it
too. To start another program, such as a generator, write `use process::Command;`. That crate comes with the toolchain and needs no line.

## When it fails

Print `cargo::error=` with what is wrong and how to mend it. The build stops, and rack shows the text. A script that panics or ends with another status than 0
stops the build too, and rack shows all that it printed.

## Before you build another's project

**A build script runs with your rights, outside rack's sandbox.** Read the `build.rt` of a project that you do not trust before you build it. VS Code runs
none until you trust the folder.
