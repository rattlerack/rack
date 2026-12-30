---
title: Install several programs and files as one
description: Say in rack.toml which programs, files and downloads belong to a program, and install them together with rack install.
order: 19
---

This guide is for a program that does not run by itself: it starts another program, or reads files of its own. The example is a viewer. Its command is
written in C, which starts one Rattle program, `viewer`, and another, `decoder`, and reads fonts. [The
reference](../reference/cli.md#a-program-of-several-programs-and-files) has every rule.

## Put the Rattle programs into one workspace

Each Rattle program is a project of kind `bin`, and [a member of one workspace](use-a-workspace.md). The one with the name that people type names the others in its
`rack.toml`, each at exactly the version that its folder has:

```toml
[programs]
decoder = "=0.1.0"
```

## Have a build script make the rest

A [build script](write-a-build-script.md) can compile a program that is not Rattle's. It leaves it in `OUT_DIR`:

```rust
#![dialect(Rust)]
use process::Command;
use std::env;

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let gcc = format!("{}/gcc-15/bin/gcc", env::var("RACK_DOWNLOAD_COMPILER").unwrap());
    let program = format!("{out}/launcher");
    let made = Command::new(gcc.as_str()).args(["-O2", "-static", "c/launcher.c", "-o", program.as_str()]).status();
    assert!(made.unwrap().success());
    println!("cargo::rerun-if-changed=c/launcher.c");
}
```

## Pin the tools that it uses

If the computer's own compiler will not do, name the one that does, with its SHA-256:

```toml
[downloads.compiler]
url = "https://example.org/gcc-15.tar.xz"
sha256 = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"
license = "GPL-3.0-or-later"
unpack = true
system = "linux"
```

rack fetches it before the script runs, and refuses it if its SHA-256 is another, before anything of it is unpacked or started. The script finds its
folder in `RACK_DOWNLOAD_COMPILER`. What the script takes from the computer itself, such as `make`, goes in `tools` of
[the table `host`](../reference/cli.md#what-a-program-needs-of-the-computer): rack then says what is missing before it builds.

## Say what is installed where

The table `files` is the whole installed folder. Each line has a path there, and where the file or folder comes from:

```toml
[files]
"viewer" = "script:launcher"
"libexec/viewer" = "program:viewer"
"libexec/decoder" = "program:decoder"
"share/fonts" = "fonts"
```

The file with the project's own name, `viewer` here, is the command.

## Find the other files

The command is started by a link, so it has to ask the system where it really lies. In C on Linux:

```c
char path[4096];
ssize_t length = readlink("/proc/self/exe", path, sizeof path - 1);
if (length > 0) path[length] = '\0';
```

The folder of that path has the others, as `files` lays them out. Do not look for them on `PATH`, and do not write a path into the program: the folder is
another for each version.

## Install it

In the project's folder:

```sh
rack lock
rack install --path .
```

rack names the programs that are not Rattle's, since nothing is proved of them. A newer version takes the place of the whole folder, and
`rack uninstall viewer` removes it.

Such a program can be installed from its project, and cannot be [published](publish-a-can.md).
