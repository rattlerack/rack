---
title: Write an HTTP server in Rattle
description: A small HTTP server in Rattle with the standard library alone. It reads a request with a limit and a timeout, picks an answer by its path, and handles each request without a panic, which is proved.
order: 9
---

This guide makes a small HTTP server with the standard library, and has it proved that the code which handles a request cannot panic. It assumes [rack](install-rack.md).

## Make the program

```sh
rack init hello_web --kind bin
cd hello_web
```

Put this in `src/main.rt`:

```rattle
//! A small HTTP server.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// The most bytes that the head of a request may have.
const LIMIT: usize = 8192;

/// The method and the path of a request, from its first line.
#[never_panics]
fn request(head: &[u8]) -> Option<(&str, &str)> {
    let (line, _) = std::str::from_utf8(head).ok()?.split_once("\r\n")?;
    let (method, rest) = line.split_once(" ")?;
    let (path, version) = rest.split_once(" ")?;
    if version.starts_with("HTTP/1.") { Some((method, path)) } else { None }
}

/// The status and the text to answer with.
#[never_panics]
fn answer(request: Option<(&str, &str)>) -> (&'static str, String) {
    match request {
        None => ("400 Bad Request", String::from("not a request\n")),
        Some(("GET", "/")) => ("200 OK", String::from("Hello from Rattle\n")),
        Some(("GET", path)) => match path.strip_prefix("/hello/") {
            Some(name) => ("200 OK", format!("Hello, {}\n", name)),
            None => ("404 Not Found", String::from("nothing here\n")),
        },
        Some(_) => ("405 Method Not Allowed", String::from("GET only\n")),
    }
}

/// Whether the empty line that ends the head of a request is there.
#[never_panics]
fn has_end(head: &[u8]) -> bool {
    head.windows(4).any(|part| part == b"\r\n\r\n")
}

/// Reads until the head of a request is there, or the limit is reached.
#[never_panics]
#[unconfined]
fn read_head(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let mut buffer = [0; 1024];
    while head.len() < LIMIT && !has_end(&head) {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        head.extend_from_slice(&buffer[..count]);
    }
    Ok(head)
}

#[never_panics]
#[unconfined]
fn serve(mut stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let head = read_head(&mut stream)?;
    let (status, text) = answer(request(&head));
    let start = format!(
        "HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nAllow: GET\r\nConnection: close\r\n\r\n",
        status,
        text.len(),
    );
    stream.write_all(start.as_bytes())?;
    stream.write_all(text.as_bytes())
}

#[unconfined]
fn main() -> u8 {
    let listener = match TcpListener::bind("127.0.0.1:8080") {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("hello_web: {}", error);
            return 1;
        }
    };
    eprintln!("on http://127.0.0.1:8080");
    loop {
        let served = match listener.accept() {
            Ok((stream, _)) => serve(stream),
            Err(error) => Err(error),
        };
        if let Err(error) = served {
            eprintln!("hello_web: {}", error);
        }
    }
}

#[test]
fn answers_by_the_path() {
    let head = b"GET /hello/Ada HTTP/1.1\r\nHost: localhost\r\n\r\n";
    assert!(request(head) == Some(("GET", "/hello/Ada")));
    assert!(answer(request(head)).1 == "Hello, Ada\n");
    assert!(answer(request(b"GET /x HTTP/1.1\r\n\r\n")).0 == "404 Not Found");
    assert!(answer(request(b"\xff\r\n")).0 == "400 Bad Request");
}
```

## Run it

```sh
rack lock
rack test
rack build
"$(rack path)"
```

Start the program itself, as here, and not with `rack run`, which gives a program no network. In another terminal:

```sh
curl -i http://127.0.0.1:8080/hello/Ada
```

```text
HTTP/1.1 200 OK
Content-Type: text/plain; charset=utf-8
Content-Length: 11
Allow: GET
Connection: close

Hello, Ada
```

Ctrl+C stops the server.

## What is proved, and what is not

Each function that handles a request is marked `#[never_panics]`: whatever bytes a client sends, it does not panic, and the build fails if it could. `main` has no such
mark, since `eprintln!` panics when nothing can be written to the error output.

That a path gets the right answer is what the test says. To have that proved too, give `answer` [a contract](../reference/cheatsheet.md#contracts).

## What keeps a client from holding it up

- **A limit**: the head of a request may have about `LIMIT` bytes. The server reads no more than that, and closes the connection, so memory stays small.
- **A timeout**: a client that sends nothing for five seconds is dropped.
- **One at a time**: the server answers its clients in turn, so a slow one makes the others wait. To answer several at once, give each to a thread, with
  `std::thread::spawn(move || serve(stream))`, and limit how many there are.

It speaks plain HTTP and listens on this machine alone. To put it on the internet, have a web server such as nginx or Caddy in front, which speaks HTTPS and
handles slow clients.

## Go on from here

- Answer with JSON: [Read and write JSON](read-and-write-json.md) has the crate and the calls. Change the `Content-Type` to `application/json`.
- Read a file for an answer: [Read files and arguments](read-files-and-arguments.md). Never join a path from a request to a folder without refusing `..` in it.
- Ready-made parts are in [the list of crates](https://rattlerack.com/cans), under "HTTP, URLs and networks".
