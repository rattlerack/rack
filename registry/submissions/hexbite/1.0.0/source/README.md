# hexbite

Hexadecimal text for bytes, written in Rattle.

```rattle
pub fn encode(bytes: &[u8]) -> Result<String, HexError>
pub fn decode(text: &str) -> Result<Vec<u8>, HexError>
pub fn decode_digits(digits: &[u8]) -> Result<Vec<u8>, HexError>
pub enum HexError { InvalidHex, TooLarge }
pub const MAX_BYTES: usize = 65536;
```

`encode` writes two lowercase ASCII digits for each byte, high digit first. `decode` reads digits
of either case back, and refuses an odd number of digits or any other character with `InvalidHex`.
Both refuse more than 65536 bytes with `TooLarge`; `decode` checks the length before it reads a
digit. `decode_digits` is `decode` for text held as bytes. No bytes encode to the empty text, which
decodes to no bytes.

## What is proved

- `encode` returns exactly `specs.encoded bytes`, and `decode` and `decode_digits` exactly
  `specs.decoded text`, the models in `specs/Hex.antt`.
- `lemmas/Roundtrip.antt`: decoding what `hex` wrote for a list of bytes gives back those bytes
  (`hex-unhex`), and that text has two digits for each byte (`hex-length`). With the contracts, a
  payload of at most 65536 bytes that `encode` writes, `decode` reads back unchanged.

Every proof was checked by the Rattle research toolchain of SDK 0.1.0, under the trust assumptions
of that SDK's proof report. This is not a production-safety guarantee.
