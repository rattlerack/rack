//! Writes each target's seed inputs to DIR/TARGET/: `seeds DIR`.

use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("usage: seeds DIR"));
    for (target, _, seeds) in rack_fuzz::targets() {
        let corpus = dir.join(target);
        std::fs::create_dir_all(&corpus).unwrap_or_else(|e| panic!("{}: {e}", corpus.display()));
        for (i, seed) in seeds.iter().enumerate() {
            std::fs::write(corpus.join(format!("seed-{i}")), seed).expect("a seed written");
        }
    }
}
