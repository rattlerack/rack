//! Programs with foreign code (sections 8.2 and 8.3). Rattle proves such a program with the contracts of the foreign functions on trust, and
//! lists each of them beside the verdict. Where C can call the program, and on macOS, it gives none at all: each crate's proofs are
//! checked, and that they fit together is not.

use std::path::Path;

use rack_failure::{Code, Error, Result};

/// A foreign function whose contract a proof takes on trust, in the compiler's own words.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Assumed {
    /// The crate that declares it.
    pub krate: String,
    /// Its path, from that crate.
    pub function: String,
    /// The name that it has in C.
    pub symbol: String,
    /// Its declaration, with its type and its contract.
    pub declared: String,
}

/// The file in which the compiler lists them, beside the program `name`.
pub(crate) fn file_name(name: &str) -> String {
    format!("{name}.verdict.axioms")
}

/// Reads that file. One that does not say what it has to is an error: a report that kept quiet of a contract would claim more than was
/// proved.
pub(crate) fn read(name: &str, file: &Path) -> Result<Vec<Assumed>> {
    let text = std::fs::read_to_string(file).map_err(|e| bad(name, format!("cannot be read: {e}")))?;
    parse(name, &text)
}

fn bad(name: &str, why: String) -> Error {
    Error::new(Code::BuildFailed, format!("{name} was proved, and rack cannot tell which foreign contracts that takes on trust: {} {why}", file_name(name))).with("program", name)
}

/// The start of the line that begins one.
const AXIOM: &str = "axiom ";

pub(crate) fn parse(name: &str, text: &str) -> Result<Vec<Assumed>> {
    if !text.starts_with("this verdict is conditional") {
        return Err(bad(name, "does not say that the verdict is conditional".into()));
    }
    let mut found: Vec<Assumed> = vec![];
    let mut inside = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(AXIOM) {
            let read = rest.split_once(", of the symbol `").and_then(|(function, symbol)| Some((function, function.split_once("::")?.0, symbol.strip_suffix('`')?)));
            let Some((function, krate, symbol)) = read else { return Err(bad(name, format!("has a line that names no function: {line}"))) };
            found.push(Assumed { krate: krate.into(), function: function.into(), symbol: symbol.into(), declared: String::new() });
            inside = true;
        } else if let (true, Some(line)) = (inside, line.strip_prefix("    ")) {
            let declared = &mut found.last_mut().expect("it is inside one").declared;
            declared.push_str(line);
            declared.push('\n');
        } else {
            inside = false;
        }
    }
    if let Some(one) = found.iter().find(|a| a.declared.is_empty()) {
        return Err(bad(name, format!("does not say what {} is taken to promise", one.function)));
    }
    found.sort();
    Ok(found)
}

/// What a person is told, each time, of a program that has foreign code and no verdict.
pub fn not_whole_over_foreign(program: &str) -> String {
    format!("{program} as a whole is not proved, and nothing here can prove it, since it is linked with foreign code: the proofs of each of its crates are checked, and nobody has checked that they fit together")
}

#[cfg(test)]
mod tests {
    use super::*;

    // As the compiler of toolchain 0.27.376 writes it.
    const LISTED: &str = "this verdict is conditional: the program's MIR keeps `main`'s contract if these axioms hold\n\naxiom crc::ffi::crc32, of the symbol `crc32`\n    // Its type is `fn(core::slice::RefSlice<'0, u8>) -> u32`.\n    #[total]\n    pub safe fn crc32(bytes: &[u8]) -> u32;\n\naxiom app::swap, of the symbol `htons`\n    safe fn swap(value: u16) -> u16\n        ensures { result < 65536 };\n\nEach also says that what it gives is valid at its type, and that it doesn't exit unless it is unconfined.\nNo theorem covers the executable. It also trusts the backend, the link, libc and all other code in the image.\n";

    #[test]
    fn each_contract_is_read_with_its_crate() {
        let found = parse("app", LISTED).unwrap();
        let [swap, crc] = &found[..] else { panic!("{found:?}") };
        assert_eq!((swap.krate.as_str(), swap.function.as_str(), swap.symbol.as_str()), ("app", "app::swap", "htons"));
        assert_eq!(swap.declared, "safe fn swap(value: u16) -> u16\n    ensures { result < 65536 };\n");
        assert_eq!((crc.krate.as_str(), crc.declared.lines().count()), ("crc", 3));
        // A crate may have foreign code and declare none of its functions.
        assert_eq!(parse("app", "this verdict is conditional: it holds\n\nEach also says nothing.\n").unwrap(), []);
    }

    #[test]
    fn a_list_that_rack_cannot_read_is_an_error() {
        for (text, why) in [
            ("", "does not say that the verdict is conditional"),
            (&LISTED.replace(", of the symbol `crc32`", ""), "names no function: axiom crc::ffi::crc32"),
            (&LISTED.replace("    safe fn swap(value: u16) -> u16\n        ensures { result < 65536 };\n", ""), "does not say what app::swap is taken to promise"),
        ] {
            let e = parse("app", text).unwrap_err();
            assert!(e.code == Code::BuildFailed && e.to_string().contains(why), "{e}");
        }
    }
}
