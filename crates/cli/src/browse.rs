//! Shows a page in the user's browser (rack doc --open).

use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What opens a file with the program that the user chose for its kind.
#[cfg(target_os = "macos")]
const OPENER: &str = "open";
#[cfg(target_os = "linux")]
const OPENER: &str = "xdg-open";

/// How long the opener may take to fail. One that still runs then has become the browser.
const PATIENCE: Duration = Duration::from_secs(5);

/// Why a page is not shown.
#[derive(Debug)]
pub enum Unshown {
    /// No browser could be started.
    Failed(io::Error),
    /// The user's browser, of this name, may not read files where the page is.
    Closed(String),
}

/// Where snapd puts what starts each snap from a desktop.
const SNAPS: &str = "/var/lib/snapd/desktop/applications";

pub fn browse(page: &Path) -> Result<(), Unshown> {
    if cfg!(target_os = "linux")
        && let Some(home) = std::env::var_os("HOME")
        && is_hidden(page, Path::new(&home))
        && let Some(snap) = default_browser().and_then(|browser| snap_of(&browser, Path::new(SNAPS)))
    {
        return Err(Unshown::Closed(snap));
    }
    open_with(OPENER, page, PATIENCE).map_err(Unshown::Failed)
}

/// Whether a snap may not read the page: of the user's home folder it sees no folder whose name starts with a dot, and its
/// /tmp is one of its own.
fn is_hidden(page: &Path, home: &Path) -> bool {
    match page.strip_prefix(home) {
        Ok(rest) => matches!(rest.components().next(), Some(Component::Normal(first)) if first.to_string_lossy().starts_with('.')),
        Err(_) => page.starts_with("/tmp"),
    }
}

/// The desktop entry of the user's browser, such as firefox_firefox.desktop, where the desktop says.
fn default_browser() -> Option<String> {
    let said = Command::new("xdg-settings").args(["get", "default-web-browser"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8(said.stdout).ok()?.trim().to_string()).filter(|name| said.status.success() && !name.is_empty())
}

/// The snap's name, where this desktop entry is one of snapd's in `snaps`: SNAP_APP.desktop.
fn snap_of(entry: &str, snaps: &Path) -> Option<String> {
    let name = entry.strip_suffix(".desktop").filter(|n| !n.contains('/'))?;
    snaps.join(entry).is_file().then(|| name.split('_').next().unwrap_or(name).to_string())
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
    fn a_snap_is_known_and_what_it_may_not_read() {
        let home = Path::new("/home/you");
        for (page, hidden) in [("/home/you/.cache/rattlerack/x/index.html", true), ("/tmp/pages/index.html", true), ("/home/you/pages/.x/index.html", false), ("/home/you/pages/index.html", false), ("/srv/pages/index.html", false)] {
            assert_eq!(is_hidden(Path::new(page), home), hidden, "{page}");
        }
        let snaps = std::env::temp_dir().join(format!("rack-snaps-{}", std::process::id()));
        std::fs::create_dir_all(&snaps).unwrap();
        std::fs::write(snaps.join("firefox_firefox.desktop"), "").unwrap();
        assert_eq!(snap_of("firefox_firefox.desktop", &snaps).as_deref(), Some("firefox"));
        for other in ["firefox.desktop", "google-chrome.desktop", "", "../firefox_firefox.desktop"] {
            assert_eq!(snap_of(other, &snaps), None, "{other}");
        }
        std::fs::remove_dir_all(&snaps).unwrap();
    }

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
