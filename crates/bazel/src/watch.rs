//! How rack finds a sandbox's processes on a Mac, wherever they went: each has the sandbox's profile,
//! which it cannot leave, since macOS lets no confined process take another, and which alone may read one
//! of the slot's marks and not the other. macOS has nothing that holds a set of processes or limits it,
//! so rack looks.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int};
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use libc::pid_t;
use rack_failure::{Code, Error, Result};

use crate::confine::Hold;
use crate::spec::{Limits, Over};

/// How often a sandbox's memory and processes are measured.
const EVERY: Duration = Duration::from_millis(100);

/// How long the system may take to confine a sandbox's first process.
const TO_START: Duration = Duration::from_secs(10);

/// How long a sandbox's processes may take to end (N08).
const TO_END: Duration = Duration::from_secs(5);

/// libsystem's sandbox_check, which Apple does not document: whether a process's sandbox lets it do
/// an operation, 0 for yes and 1 for no.
type SandboxCheck = unsafe extern "C" fn(pid_t, *const c_char, c_int, ...) -> c_int;

/// The filter that takes a path, and asks for no line in the system's log.
const PATH_NO_REPORT: c_int = 1 | 0x4000_0000;

fn sandbox_check() -> Result<SandboxCheck> {
    // SAFETY: the name is a NUL-terminated string.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"sandbox_check".as_ptr()) };
    if found.is_null() {
        return Err(Error::new(Code::UnsupportedHost, "this macOS has no sandbox_check, by which rack finds the processes of a build").with("check", "sandbox"));
    }
    // SAFETY: the symbol is libsystem_sandbox's function of this type.
    Ok(unsafe { std::mem::transmute::<*mut libc::c_void, SandboxCheck>(found) })
}

/// Whether this process is confined by any sandbox.
pub(crate) fn confined() -> bool {
    // SAFETY: without an operation, the function takes no further argument.
    sandbox_check().is_ok_and(|check| unsafe { check(libc::getpid(), std::ptr::null(), 0) } == 1)
}

/// What is known of a process: when it started, as its number may be given again, and whether it is
/// the sandbox's. A process outside never comes in, and one inside never leaves.
type Known = ((u64, u64), bool);

/// The watch over one sandbox.
pub(crate) struct Watch {
    check: SandboxCheck,
    inside: CString,
    outside: CString,
    known: Mutex<HashMap<pid_t, Known>>,
    /// The writer on which the init waits to be let go, until it is, and when that wait began. It stays open:
    /// the init ends the sandbox when it closes, as it does when rack is killed.
    gate: Mutex<Gate>,
}

struct Gate {
    init: Option<std::io::PipeWriter>,
    open: bool,
    since: Instant,
    measured: Option<Instant>,
}

/// One look at the processes.
#[derive(Default)]
struct Looked {
    members: Vec<pid_t>,
    /// How many processes ended before rack could tell whose they were.
    missed: usize,
}

/// What proc_pidinfo says of a process, or the error's number.
fn about<T>(pid: pid_t, flavor: c_int) -> std::result::Result<T, c_int> {
    // SAFETY: T is one of proc_pidinfo's plain structures, for which all zeroes is a value.
    let mut info: T = unsafe { zeroed() };
    let size = size_of::<T>() as c_int;
    // SAFETY: info has the size given.
    let n = unsafe { libc::proc_pidinfo(pid, flavor, 0, (&raw mut info).cast(), size) };
    if n == size { Ok(info) } else { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) }
}

/// proc_listpids' selections, of <sys/proc_info.h>: every process, and those of a real user.
const PROC_ALL_PIDS: u32 = 1;
const PROC_RUID_ONLY: u32 = 5;

/// The processes that macOS lists for a selection, with those that have ended and that nobody has collected.
fn listed(selection: u32, of: u32) -> Result<Vec<pid_t>> {
    // SAFETY: without a buffer, the call returns how many bytes the list of every process takes.
    let bytes = unsafe { libc::proc_listpids(selection, of, std::ptr::null_mut(), 0) };
    let mut pids = vec![0 as pid_t; usize::try_from(bytes).unwrap_or(0) / size_of::<pid_t>() + 256];
    // SAFETY: pids has the size given.
    let bytes = unsafe { libc::proc_listpids(selection, of, pids.as_mut_ptr().cast(), (pids.len() * size_of::<pid_t>()) as c_int) };
    if bytes <= 0 {
        return Err(Error::wrap(Code::UnsupportedHost, std::io::Error::last_os_error(), "macOS does not list its processes").with("check", "sandbox"));
    }
    pids.truncate(bytes as usize / size_of::<pid_t>());
    Ok(pids)
}

fn all_processes() -> Result<Vec<pid_t>> {
    let mut pids = listed(PROC_ALL_PIDS, 0)?;
    pids.retain(|p| *p > 1);
    Ok(pids)
}

/// How many processes macOS counts for this user against RLIMIT_NPROC: by the real user, and one that has
/// ended until it is collected.
pub(crate) fn users_processes() -> Result<usize> {
    // SAFETY: getuid has no preconditions and cannot fail.
    Ok(listed(PROC_RUID_ONLY, unsafe { libc::getuid() })?.len())
}

fn signal(pid: pid_t, sig: c_int) {
    // SAFETY: sending a signal has no memory effects here; the process is the sandbox's.
    unsafe { libc::kill(pid, sig) };
}

