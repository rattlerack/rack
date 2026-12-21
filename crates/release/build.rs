//! Bakes the release line a released rack carries (src/line.rs says what it is and checks it).

#[path = "src/line.rs"]
#[allow(dead_code)]
mod line;

fn main() {
    println!("cargo::rerun-if-changed=src/line.rs");
    for name in line::INPUTS {
        println!("cargo::rerun-if-env-changed={name}");
    }
    match line::bake(&|name| std::env::var(name).unwrap_or_default()) {
        Ok(Some(baked)) => println!("cargo::rustc-env=RACK_BAKED_RELEASE_LINE={baked}"),
        Ok(None) => {}
        Err(why) => panic!("{why}"),
    }
}
