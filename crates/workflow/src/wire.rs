//! The messages of an editor's protocols on a stream, the language server's and the debugger's: JSON, each after a header that gives its
//! length.

use std::io::{self, BufRead, Read, Write};

use serde_json::Value;

/// The longest message taken: a source file of rack's is far smaller, and a header cannot ask for all memory.
pub const MAX_MESSAGE: usize = 64 << 20;

fn bad(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

/// Reads a message's header, which gives the length of the rest; `None` where the stream ends before it.
fn header(r: &mut impl BufRead) -> io::Result<Option<usize>> {
    let mut length = None;
    let mut first = true;
    loop {
        let mut line = Vec::new();
        r.by_ref().take(4096).read_until(b'\n', &mut line)?;
        if line.is_empty() && first {
            return Ok(None);
        }
        first = false;
        let Some(text) = line.strip_suffix(b"\n").map(|l| l.strip_suffix(b"\r").unwrap_or(l)) else {
            return Err(bad("the stream ended in a message's header, or the header is too long"));
        };
        if text.is_empty() {
            break;
        }
        let text = std::str::from_utf8(text).map_err(|_| bad("a message's header is not text"))?;
        let (name, value) = text.split_once(':').ok_or_else(|| bad(format!("{text:?} is no header of a message")))?;
        if name.eq_ignore_ascii_case("Content-Length") {
            length = Some(value.trim().parse::<usize>().map_err(|_| bad(format!("{value:?} is no length")))?);
        }
    }
    match length {
        None => Err(bad("a message has no Content-Length")),
        Some(n) if n > MAX_MESSAGE => Err(bad(format!("a message of {n} bytes is longer than rack takes"))),
        n => Ok(n),
    }
}

fn parsed(body: &[u8]) -> io::Result<Value> {
    serde_json::from_slice(body).map_err(|e| bad(format!("a message is not JSON: {e}")))
}

/// Takes the first message off what has come of a stream so far, once it is whole.
pub fn take(held: &mut Vec<u8>) -> io::Result<Option<Value>> {
    const END: &[u8] = b"\r\n\r\n";
    let Some(at) = held.windows(END.len()).position(|w| w == END).map(|at| at + END.len()) else { return Ok(None) };
    let Some(length) = header(&mut &held[..at])? else { return Ok(None) };
    if held.len() < at + length {
        return Ok(None);
    }
    let message = parsed(&held[at..at + length])?;
    held.drain(..at + length);
    Ok(Some(message))
}

/// The next message, or `None` where the stream ends between two.
pub fn read(r: &mut impl BufRead) -> io::Result<Option<Value>> {
    let Some(length) = header(r)? else { return Ok(None) };
    let mut body = vec![0; length];
    r.read_exact(&mut body)?;
    parsed(&body).map(Some)
}

pub fn write(w: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = message.to_string();
    write!(w, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn messages_are_read_as_they_were_written() {
        let mut stream = Vec::new();
        let all = [json!({"method": "a", "params": {"text": "x ≤ y\n"}}), json!({"id": 1, "result": null})];
        for m in &all {
            write(&mut stream, m).unwrap();
        }
        let mut r = stream.as_slice();
        assert_eq!(read(&mut r).unwrap().as_ref(), Some(&all[0]));
        assert_eq!(read(&mut r).unwrap().as_ref(), Some(&all[1]));
        assert_eq!(read(&mut r).unwrap(), None);
    }

    #[test]
    fn a_message_is_taken_once_it_is_whole() {
        let mut stream = Vec::new();
        let all = [json!({"id": 1, "result": "◌"}), json!({"id": 2})];
        all.iter().for_each(|m| write(&mut stream, m).unwrap());
        let (mut held, mut got) = (Vec::new(), Vec::new());
        for b in stream {
            held.push(b);
            got.extend(take(&mut held).unwrap());
        }
        assert_eq!((got.as_slice(), held.len()), (&all[..], 0));
    }

    #[test]
    fn a_stream_that_breaks_off_or_is_no_protocol_is_an_error() {
        for (stream, why) in [
            ("Content-Length: 9\r\n\r\n{}", "fill whole buffer"),
            ("Content-Length: 2\r\n", "too long"),
            ("Content-Length: x\r\n\r\n{}", "no length"),
            ("Content-Length: 99999999999\r\n\r\n{}", "longer than rack takes"),
            ("Content-Type: x\r\n\r\n{}", "no Content-Length"),
            ("hello\n", "no header"),
            ("Content-Length: 2\r\n\r\n{x", "not JSON"),
        ] {
            let e = read(&mut stream.as_bytes()).unwrap_err().to_string();
            assert!(e.contains(why), "{stream:?}: {e}");
        }
    }
}
