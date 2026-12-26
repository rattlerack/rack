//! Shows a page in the user's browser (rack doc --open).

use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What opens a file with the program that the user chose for its kind.
#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(target_os = "linux")]
const OPENER: &str = "xdg-open";

/// How long the opener may take to fail. One that still runs then has become the browser.
const PATIENCE: Duration = Duration::from_secs(5);

pub fn browse(page: &Path) -> io::Result<()> {
    open_with(OPENER, page, PATIENCE)
}

fn open_with(opener: &str, page: &Path, patience: Duration) -> io::Result<()> {
    let mut child = Command::new(opener)
        .arg(page)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Ctrl-C in rack's terminal is not for the browser.
        .process_group(0)
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("cannot run {opener}: {e}")))?;
    let start = Instant::now();
    while start.elapsed() < patience {
        match child.try_wait()? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => return Err(io::Error::other(format!("{opener} ended with {status}"))),
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opener_that_fails_is_told_of_and_one_that_stays_is_a_browser() {
        let page = Path::new("/");
        let patience = Duration::from_millis(300);
        assert!(open_with("true", page, PATIENCE).is_ok());
        assert_eq!(open_with("false", page, PATIENCE).unwrap_err().to_string(), "false ended with exit status: 1");
        assert!(open_with("/no/such/opener", page, patience).unwrap_err().to_string().starts_with("cannot run /no/such/opener: "));
        let start = Instant::now();
        assert!(open_with("sleep", Path::new("1"), patience).is_ok() && start.elapsed() >= patience);
    }
}
