//! The terminal a journey is played on: a pseudo-terminal whose screen the test reads as a person
//! sees it, and types on.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::world::World;

/// How long anything a journey waits for may take: a command that waits for an answer nobody gives
/// fails by it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Held while a command is started: another started meanwhile would hold its terminal open.
static STARTING: Mutex<()> = Mutex::new(());

/// A command to play: where its streams go, and what is in its environment.
pub struct Cmd {
    rack: &'static str,
    args: Vec<String>,
    dir: PathBuf,
    env: Vec<(String, String)>,
    /// Which of stdin, stdout and stderr are the terminal; the others are pipes, stdin's with what
    /// it is given.
    terminals: [bool; 3],
    input: String,
    size: (u16, u16),
    /// A shell and its arguments, with a script that runs the command as "$@".
    shell: Option<(&'static [&'static str], String)>,
}

impl Cmd {
    pub(crate) fn new(world: &World, dir: &str, args: &[&str]) -> Cmd {
        let env = [
            ("PATH", "/usr/bin:/bin".to_string()),
            ("HOME", world.at("home").to_string_lossy().into_owned()),
            ("TERM", "xterm-256color".into()),
            ("LANG", "C.UTF-8".into()),
            ("RACK_WORLD", world.at("").to_string_lossy().into_owned()),
            ("RACK_WORLD_ISSUED", rack_schema::format_time(world.issued)),
        ];
        Cmd {
            rack: world.rack,
            args: args.iter().map(|a| a.to_string()).collect(),
            dir: world.at(dir),
            env: env.map(|(k, v)| (k.to_string(), v)).into(),
            terminals: [true, false, true],
            input: String::new(),
            size: (100, 30),
            shell: None,
        }
    }

    /// Sets a variable, or takes it away.
    pub fn env(mut self, name: &str, value: Option<&str>) -> Cmd {
        self.env.retain(|(k, _)| k != name);
        self.env.extend(value.map(|v| (name.to_string(), v.to_string())));
        self
    }

    /// Runs in this folder of the world.
    pub fn within(mut self, world: &World, dir: &str) -> Cmd {
        self.dir = world.at(dir);
        self
    }

    /// Each line of Bazel's takes this long.
    pub fn slow(self, ms: u32) -> Cmd {
        self.env("RACK_WORLD_LINE_MS", Some(&ms.to_string()))
    }

    /// Builds go as this name of the scripts says.
    pub fn build(self, how: &str) -> Cmd {
        self.env("RACK_WORLD_BUILD", Some(how))
    }

    /// Which of stdin, stdout and stderr are the terminal. By default stdout is a pipe.
    pub fn terminals(mut self, stdin: bool, stdout: bool, stderr: bool) -> Cmd {
        self.terminals = [stdin, stdout, stderr];
        self
    }

    /// stdin is a pipe that holds this.
    pub fn input(mut self, text: &str) -> Cmd {
        self.terminals[0] = false;
        self.input = text.into();
        self
    }

    pub fn size(mut self, columns: u16, rows: u16) -> Cmd {
        self.size = (columns, rows);
        self
    }

    /// Runs the command from a script of bash, with job control, as "$@".
    pub fn shell(mut self, script: &str) -> Cmd {
        self.shell = Some((&["bash", "--norc"], format!("set -m\n{script}")));
        self
    }

    /// The same from a script of dash, which sees that a job of its script stopped: macOS's bash does
    /// so only at a prompt.
    pub fn dash(mut self, script: &str) -> Cmd {
        self.shell = Some((&["dash"], format!("set -m\n{script}")));
        self
    }

    /// The command with no terminal, for a journey that speaks with it over pipes.
    pub fn piped(self) -> Command {
        let mut c = Command::new(self.rack);
        c.args(&self.args).current_dir(&self.dir).env_clear().envs(self.env);
        c
    }

    /// Starts the command.
    pub fn start(self) -> Session {
        let mut c = match &self.shell {
            None => Command::new(self.rack),
            Some((shell, script)) => {
                let mut c = Command::new(shell[0]);
                c.args(&shell[1..]).args(["-c", script, shell[0], self.rack]);
                c
            }
        };
        c.args(&self.args).current_dir(&self.dir).env_clear().envs(self.env.iter().cloned());
        Session::start(c, self.terminals, &self.input, self.size)
    }

