//! rack on a journey's world: its own command line, terminal and signals, with the registry served
//! by this process and the sandbox played from a script.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_cli::{Attached, Context};
use rack_journeys::{Build, Forged, Registry, Scripted, manager};
use rack_transport::Cancel;

fn main() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: the journeys start this"));
    let (at, issued) = (PathBuf::from(var("RACK_WORLD")), rack_schema::parse_time(&var("RACK_WORLD_ISSUED")).expect("a time"));
    let mut ran = std::fs::OpenOptions::new().create(true).append(true).open(at.join("ran")).expect("the world's folder");
    let line = format!("{} {}\n", std::process::id(), std::env::args().skip(1).collect::<Vec<_>>().join(" "));
    std::io::Write::write_all(&mut ran, line.as_bytes()).expect("the world's folder");
    drop(ran);
    let pace = std::env::var("RACK_WORLD_PACE_MS").ok().map(|ms| Duration::from_millis(ms.parse().expect("milliseconds")));
    let (mut registry, script) = (Registry::new(issued, pace), Scripted::from_env());
    if let Ok(to) = std::env::var("RACK_WORLD_CATALOG") {
        let forged = std::env::var("RACK_WORLD_FORGED").ok().map(|what| match what.as_str() {
            "program" => Forged::Program,
            "can" => Forged::Can,
            "catalog" => Forged::Catalog,
            other => panic!("nobody forges {other:?}"),
        });
        registry.advance(to.parse().expect("a catalog's number"), forged);
    }
    if let Ok(toolchain) = std::env::var("RACK_WORLD_PROMOTED") {
        registry.promote(&toolchain);
    }
    if let Ok(name) = std::env::var("RACK_WORLD_LOST") {
        registry.lose(&name);
    }
    if std::env::var_os("RACK_WORLD_NO_NETWORK").is_some() {
        registry.origin.server.stop();
    }
    if script.build == Build::Panics {
        // A report that takes a moment to be read: nothing may be drawn over it meanwhile.
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            report(info);
            std::thread::sleep(Duration::from_millis(400));
        }));
    }
    let cancel = Cancel::new();
    rack_cli::signals::watch(&cancel);
    let ctx = Context {
        stdout: Arc::new(Mutex::new(std::io::stdout())),
        stderr: Arc::new(Mutex::new(std::io::stderr())),
        getenv: &|k| std::env::var_os(k),
        environment: &|_, progress| manager(&at, &registry, progress),
        sandbox: &|| Ok(Box::new(script) as Box<dyn rack_bazel::Confine>),
        cancel: &cancel,
        cwd: std::env::current_dir().map_err(|e| e.to_string()),
        program: std::env::current_exe().map_err(|e| e.to_string()),
        releases: None,
        attached: Attached::now(),
        background: &|_: &Path| Ok(()),
        browse: &|_: &Path| Err(rack_cli::Unshown::Failed(std::io::Error::other("a journey has no browser"))),
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let status = rack_cli::run(&ctx, &args);
    std::process::exit(status);
}
