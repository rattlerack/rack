//! How long a test's own work takes. The clock on the wall also counts the time that the computer gives to others.

use std::time::Duration;

/// The processor time that this thread has had.
fn mine() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: the call writes the one structure that it is given.
    assert_eq!(unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) }, 0, "{}", std::io::Error::last_os_error());
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// Does `work`, which has to take less than `most` of the processor's time.
pub fn within<T>(most: Duration, what: &str, work: impl FnOnce() -> T) -> T {
    let start = mine();
    let done = work();
    let took = mine() - start;
    assert!(took < most, "{what} took {took:?} of the processor's time");
    done
}
