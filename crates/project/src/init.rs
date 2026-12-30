//! rack init (specification section 8.2): a new project from a kind's template.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{Manifest, ToolchainManifest};

use crate::generate::{BUILD_FILE, MODULE_FILE, generate_build, generate_module};
use crate::manifest::MANIFEST_FILE;
use crate::skills::Skills;
use crate::txn::{make_temp_dir, write_new};
use crate::{TEMP_PREFIX, sync_dir};

/// A new project's own version.
pub const INITIAL_VERSION: &str = "0.1.0";

/// rack init's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitResult {
    pub path: PathBuf,
    pub name: String,
    pub toolchain: String,
    /// The files and links of an agent's skills that were made with it, in the project or at the top of its workspace.
    pub skills: Vec<PathBuf>,
}

/// The project templates rack init copies (sections 8.2 and 10): templates/bin and
/// templates/lib of the repository, by path under templates/. A file's text may name the
/// project as {{name}} and its toolchain as {{toolchain}}; a file named gitignore becomes the project's
/// .gitignore.
pub const TEMPLATES: &[(&str, &[u8])] = &[
    ("bin/README.md", include_bytes!("../../../templates/bin/README.md")),
    ("bin/gitignore", include_bytes!("../../../templates/bin/gitignore")),
    ("bin/proofs/Lib.antt", include_bytes!("../../../templates/bin/proofs/Lib.antt")),
    ("bin/specs/Lib.antt", include_bytes!("../../../templates/bin/specs/Lib.antt")),
    ("bin/src/main.rt", include_bytes!("../../../templates/bin/src/main.rt")),
    ("lib/LICENSE", include_bytes!("../../../templates/lib/LICENSE")),
    ("lib/README.md", include_bytes!("../../../templates/lib/README.md")),
    ("lib/gitignore", include_bytes!("../../../templates/lib/gitignore")),
    ("lib/proofs/Lib.antt", include_bytes!("../../../templates/lib/proofs/Lib.antt")),
    ("lib/specs/Allows.antt", include_bytes!("../../../templates/lib/specs/Allows.antt")),
    ("lib/specs/Lib.antt", include_bytes!("../../../templates/lib/specs/Lib.antt")),
    ("lib/src/lib.rt", include_bytes!("../../../templates/lib/src/lib.rt")),
];

fn exists(dest: &Path) -> Error {
    Error::new(Code::InvalidArgument, format!("{} already exists: rack init makes a new folder and overwrites nothing", dest.display())).with("path", dest.display().to_string())
}

/// A kind's template files, by slash-separated path, with {{name}} and {{toolchain}} filled in.
fn template_files(kind: &str, name: &str, toolchain_id: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    let prefix = format!("{kind}/");
    let mut files = BTreeMap::new();
    for (path, data) in TEMPLATES {
        let Some(rel) = path.strip_prefix(&prefix) else { continue };
        let rel = match rel.rsplit_once('/') {
            Some((dir, "gitignore")) => format!("{dir}/.gitignore"),
            None if rel == "gitignore" => ".gitignore".to_string(),
            _ => rel.to_string(),
        };
        let text = std::str::from_utf8(data).map_err(|e| Error::wrap(Code::Internal, e, format!("template {path} is not UTF-8")))?;
        files.insert(rel, text.replace("{{name}}", name).replace("{{toolchain}}", toolchain_id).into_bytes());
    }
    if files.is_empty() {
        return Err(Error::new(Code::Internal, format!("this rack has no {kind} template")));
    }
    Ok(files)
}

/// Renames `from` to `to`, failing with EEXIST when `to` exists, even as an empty folder.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let to = CString::new(to.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // The system call itself: the musl that Rust's static target links has no renameat2 function.
    // SAFETY: both paths are NUL-terminated and alive for the call, whose arguments are renameat2(2)'s.
    #[cfg(target_os = "linux")]
    let r = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) };
    // SAFETY: both paths are NUL-terminated and alive for the call.
    #[cfg(target_os = "macos")]
    let r = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Syncs every folder under `root`, so that its entries are on disk before the tree is renamed
/// into place.
fn sync_tree(root: &Path) -> Result<()> {
    sync_dir(root)?;
    for e in fs::read_dir(root).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", root.display())))? {
        let e = e.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", root.display())))?;
        if e.file_type().map_err(|err| Error::wrap(Code::Io, err, format!("cannot read {}", e.path().display())))?.is_dir() {
            sync_tree(&e.path())?;
        }
    }
    Ok(())
}

/// What a new library's description says around its name, and where its homepage is: on a host that no one can have.
const DESCRIPTION_AROUND: [&str; 2] = ["Describe ", " here, in 1 to 256 characters"];
const HOMEPAGE_SITE: &str = "https://example.test/";

