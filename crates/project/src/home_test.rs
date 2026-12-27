//! rack's tests of the homes of projects.

use std::os::unix::fs::{PermissionsExt, symlink};

use rack_schema::parse_time;

use super::*;
use crate::race_test::{homes, temp_dir, wait};
use crate::{Project, remove_tree};

const SECOND: std::time::Duration = std::time::Duration::from_secs(1);

fn folder(parent: &Path, name: &str) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn each_real_path_has_a_home_of_its_own() {
    let at = temp_dir("homes").canonicalize().unwrap();
    let homes = homes(&at);
    let demo = homes.of(&folder(&at, "a/demo")).unwrap();
    let id = &sha256(at.join("a/demo").to_str().unwrap().as_bytes())[..16];
    assert_eq!((demo.dir.clone(), demo.replaced.clone()), (homes.projects.join(format!("demo-{id}")), homes.replaced.join(format!("demo-{id}"))));
    // Another folder of that name, as a worktree is, has another. A link to a project leads to the project's.
    assert_ne!(homes.of(&folder(&at, "b/demo")).unwrap().dir, demo.dir);
    symlink(at.join("a/demo"), at.join("link")).unwrap();
    assert_eq!(homes.of(&at.join("link")).unwrap(), demo);
    // The longest name that a folder can have, of characters of three bytes, still leaves a name for its home.
    let long = homes.of(&folder(&at, &"の".repeat(85))).unwrap();
    long.make().unwrap();
    assert!(long.dir.is_dir());
    assert_eq!(homes.of(&at.join("none")).unwrap_err().code, Code::Io);
    assert!(!demo.dir.exists(), "asking for a home made it");
    remove_tree(&at).unwrap();
}

#[test]
fn a_home_says_whose_it_is_and_serves_no_other() {
    let at = temp_dir("whose").canonicalize().unwrap();
    let homes = homes(&at);
    let demo = folder(&at, "demo");
    let before = Time::now();
    let p = Project::open(&demo, &homes, wait(SECOND)).unwrap();
    let home = p.home().clone();
    p.close().unwrap();
    assert_eq!(fs::metadata(&home.dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::read_dir(&demo).unwrap().count(), 0, "something of rack's is in the project");
    let said = parsed(&home.at(PROJECT_NAME)).unwrap().unwrap();
    assert_eq!(text(&said, "path").unwrap(), demo.to_str().unwrap());
    assert!(parse_time(&text(&said, "used").unwrap()).unwrap().unix() >= before.unix());
    let file = home.at("editor/cans/x/src/lib.rt");
    assert_eq!(homes.whose(&file), Some((demo.clone(), "editor/cans/x/src/lib.rt".into())));
    assert_eq!((homes.whose(&demo), homes.whose(&homes.projects.join("no-home/file"))), (None, None));

    for (says, text) in [("is the folder of /another", r#"{"path":"/another"}"#), ("is damaged", "{"), ("names no project", "{}")] {
        fs::write(home.at(PROJECT_NAME), text).unwrap();
        let e = Project::open(&demo, &homes, wait(SECOND)).unwrap_err();
        assert!(e.code == Code::Io && e.to_string().contains(says), "{says}: {e}");
    }
    // As the error says.
    remove_tree(&home.dir).unwrap();
    Project::open(&demo, &homes, wait(SECOND)).unwrap().close().unwrap();
    remove_tree(&at).unwrap();
}

#[test]
fn the_log_to_read_is_the_last_failures_until_that_command_passes() {
    let at = temp_dir("log").canonicalize().unwrap();
    let home = homes(&at).of(&at).unwrap();
    home.make().unwrap();
    assert_eq!(home.log().unwrap(), None);
    let log = |name: &str| {
        let path = home.at(REPORTS).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, name).unwrap();
        path
    };
    let (build, check, test) = (log("build.log"), log("check.log"), log("test.log"));
    let logged = |command: &str, path: Option<&Path>, failed: bool| {
        home.logged(command, path, failed).unwrap();
        home.log().unwrap()
    };
    assert_eq!(logged("build", Some(&build), false).as_ref(), Some(&build));
    assert_eq!(logged("check", Some(&check), true).as_ref(), Some(&check));
    assert_eq!(logged("test", Some(&test), false).as_ref(), Some(&check), "another command that passed");
    assert_eq!(logged("build", Some(&build), true).as_ref(), Some(&build), "a later failure");
    assert_eq!(logged("build", Some(&build), false).as_ref(), Some(&build), "its own pass");
    // A check that passes leaves no log.
    logged("check", Some(&check), true);
    fs::remove_file(&check).unwrap();
    assert_eq!(home.log().unwrap(), None, "a log that is gone");
    logged("test", Some(&test), false);
    assert_eq!(logged("check", None, false).as_ref(), Some(&test));
    remove_tree(&at).unwrap();
}
