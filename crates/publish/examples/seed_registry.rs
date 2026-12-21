//! Makes the registry testdata/publish records snapshots of:
//! `seed_registry DIR publish` publishes the seed libraries in DIR/repo, and
//! `seed_registry DIR yank` then yanks rt_hex 1.0.0 there. testdata/README.md says how.

#[path = "../tests/seed_registry/mod.rs"]
mod seed_registry;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, dir, stage] = args.as_slice() else {
        eprintln!("usage: seed_registry DIR publish|yank");
        std::process::exit(2);
    };
    let dir = std::path::Path::new(dir);
    match stage.as_str() {
        "publish" => {
            for (name, release) in seed_registry::publish_seeds(dir) {
                std::fs::write(dir.join(format!("{name}-release.json")), release).unwrap();
            }
        }
        "yank" => seed_registry::yank(dir),
        _ => {
            eprintln!("usage: seed_registry DIR publish|yank");
            std::process::exit(2);
        }
    }
}