/// The fields of a manifest that still say what rack init wrote for the author to replace, under this name or an earlier one.
pub fn left_as_made(m: &Manifest) -> Vec<&'static str> {
    let [before, after] = DESCRIPTION_AROUND;
    let description = m.description.as_ref().is_some_and(|d| d.starts_with(before) && d.ends_with(after));
    let homepage = m.homepage.as_ref().is_some_and(|h| h.starts_with(HOMEPAGE_SITE));
    [("description", description), ("homepage", homepage)].into_iter().filter(|(_, left)| *left).map(|(field, _)| field).collect()
}

/// What every new project's manifest says, of a valid name and kind.
pub(crate) fn new_manifest(name: &str, kind: &str, toolchain: &str) -> Result<Manifest> {
    if kind != "bin" && kind != "lib" {
        return Err(Error::new(Code::InvalidArgument, format!("--kind is {kind:?}: it must be bin or lib")).with("kind", kind));
    }
    let mut m = Manifest::new(name, kind, INITIAL_VERSION, toolchain);
    // Proofs then know the value of each constant, those of a crate above too. For a crate without constants it changes nothing.
    m.const_eval = true;
    m.check().map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{name:?} is not a valid project name")).with("name", name))?;
    Ok(m)
}

/// The folder that a new project's is made in, and the project's own, where nothing may be.
fn place(parent: &Path, name: &str) -> Result<(PathBuf, PathBuf)> {
    let parent = std::path::absolute(parent).map_err(|e| Error::wrap(Code::Io, e, "cannot resolve the current folder"))?;
    let dest = parent.join(name);
    match fs::symlink_metadata(&dest) {
        Ok(_) => Err(exists(&dest)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((parent, dest)),
        Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot inspect {}", dest.display()))),
    }
}

/// Refuses a new project that [`init`] would refuse with any toolchain, before one is fetched for it.
pub fn check_new(parent: &Path, name: &str, kind: &str, toolchain: &str) -> Result<()> {
    new_manifest(name, kind, toolchain)?;
    place(parent, name).map(drop)
}

/// Makes the project `name` of kind bin or lib in a new folder of that name under `parent`, for
/// the installed toolchain whose toolchain.json is `toolchain` (section 8.2): its rack.toml, the kind's
/// template, the generated MODULE.bazel and BUILD.bazel, a .gitignore and a README. It makes no
/// lock. The project is assembled in a temporary folder and renamed into place only when
/// complete, and never over anything that exists.
pub fn init(parent: &Path, name: &str, kind: &str, toolchain: &ToolchainManifest) -> Result<InitResult> {
    init_with_skills(parent, name, kind, toolchain, None)
}

/// [`init`], with an agent's skills in the project when they are given.
pub fn init_with_skills(parent: &Path, name: &str, kind: &str, toolchain: &ToolchainManifest, skills: Option<&Skills>) -> Result<InitResult> {
    let mut m = new_manifest(name, kind, &toolchain.id)?;
    if kind == "lib" {
        // What publishing needs: its author replaces the description and the homepage, and the
        // licence is that of the template's LICENSE.
        m.description = Some(DESCRIPTION_AROUND.join(name));
        m.homepage = Some(format!("{HOMEPAGE_SITE}{name}"));
        m.license = Some("Apache-2.0".to_string());
    }
    let module = generate_module(&m, toolchain)?;
    let (parent, dest) = place(parent, name)?;
    let temp = make_temp_dir(&parent, &format!("{TEMP_PREFIX}{name}-")).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make the project in {}", parent.display())))?;
    let made = (|| {
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o755)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make the project in {}", parent.display())))?;
        let mut files = template_files(kind, name, &toolchain.id)?;
        let shown = crate::Shown::of(files.iter().map(|(rel, data)| (rel.as_str(), data.as_slice())));
        files.insert(MANIFEST_FILE.to_string(), m.text().into_bytes());
        files.insert(MODULE_FILE.to_string(), module);
        files.insert(BUILD_FILE.to_string(), generate_build(&m, shown)?);
        files.extend(skills.map(Skills::all).unwrap_or_default());
        for (rel, data) in &files {
            write_new(&temp.join(rel), data)?;
        }
        if skills.is_some() {
            Skills::link(&temp)?;
        }
        sync_tree(&temp)?;
        rename_no_replace(&temp, &dest).map_err(|e| match e.raw_os_error() {
            Some(libc::EEXIST) | Some(libc::ENOTEMPTY) => exists(&dest),
            _ => Error::wrap(Code::Io, e, format!("cannot move the new project to {}", dest.display())),
        })
    })();
    if let Err(e) = made {
        let _ = crate::remove_tree(&temp);
        return Err(e);
    }
    sync_dir(&parent)?;
    let skills = skills.map(Skills::paths).unwrap_or_default().iter().map(|p| dest.join(p)).collect();
    Ok(InitResult { path: dest, name: name.to_string(), toolchain: toolchain.id.clone(), skills })
}
