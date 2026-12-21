//! The Rust package lungo generates from rack's Lean model (`formal/` at the repository's root),
//! for the tests that check rack's decisions against it. rack's crates never link it.

lungo::include_lean!("rack_formal");