    /// Plays the command to its end, with nothing typed.
    pub fn run(self) -> Ended {
        self.start().end()
    }
}

type Collected = (Arc<Mutex<Vec<u8>>>, Option<JoinHandle<()>>);

/// A command on its terminal.
pub struct Session {
    child: Child,
    /// The terminal's end that a person has.
    far: File,
    /// The end the command has, held so that the terminal keeps its settings until they are read.
    near: Option<OwnedFd>,
    /// The screen, and every byte written to it.
    screen: Arc<Mutex<(vt100::Parser, Vec<u8>)>>,
    drawing: JoinHandle<()>,
    stdout: Collected,
    stderr: Collected,
}

impl Session {
    /// Starts `c` on a terminal of its own, of `size` columns and rows: `terminals` says which of
    /// stdin, stdout and stderr are the terminal, and `input` what a stdin that is a pipe holds.
    pub fn start(mut c: Command, terminals: [bool; 3], input: &str, size: (u16, u16)) -> Session {
        let _starting = STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (far, near) = open_pty(size);
        let end = |terminal: bool| if terminal { Stdio::from(near.try_clone().unwrap()) } else { Stdio::piped() };
        c.stdin(end(terminals[0])).stdout(end(terminals[1])).stderr(end(terminals[2]));
        let tty = near.as_raw_fd();
        // SAFETY: only async-signal-safe calls between fork and exec, on a descriptor the child has.
        unsafe {
            c.pre_exec(move || {
                if libc::setsid() == -1 || libc::ioctl(tty, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = c.spawn().unwrap_or_else(|e| panic!("{:?}: {e}", c.get_program()));
        // Its copies of the terminal go with it.
        drop(c);
        if let Some(mut stdin) = child.stdin.take() {
            // A command that does not read it closes it.
            let _ = stdin.write_all(input.as_bytes());
        }
        let collect = |from: Option<Box<dyn Read + Send>>| {
            let all = Arc::new(Mutex::new(Vec::new()));
            let to = all.clone();
            let reader = from.map(|mut from| {
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n @ 1..) = from.read(&mut buf) {
                        to.lock().unwrap().extend_from_slice(&buf[..n]);
                    }
                })
            });
            (all, reader)
        };
        let stdout = collect(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let stderr = collect(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let far = File::from(far);
        let screen = Arc::new(Mutex::new((vt100::Parser::new(size.1, size.0, 0), Vec::new())));
        let (mut drawn, to) = (far.try_clone().unwrap(), screen.clone());
        let drawing = std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = drawn.read(&mut buf) {
                let mut s = to.lock().unwrap();
                s.0.process(&buf[..n]);
                s.1.extend_from_slice(&buf[..n]);
            }
        });
        Session { child, far, near: Some(near), screen, drawing, stdout, stderr }
    }
}

/// How a command ended.
#[derive(Debug)]
pub struct Ended {
    pub code: i32,
    /// What it wrote to a stdout and a stderr that are pipes.
    pub stdout: String,
    pub stderr: String,
    /// The screen at the end, without the spaces and empty rows at its ends.
    pub screen: Vec<String>,
    /// Every byte the terminal was given.
    pub drawn: String,
    /// Whether the terminal echoes and edits lines, with its cursor shown, as a shell needs it.
    pub given_back: bool,
}

fn rows(p: &vt100::Parser) -> Vec<String> {
    let mut rows: Vec<String> = p.screen().contents().lines().map(|l| l.trim_end().to_string()).collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows
}

impl Session {
    pub fn screen(&self) -> Vec<String> {
        rows(&self.screen.lock().unwrap().0)
    }

    /// Waits until the screen shows `text`.
    #[track_caller]
    pub fn sees(&mut self, text: &str) -> &mut Session {
        self.sees_within(PATIENCE, text)
    }

