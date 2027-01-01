---
title: Write a build script for a Rattle crate
description: Write Rattle source or compile C before a crate is built, with a build.rt that works as Cargo's build.rs does.
order: 18
---

This guide is for a crate that needs something done before it is compiled, such as a table to be computed or a C library to be compiled. It assumes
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

## Compile C and call it

1. Declare the functions in the crate, in `src/lib.rt`. A contract there is taken on trust: no proof looks at the C code, and one false contract
   voids all that is proved of the program.

   ```rust
   mod ffi {
       unsafe extern "C" {
           #[total]
           pub safe fn crc32(data: &[u8]) -> u32;
       }
   }

   #[total]
   pub fn checksum(data: &[u8]) -> u32 {
       ffi::crc32(data)
   }
   ```

   A slice is two arguments in C: `uint32_t crc32(const uint8_t *data, size_t length)`.

   Nobody proves what C does beside giving its result, so a function that calls it may do anything. If the library has a `specs/Allows.antt`, write
   `unrestricted` there for that function, or the proof stops at a goal that ends in `-effects`.

2. Have `build.rt` compile the C file, `c/crc.c` here, with the computer's own tools:

   ```rust
   #![dialect(Rust)]
   use process::Command;
   use std::env;

   fn run(command: &mut Command) {
       assert!(command.status().unwrap().success());
   }

   fn main() {
       let out = env::var("OUT_DIR").unwrap();
       let compiler = env::var("CC").unwrap_or(String::from("cc"));
       let object = format!("{out}/crc.o");
       run(Command::new(compiler.as_str()).args(["-O2", "-c", "c/crc.c", "-o", object.as_str()]));
       run(Command::new("ar").args(["crs", format!("{out}/libcrc.a").as_str(), object.as_str()]));
       println!("cargo::rustc-link-search=native={out}");
       println!("cargo::rustc-link-lib=static=crc");
       println!("cargo::rerun-if-changed=c/crc.c");
       println!("cargo::rerun-if-env-changed=CC");
   }
   ```

   `process` comes with the toolchain and needs no line. [Any other crate](../reference/cli.md#foreign-code) can use it too, such as a can for build scripts. The script gets [Rattle's other libraries](../reference/cli.md#rattles-libraries), such as
   `alloc`, by `rack lock`.

   On a Mac, `cc` is Apple's: that of Xcode if you selected one, and that of the Command Line Tools otherwise. rack links the program by the Command
   Line Tools in either case, so [they have to be installed](install-rack.md#what-a-mac-needs) beside Xcode too: `xcode-select --install`.

3. Run `rack lock`, and then `rack build`. `rack verify` lists the contracts that the proofs take on trust. [What is proved](../reference/cli.md#foreign-code) is
   less where C calls back into the program, and on a Mac.

## Use a library of the system

Some C libraries are better taken from the computer than compiled anew, such as OpenSSL, which the system keeps up to date. Name the library, and say what to install where it is missing:

```rust
fn has_openssl(compiler: &str, out: &str) -> bool {
    let probe = format!("{out}/probe.c");
    fs::write(probe.as_str(), "#include <openssl/ssl.h>\n").unwrap();
    Command::new(compiler).args(["-fsyntax-only", probe.as_str()]).status().unwrap().success()
}
```

```rust
if !has_openssl(compiler.as_str(), out.as_str()) {
    println!("cargo::error=OpenSSL is not on this computer for compiling: install the package libssl-dev on Ubuntu or Debian");
    return;
}
println!("cargo::rustc-link-lib=dylib=ssl");
println!("cargo::rustc-link-lib=dylib=crypto");
```

- **Say it in the crate's README too**: whoever builds a program over the crate needs the package that has the headers, and whoever runs the program needs the library itself. rack installs neither.
- The linker finds what lies in the system's own folders. For a library elsewhere, print its folder: `cargo::rustc-link-search=native=FOLDER`.
- If the linker does not find a library, rack names it and the script that asked for it.
- `rack can prepare` links a library that calls C even when it has no tests, so a misspelled name is found before you publish.

## Say when it has to run again

Print a line for each file, folder and variable that the script reads:

```rust
println!("cargo::rerun-if-changed=data");
println!("cargo::rerun-if-env-changed=TABLE_SIZE");
```

If it prints none, it runs again when any file of the crate changes.

## Use a can in it

`rack add --build NAME@VERSION` puts the can in `[build-dependencies]`. The script can use it, and the crate itself cannot, unless `[dependencies]` names it
too.

## Share a C library with other crates

If your crate brings a C library that others may need too, give it to them: a program can have the library once.

1. Say which it is in `rack.toml`, above `[dependencies]`, by the name that the linker knows. For libz:

   ```toml
   links = "z"
   ```

2. Say in `build.rt` what others need to compile against it:

   ```rust
   println!("cargo::metadata=include={out}/include");
   ```

3. In a crate that uses yours, and has `[dependencies]` with it, `build.rt` finds that:

   ```rust
   let include = env::var("DEP_Z_INCLUDE").unwrap();
   ```

If `rack lock` says that two crates bring the same library, have all use one of the two. [The reference](../reference/cli.md#one-crate-for-each-c-library) has the rules.

## Leave files for the installed program

A program may need files beside it once it is installed, or another program in C. What the script leaves in the folder `RACK_INSTALL_DIR`, `rack install`
puts beside the program: [Install files with a Rattle program](install-files-with-a-program.md).

## When it fails

Print `cargo::error=` with what is wrong and how to mend it. The build stops, and rack shows the text. A script that panics or ends with another status than 0
stops the build too, and rack shows all that it printed.

## In a can

A crate with a build script can be [published](publish-a-can.md). Its can then holds every file of the crate that git has, for the script to read: all but hidden ones,
`rack.lock` and other crates' folders. A program among them, such as a `configure`, loses its mark as an executable: start it by `sh configure`. Whoever uses the can runs
the script on their computer, so look there for what you need, and say by `cargo::error` what is missing. They do not see a
`cargo::warning` of your can: put what they should know in its description or its README.

The registry runs the script in rack's sandbox, and so does `rack can prepare`, which shows you beforehand what the registry will see:

- **It has no network.** If yours downloads something, take the can `fetch`, which refuses a file with another SHA-256. Build once with a folder for it to keep them in, and prepare with that:

  ```sh
  FETCH_DIR=~/downloads rack build
  rack can prepare --out ~/prepared --downloads ~/downloads
  ```

  Write each address with its SHA-256 in your pull request: the registry gives the script those files and no others.
- **It sees the files of the can and the system's own folders alone.** Your variables are not there: a script that reads `CC` needs a value for when there is none, such as `cc`.
- **It leaves plain files** in `OUT_DIR` and `RACK_INSTALL_DIR`. [The reference](../reference/cli.md#build-scripts) has the bounds.

## Before you build another's project

**As you build, a build script runs with your rights, outside rack's sandbox.** Read the `build.rt` of a project that you do not trust before you build it. VS Code runs
none until you trust the folder.
