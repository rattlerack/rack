//! A release names its commit in RACK_COMMIT, which is refused here unless it is one in full.

fn main() {
    println!("cargo::rerun-if-env-changed=RACK_COMMIT");
    if let Ok(commit) = std::env::var("RACK_COMMIT") {
        let full = commit.len() == 40 && commit.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        assert!(full, "RACK_COMMIT is {commit:?}, and not the 40 lower-case hexadecimal digits of a commit");
    }
}
