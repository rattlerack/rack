//! One run of the toolchain's `bin/rattle-names` for the crate of a folder, confined: what `rack lsp` starts when it is asked about a file of the
//! crate. It is given the crate's name and the interfaces that the last `rack check` prepared for its lock, and then whatever comes on this
//! process's stdin; its answers go to stdout as they are.
//!
//! The program is not proved, and may be made to do anything by the text it reads. Its sandbox has no network, nothing of the project or of the
//! person's, and nothing to write but a small scratch: of the host it sees the toolchain's executables alone.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_bazel::{GIVEN_PATH, Limits, MemoryBy, Spec};
use rack_failure::{Code, Error, Result};
use rack_workflow::{Compiled, Env};

use super::answer::{self, MAX_ANSWER};
use super::program::{BUSY, PROGRAM, UNREADY};
use super::question::{MAX_FILE, OUT_DIR, Question};

/// What the program's folder is called inside.
const TOOLS: &str = "tools";

/// The largest crates measured take 110 MB. A run lives as long as somebody asks it, and `rack lsp` ends it when an answer is late.
const LIMITS: Limits = Limits {
    memory_bytes: Some(1 << 30),
    memory_by: MemoryBy::Rack,
    pids: Some(32),
    cpus: Some(1),
    scratch_bytes: Some(16 << 20),
    file_bytes: Some(1 << 20),
    output_bytes: None,
    timeout: None,
    test_time: None,
};

/// How long it waits for another rack that holds the project: less than `rack lsp` waits for a first answer, so that what is late is the program.
pub const WAIT: Duration = Duration::from_secs(3);

/// Runs it until `input` ends, or it does, and gives the status to exit with: [`UNREADY`] where no check has prepared what the crate names, and
/// [`BUSY`] where another rack holds the project for longer than `e` waits. A toolchain without the program is an error: `rack lsp` asks for none there.
pub fn serve(e: &Env, dir: &Path, bin: Option<&str>, mut input: impl Read + Send + 'static, output: impl Write + Send + 'static) -> Result<i32> {
    let unready = |why: &str| {
        eprintln!("{why}");
        Ok(UNREADY)
    };
    let compiled = match rack_workflow::compiled(e, dir, bin) {
        Ok(Some(compiled)) => compiled,
        Ok(None) => return unready("no check has prepared what the crate names since its lock or its toolchain changed"),
        Err(why) if why.code == Code::Locked => {
            eprintln!("{why}");
            return Ok(BUSY);
        }
        Err(why) => return Err(why),
    };
    let top = rack_project::locate(dir)?.top;
    let Some((l, _)) = rack_project::read_lock(&top)? else { return unready("the project has no rack.lock") };
    let inst = e.manager.hold_toolchain(&l.toolchain_id)?;
    let Some(digest) = inst.inventory()?.get(PROGRAM).cloned() else {
        return Err(Error::new(Code::ToolchainMissing, format!("toolchain {} for {} has no {PROGRAM}, which tells the types", inst.id, e.manager.host.platform())));
    };
    let program = inst.dir.join(PROGRAM);
    // Only what was installed is run (S04).
    if !std::fs::File::open(&program).and_then(rack_transport::sha256_of).is_ok_and(|found| found == digest) {
        return Err(rack_toolchain::damaged(&inst.id, format!("its {PROGRAM} is not as it was installed")));
    }
    let sandbox = (e.sandbox)()?;

    let (reads, mut writes) = io::pipe().map_err(|err| Error::wrap(Code::Io, err, "cannot make a pipe"))?;
    let (greeted, greeting) = channel();
    let commit = inst.manifest.source_commit.clone();
    // It ends with this process's stdin, and the program with it: the pipe closes behind it.
    std::thread::spawn(move || {
        let sent = (|| {
            Question::Hello(&commit).write(&mut writes)?;
            // One that is not of the toolchain's commit is asked nothing, and ends as its stdin does.
            if greeting.recv() != Ok(()) {
                return Ok(());
            }
            give(&compiled, &mut writes)?;
            io::copy(&mut input, &mut writes).map(drop)
        })();
        // Where the program has ended, that is told below.
        if let Err(e) = sent
            && e.kind() != io::ErrorKind::BrokenPipe
        {
            eprintln!("rack lsp: {e}");
        }
    });
    let refused = Arc::new(Mutex::new(None));
    let greeter = Greeter { held: Some(Vec::new()), commit: inst.manifest.source_commit.clone(), greeted, refused: refused.clone(), out: output };
    let spec = Spec {
        given: BTreeMap::from([(TOOLS.to_string(), inst.dir.join("bin"))]),
        command: vec![format!("{}{GIVEN_PATH}/{TOOLS}/rattle-names", sandbox.root())],
        stdin: Some(Arc::new(reads.into())),
        stdout: Some(Arc::new(Mutex::new(greeter))),
        stderr: Some(Arc::new(Mutex::new(io::stderr()))),
        limits: LIMITS,
        ..Spec::default()
    };
    let ran = sandbox.run(e.cancel, &spec)?;
    inst.release()?;
    if let Some(why) = refused.lock().expect("nothing panics that holds it").take() {
        return Err(Error::new(Code::Integrity, format!("the toolchain's {PROGRAM} was not used: {why}")));
    }
    if let Some(why) = ran.ended().or((ran.oom_kills > 0).then_some("it used more memory than its limit")) {
        return Err(Error::new(Code::Internal, format!("rattle-names was ended: {why}")));
    }
    Ok(ran.exit_code)
}