    /// [`Session::sees`], for what a real build takes longer to come to.
    #[track_caller]
    pub fn sees_within(&mut self, patience: Duration, text: &str) -> &mut Session {
        let deadline = Instant::now() + patience;
        loop {
            let screen = self.screen();
            if screen.iter().any(|r| r.contains(text)) {
                return self;
            }
            let ended = self.child.try_wait().unwrap();
            assert!(ended.is_none() && Instant::now() < deadline, "the screen never showed {text:?} ({ended:?}):\n{}\n{}", screen.join("\n"), String::from_utf8_lossy(&self.stderr.0.lock().unwrap()));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits until the command wrote `text` to a stdout or stderr that is a pipe.
    #[track_caller]
    pub fn tells(&mut self, text: &str) -> &mut Session {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let told = [&self.stdout.0, &self.stderr.0].map(|t| String::from_utf8_lossy(&t.lock().unwrap()).into_owned());
            if told.iter().any(|t| t.contains(text)) {
                return self;
            }
            let ended = self.child.try_wait().unwrap();
            assert!(ended.is_none() && Instant::now() < deadline, "the command never wrote {text:?} ({ended:?}): {told:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Types this, as the terminal sends it.
    pub fn types(&mut self, keys: &str) -> &mut Session {
        self.far.write_all(keys.as_bytes()).unwrap();
        self
    }

    /// Makes the terminal another size, as a window that is dragged.
    pub fn resize(&mut self, columns: u16, rows: u16) -> &mut Session {
        self.screen.lock().unwrap().0.set_size(rows, columns);
        let size = libc::winsize { ws_row: rows, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: size is one winsize, which the call reads.
        assert_eq!(unsafe { libc::ioctl(self.far.as_raw_fd(), libc::TIOCSWINSZ, &size) }, 0);
        self
    }

    /// The process a journey started.
    pub fn pid(&self) -> libc::pid_t {
        self.child.id() as libc::pid_t
    }

    pub fn waits(&mut self, ms: u64) -> &mut Session {
        std::thread::sleep(Duration::from_millis(ms));
        self
    }

    /// Waits for the command to end.
    #[track_caller]
    pub fn end(self) -> Ended {
        self.end_within(PATIENCE)
    }

    /// [`Session::end`], for a command that takes longer.
    #[track_caller]
    pub fn end_within(mut self, patience: Duration) -> Ended {
        let deadline = Instant::now() + patience;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("the command did not end within {patience:?}:\n{}\n{}", self.screen().join("\n"), String::from_utf8_lossy(&self.stderr.0.lock().unwrap()));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let near = self.near.take().unwrap();
        // Of the end a person has: macOS takes the other from every process once the command, whose
        // terminal it is, has ended.
        // SAFETY: a zeroed termios is valid for the call to fill.
        let cooked = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(self.far.as_raw_fd(), &mut t) == 0 && t.c_lflag & (libc::ECHO | libc::ICANON) == libc::ECHO | libc::ICANON
        };
        drop(near);
        self.drawing.join().unwrap();
        let text = |(all, reader): Collected| {
            if let Some(r) = reader {
                r.join().unwrap();
            }
            String::from_utf8(std::mem::take(&mut *all.lock().unwrap())).unwrap()
        };
        let screen = self.screen.lock().unwrap();
        Ended {
            code: status.code().unwrap_or_else(|| 128 + status.signal().unwrap()),
            stdout: text(self.stdout),
            stderr: text(self.stderr),
            screen: rows(&screen.0),
            drawn: String::from_utf8_lossy(&screen.1).into_owned(),
            given_back: cooked && !screen.0.screen().hide_cursor(),
        }
    }
}

/// A new terminal of this many columns and rows: the end a person has, and the command's.
fn open_pty((columns, rows): (u16, u16)) -> (OwnedFd, OwnedFd) {
    let (mut far, mut near) = (-1, -1);
    let mut size = libc::winsize { ws_row: rows, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty fills the two descriptors and reads the size.
    let opened = unsafe { libc::openpty(&mut far, &mut near, std::ptr::null_mut(), std::ptr::null_mut(), &raw mut size) };
    assert_eq!(opened, 0, "no terminal: {}", std::io::Error::last_os_error());
    // SAFETY: both were just opened, and are owned here.
    let ends = unsafe { (OwnedFd::from_raw_fd(far), OwnedFd::from_raw_fd(near)) };
    for fd in [&ends.0, &ends.1] {
        // SAFETY: fd is open.
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    ends
}
