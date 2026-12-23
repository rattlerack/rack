# tincan

Frames for byte payloads, written in Rattle on [hexbite](https://github.com/jowharshamshiri/hexbite)
and [buzztail](https://github.com/jowharshamshiri/buzztail).

```rattle
pub fn encode(bytes: &[u8]) -> Result<String, PacketError>
pub fn decode(frame: &str) -> Result<Vec<u8>, PacketError>
pub enum PacketError { InvalidFrame, InvalidChecksum, TooLarge }
pub const MAX_BYTES: usize = 65536;
```

A frame is the payload as lowercase hexadecimal, the delimiter `:`, and the payload's
CRC-32/ISO-HDLC as exactly eight lowercase hexadecimal digits, zero padded. The frame of no bytes
is `:00000000`, and that of the ASCII text `Rattle` is `526174746c65:17e31099`.

`decode` accepts exactly one delimiter and strictly lowercase, canonical digits. It returns
`InvalidFrame` for anything else, `InvalidChecksum` for a well-formed frame whose checksum is not
the payload's, and `TooLarge` for a payload of more than 65536 bytes, which it checks before it
reads a digit.

## What is proved

- `encode` returns exactly `specs.encoded bytes`, and `decode` exactly `specs.decoded frame`, the
  models in `specs/Packet.antt`.
- `lemmas/Frames.antt`: the frame of a payload of at most 65536 bytes decodes to that payload
  (`frame-decodes`), and a frame of that payload whose checksum digits spell any other 32-bit value
  decodes to `InvalidChecksum` (`wrong-checksum`).

The CRC detects accidental changes only: a frame is not authenticated. Every proof was checked by
the Rattle research toolchain of SDK 0.1.0, under the trust assumptions of that SDK's proof report.
This is not a production-safety guarantee.
