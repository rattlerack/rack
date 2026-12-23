# buzztail

CRC-32/ISO-HDLC, the checksum of zlib, PNG and Ethernet, written in Rattle.

```rattle
pub fn checksum(bytes: &[u8]) -> u32
```

The checksum uses the reflected polynomial 0xedb88320, starts from 0xffffffff and ends with an XOR
of 0xffffffff. The checksum of no bytes is 0, and that of the ASCII text `123456789` is
0xcbf43926.

## What is proved

- `checksum` returns exactly `specs.checksum bytes`, the bitwise reference model in
  `specs/Crc32.antt`: each step shifts the reflected register one bit to the right and folds the
  polynomial in when that bit was set, eight steps a byte.
- `lemmas/Bounds.antt`: the model's checksum of a list of bytes is below 2^32.

Every proof was checked by the Rattle research toolchain of SDK 0.1.0, under the trust assumptions
of that SDK's proof report. A CRC detects accidental changes only: it authenticates nothing. This is
not a production-safety guarantee.
