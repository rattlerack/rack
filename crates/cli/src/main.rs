//! The rack executable. Started as the sandbox's init (section S05), it runs the init; otherwise
//! it runs one rack invocation, which the terminal's signals reach, and exits with its status. One that
//! confines what it runs is first put in a scope of its own.

use std::sync::{Arc, Mutex};

use rack_cli::{Attached, Context, Out};
use rack_transport::Cancel;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(rack_bazel::INIT_COMMAND) {
        std::process::exit(rack_bazel::init(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some(rack_bazel::TERMINAL_COMMAND) {
        std::process::exit(rack_bazel::terminal(&args[2..]));
    }
    #[cfg(target_os = "linux")]
    if rack_cli::confines(&args[1..]) {
        rack_bazel::enter_scope(&args[1..]);
    }
    let cancel = Cancel::new();
    rack_cli::signals::watch(&cancel);
    let stdout: Out = Arc::new(Mutex::new(std::io::stdout()));
    let stderr: Out = Arc::new(Mutex::new(std::io::stderr()));
    let getenv = |k: &str| std::env::var_os(k);
    let releases = match rack_release::baked().map(rack_cli::ReleaseSource::new).transpose() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(e.code.exit_status());
        }
    };
    let ctx = Context {
        stdout,
        stderr,
        getenv: &getenv,
        environment: &rack_cli::system_manager,
        sandbox: &|| rack_bazel::Sandbox::new().map(|s| Box::new(s) as Box<dyn rack_bazel::Confine>),
        cancel: &cancel,
        cwd: std::env::current_dir().map_err(|e| e.to_string()),
        program: std::env::current_exe().map_err(|e| e.to_string()),
        releases,
        toolchain: rack_cli::TOOLCHAIN,
        attached: Attached::now(),
        background: &rack_cli::start_background_check,
        browse: &rack_cli::browse,
    };
    let code = rack_cli::run(&ctx, &args[1..]);
    std::process::exit(code);
}