impl Watch {
    /// A watch over the sandbox whose profile tells the two marks apart. `init` is what lets its init go.
    pub(crate) fn new(inside: &Path, outside: &Path, init: Option<std::io::PipeWriter>) -> Result<Watch> {
        let path = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|e| Error::wrap(Code::Internal, e, "a sandbox's mark has no usable path"));
        let gate = Mutex::new(Gate { init, open: false, since: Instant::now(), measured: None });
        Ok(Watch { check: sandbox_check()?, inside: path(inside)?, outside: path(outside)?, known: Mutex::default(), gate })
    }

    /// Whether the process is the sandbox's, or `None` when it has ended.
    fn is_member(&self, pid: pid_t) -> Option<bool> {
        let may_read = |mark: &CString| {
            // SAFETY: the operation and the mark are NUL-terminated strings, as the path filter takes them.
            match unsafe { (self.check)(pid, c"file-read-data".as_ptr(), PATH_NO_REPORT, mark.as_ptr()) } {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            }
        };
        Some(may_read(&self.inside)? && !may_read(&self.outside)?)
    }

    /// Finds the sandbox's processes, and does `each` to one as soon as it is found: those that were
    /// not there at the last look come first, since one that starts another and ends lives shortly.
    fn look(&self, first: Option<pid_t>, mut each: impl FnMut(pid_t)) -> Result<Looked> {
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        let mut known = self.known.lock().expect("a look never panics");
        let (mut pids, old): (Vec<_>, Vec<_>) = all_processes()?.into_iter().partition(|p| !known.contains_key(p));
        pids.extend(old);
        let (mut looked, mut now) = (Looked::default(), HashMap::with_capacity(pids.len()));
        for pid in pids {
            let info: libc::proc_bsdinfo = match about(pid, libc::PROC_PIDTBSDINFO) {
                Ok(info) => info,
                Err(e) => {
                    looked.missed += usize::from(e == libc::ESRCH);
                    continue;
                }
            };
            // A process that ended, and that its parent has not asked after, does nothing any more.
            if info.pbi_uid != uid || info.pbi_status == libc::SZOMB {
                continue;
            }
            let started = (info.pbi_start_tvsec, info.pbi_start_tvusec);
            let member = match known.get(&pid) {
                Some((at, member)) if *at == started => *member,
                _ => match self.is_member(pid) {
                    Some(member) => member,
                    None => {
                        looked.missed += 1;
                        continue;
                    }
                },
            };
            // The first process is the sandbox's before the system has confined it, too.
            if first != Some(pid) || member {
                now.insert(pid, (started, member));
            }
            if member || first == Some(pid) {
                each(pid);
                looked.members.push(pid);
            }
        }
        *known = now;
        Ok(looked)
    }

    /// Whether the init was let go: the sandbox was found by its marks, and its command could start.
    pub(crate) fn began(&self) -> bool {
        self.gate.lock().expect("the gate never panics").open
    }
}

impl Hold for Watch {
    fn kill(&self, first: Option<pid_t>) -> Result<()> {
        let deadline = Instant::now() + TO_END;
        let mut clear = 0;
        loop {
            let looked = self.look(first, |pid| signal(pid, libc::SIGKILL))?;
            // The first is rack's own child: it is waited for, and no reason to look again.
            if looked.members.iter().any(|p| Some(*p) != first) {
                clear = 0;
            } else if looked.missed == 0 || clear >= 20 {
                return Ok(());
            } else {
                // What ended unseen may have started another.
                clear += 1;
            }
            if Instant::now() > deadline {
                return Err(Error::new(Code::Internal, format!("{} processes of a sandbox outlived it by five seconds", looked.members.len())));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn interrupt(&self, init: pid_t) {
        let _ = self.look(Some(init), |pid| {
            if pid != init {
                signal(pid, libc::SIGINT);
            }
        });
    }

    fn freeze(&self, first: pid_t, frozen: bool) {
        let mut done = 0;
        // Until one look finds no process that the one before did not.
        for _ in 0..20 {
            let Ok(looked) = self.look(Some(first), |pid| signal(pid, if frozen { libc::SIGSTOP } else { libc::SIGCONT })) else { return };
            if looked.members.len() == done && looked.missed == 0 {
                return;
            }
            done = looked.members.len();
        }
    }

    fn over(&self, first: pid_t, limits: &Limits) -> Result<Option<Over>> {
        let mut gate = self.gate.lock().expect("the gate never panics");
        if !gate.open {
            if self.is_member(first) == Some(true) {
                gate.open = true;
                if let Some(init) = &mut gate.init {
                    // An init that has ended is seen by who waits for it.
                    let _ = init.write_all(b"g");
                }
            } else if gate.since.elapsed() > TO_START {
                return Err(Error::new(Code::UnsupportedHost, "rack does not find the process that macOS was to confine, and runs nothing that it cannot find").with("check", "sandbox"));
            }
            return Ok(None);
        }
        if gate.measured.is_some_and(|at| at.elapsed() < EVERY) {
            return Ok(None);
        }
        gate.measured = Some(Instant::now());
        let (mut memory, mut threads) = (0u64, 0i64);
        self.look(Some(first), |pid| {
            // SAFETY: all zeroes is a value of this plain structure.
            let mut usage: libc::rusage_info_v4 = unsafe { zeroed() };
            // SAFETY: usage is the structure that this flavor fills.
            if unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&raw mut usage).cast()) } == 0 {
                memory += usage.ri_phys_footprint;
            }
            threads += about::<libc::proc_taskinfo>(pid, libc::PROC_PIDTASKINFO).map_or(1, |t| i64::from(t.pti_threadnum).max(1));
        })?;
        Ok(if limits.memory_bytes.is_some_and(|most| memory > most as u64) {
            Some(Over::Memory)
        } else if limits.pids.is_some_and(|most| threads > most) {
            Some(Over::Processes)
        } else {
            None
        })
    }
}
