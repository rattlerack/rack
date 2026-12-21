//! Standard, padded base64 (RFC 4648 section 4), the one spelling rack writes and accepts.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes `data` as standard, padded base64.
pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

/// The most bytes a padded encoding of `n` characters decodes to, as Go's
/// `base64.StdEncoding.DecodedLen` counts them.
pub fn decoded_len(n: usize) -> usize {
    n / 4 * 3
}

/// Decodes standard, padded base64 and refuses every other spelling of the same bytes:
/// whitespace, missing or extra padding, the URL-safe alphabet, and non-zero bits after the
/// last byte. It is Go's `base64.StdEncoding.Strict().DecodeString` followed by the check
/// that encoding the result gives `s` back.
pub fn decode_canonical(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let value = |c: u8| ALPHABET.iter().position(|&a| a == c).map(|v| v as u32);
    let mut out = Vec::with_capacity(decoded_len(b.len()));
    for (i, quad) in b.chunks(4).enumerate() {
        let last = i == b.len() / 4 - 1;
        let pad = quad.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &quad[..4 - pad] {
            n = n << 6 | value(c)?;
        }
        n <<= 6 * pad as u32;
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        // The bits after the last byte must be zero.
        if pad == 2 && n & 0xFFFF != 0 || pad == 1 && n & 0xFF != 0 {
            return None;
        }
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_canonical_spelling_decodes() {
        for (s, want) in [("", &b""[..]), ("e30=", b"{}"), ("Zg==", b"f"), ("Zm8=", b"fo"), ("Zm9v", b"foo"), ("+/+/", &[0xfb, 0xff, 0xbf][..])] {
            assert_eq!(decode_canonical(s).as_deref(), Some(want), "{s}");
            assert_eq!(encode(want), s);
        }
        for s in ["e30", "e3-_", "e31=", "Zh==", "Zm9=", "Zg=", "Zg===", "Zg==Zg==", "Zm9v\n", " Zm9v", "Z=g="] {
            assert_eq!(decode_canonical(s), None, "{s}");
        }
    }
}
