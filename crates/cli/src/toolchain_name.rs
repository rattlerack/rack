// The form of a published toolchain's file name, which build.rs reads of toolchain.txt.

/// The version and the SHA-256 in the file name of a published toolchain, or none when it is no such name.
fn parse(name: &str) -> Option<(&str, &str)> {
    let (id, sha256) = name.strip_prefix("toolchain-")?.strip_suffix(".tar.gz")?.split_once("-linux-x86_64-avx2-")?;
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (n == "0" || !n.starts_with('0'));
    let digest = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (id.split('.').count() == 3 && id.split('.').all(number) && digest).then_some((id, sha256))
}
