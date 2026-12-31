---
title: Install files with a Rattle program
description: Have a build script leave a C program, fonts or other files, and install them together with your Rattle programs by rack install.
order: 20
---

This guide is for a program that does not run by itself: it starts another program, or reads files of its own. The example is a viewer. Its command is
written in C, and starts one of two Rattle programs, which read fonts. [The reference](../reference/cli.md#files-beside-an-installed-program) has every rule.

## Put the Rattle programs into one package

Each file in `src/bin/`, and each folder there with a `main.rt`, is a program. `rack.toml` needs no line for them:

```text
viewer/
  rack.toml
  build.rt
  c/launcher.c
  fonts/plain.ttf
  src/bin/page/main.rt
  src/bin/page/proofs/Lib.antt
  src/bin/page/specs/
  src/bin/decoder.rt
```

A program whose contracts or calls ask for a proof needs the file `proofs/Lib.antt` that `rack init` writes for `src/main.rt`: move it to the program's own folder. It names the tactic that answers
the simple goals.

## Have the build script leave the rest

`rack` gives the [build script](write-a-build-script.md) an empty folder, `RACK_INSTALL_DIR`. Everything that is in it when the script ends is installed beside the programs:

```rust
#![dialect(Rust)]
use process::Command;
use std::{env, fs};

fn main() {
    let to = env::var("RACK_INSTALL_DIR").unwrap();
    let command = format!("{to}/viewer");
    let made = Command::new("cc").args(["-O2", "c/launcher.c", "-o", command.as_str()]).status();
    match made {
        Ok(status) if status.success() => {}
        _ => println!("cargo::error=viewer needs a C compiler: install gcc"),
    }
    fs::create_dir(format!("{to}/fonts")).unwrap();
    fs::copy("fonts/plain.ttf", format!("{to}/fonts/plain.ttf")).unwrap();
    println!("cargo::rerun-if-changed=c");
    println!("cargo::rerun-if-changed=fonts");
}
```

The installed folder then has `viewer`, `page`, `decoder` and `fonts/plain.ttf`. The file with the package's name, `viewer`, is the command. If the script left none
of that name, `page` and `decoder` would both be commands.

A tool that the script needs, or a file that it downloads, is its own affair: it says what is missing by `cargo::error=`, and compares the digest of what it downloads.

## Find the other files

A command is started by a link, so it has to ask the system where it really lies. In C on Linux:

```c
char path[4096];
ssize_t length = readlink("/proc/self/exe", path, sizeof path - 1);
if (length > 0) path[length] = '\0';
```

On a Mac there is no `/proc`: `_NSGetExecutablePath` of `<mach-o/dyld.h>` gives the path that the command was started by, and `realpath` of that the one where it lies.

The others are in the folder of that path. Do not look for them on `PATH`, and do not write a path into the program: the folder is another for each version.

## Install it

In the project's folder:

```sh
rack lock
rack install --path .
```

rack names the programs that are not Rattle's, since nothing is proved of them. A newer version takes the place of the whole folder, and
`rack uninstall viewer` removes it.

Once the package is [in the registry](publish-a-can.md), anyone installs all of it by its name, `rack install viewer`: their computer builds the programs and runs the build script.