/// Says all of a crate that comes with no question: what it is compiled with, and what its build script gave it.
fn give(c: &Compiled, w: &mut impl Write) -> io::Result<()> {
    Question::Crate { name: &c.name, root: &c.root }.write(w)?;
    for (name, contents) in &c.interfaces {
        Question::Interface { name, contents }.write(w)?;
    }
    // What a variable holds is nothing to a type, and the program takes none.
    for (word, value) in c.written.options.iter().filter(|(word, _)| word != "--env") {
        Question::Option { word, value }.write(w)?;
    }
    // One that is too large is a file that the program does not have, as of the crate's own.
    for (path, text) in c.written.texts.iter().filter(|(_, text)| text.len() <= MAX_FILE) {
        Question::File { path: &format!("{OUT_DIR}/{path}"), text }.write(w)?;
    }
    Ok(())
}

/// Takes the program's first line, which says what it is, and passes on the rest.
struct Greeter<W> {
    /// The first line as far as it has come, until it is whole.
    held: Option<Vec<u8>>,
    commit: String,
    greeted: Sender<()>,
    refused: Arc<Mutex<Option<String>>>,
    out: W,
}

impl<W: Write> Write for Greeter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let Some(held) = &mut self.held else {
            if self.refused.lock().expect("nothing panics that holds it").is_none() {
                self.out.write_all(data)?;
                self.out.flush()?;
            }
            return Ok(data.len());
        };
        held.extend_from_slice(data);
        let end = held.iter().position(|b| *b == b'\n');
        if end.is_none() && held.len() <= MAX_ANSWER {
            return Ok(data.len());
        }
        let held = self.held.take().expect("it is held");
        let why = match end.map(|end| answer::hello(&held[..end])) {
            Some(Ok((commit, _))) if commit == self.commit => None,
            Some(Ok((commit, _))) => Some(format!("it is of the commit {commit}, and the toolchain of {}", self.commit)),
            Some(Err(why)) => Some(why),
            None => Some("its first answer has no end".into()),
        };
        match why {
            // What it says before it is asked is an answer to nothing, and is judged as one.
            None => {
                self.out.write_all(&held[end.expect("it has an end") + 1..])?;
                let _ = self.greeted.send(());
            }
            Some(why) => {
                *self.refused.lock().expect("nothing panics that holds it") = Some(why);
                // The other side stops waiting, and closes the program's stdin.
                self.greeted = channel().0;
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_build_script_gave_is_said_before_any_question() {
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let large = "x".repeat(MAX_FILE + 1);
        let written = rack_workflow::Written { texts: pairs(&[("deep/table.rt", "text"), ("large.rt", &large)]), options: pairs(&[("--cfg", "fast"), ("--env", "WORD=x"), ("--feature", "extra")]) };
        let mut out = Vec::new();
        give(&Compiled { name: "app".into(), root: "src/lib.rt".into(), interfaces: vec![("core".into(), b"i".to_vec())], written }, &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "crate 3 10\nappsrc/lib.rtinterface 4 1\ncoreioption 5 4\n--cfgfastoption 9 5\n--featureextrafile 22 4\n/OUT_DIR/deep/table.rttext");
    }

    /// What is passed on of these pieces of output, whether the program is asked anything, and why not.
    fn greeted(pieces: &[&str]) -> (String, bool, Option<String>) {
        let (greeted, greeting) = channel();
        let refused = Arc::new(Mutex::new(None));
        let mut g = Greeter { held: Some(vec![]), commit: "a".repeat(40), greeted, refused: refused.clone(), out: Vec::new() };
        pieces.iter().for_each(|p| assert_eq!(g.write(p.as_bytes()).unwrap(), p.len()));
        (String::from_utf8(g.out).unwrap(), greeting.try_recv().is_ok(), refused.lock().unwrap().clone())
    }

    #[test]
    fn only_the_program_of_the_toolchains_commit_is_asked() {
        let hello = |c: &str| format!("{{\"commit\":\"{}\",\"compiler\":\"0123456789abcdef\"}}\n", c.repeat(40));
        let own = hello("a");
        assert_eq!(greeted(&[&own[..9], &own[9..], "one\n", "two\n"]), ("one\ntwo\n".into(), true, None));
        assert_eq!(greeted(&[&format!("{own}one\n")]), ("one\n".into(), true, None));
        for (said, why) in [(hello("b"), "it is of the commit bbb"), ("hello\n".into(), "not JSON"), ("x".repeat(MAX_ANSWER + 1), "no end")] {
            let (out, asked, refused) = greeted(&[&said, "one\n"]);
            assert!(out.is_empty() && !asked && refused.as_ref().is_some_and(|r| r.contains(why)), "{refused:?}");
        }
    }
}
