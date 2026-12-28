---
title: Hash and encode data in Rattle
description: Compute SHA-256 and CRC-32 of a file in a Rattle program, and turn bytes into hexadecimal and Base64 and back, with crates whose proofs are checked.
order: 8
---

This guide computes checksums of a file, and writes bytes as text and reads them back. It assumes [rack](install-rack.md). Four crates do the
work, and you add those that you need:

| To | Crate | Call |
|---|---|---|
| Hash with SHA-2, for integrity and signatures | [shed](https://rattlerack.com/cans/shed) | `shed::sha256(data)`, and its siblings to SHA-512 |
| Find damage in transfer, as zlib and PNG do | [buzztail](https://rattlerack.com/cans/buzztail) | `buzztail::checksum(data)`, a CRC-32 |
| Write bytes as hexadecimal, and read them | [hexbite](https://rattlerack.com/cans/hexbite) | `hexbite::encode(data)`, `hexbite::decode(text)` |
| Write bytes as Base64, and read them | [basilisk](https://rattlerack.com/cans/basilisk) | `basilisk::STANDARD.encode(data)`, `basilisk::STANDARD.decode(text)` |

## Make the program

```sh
rack init sums --kind bin
cd sums
rack add shed@0.3.73
rack add buzztail@0.5.37
rack add hexbite@0.6.42
rack add basilisk@0.8.150
```

Put this in `src/main.rt`:

```rattle
//! Prints the checksums of a file.

/// `bytes` as hexadecimal digits. A digest is far shorter than what
/// hexbite refuses.
fn digits(bytes: &[u8]) -> String {
    hexbite::encode(bytes).unwrap_or(String::new())
}

#[unconfined]
fn main() -> u8 {
    let mut arguments = std::env::args();
    arguments.next();
    let Some(path) = arguments.next() else {
        eprintln!("usage: sums FILE");
        return 2;
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("sums: {}: {}", path, error);
            return 1;
        }
    };
    let digest = shed::sha256(&bytes);
    println!("SHA-256  {}", digits(&digest));
    println!("Base64   {}", basilisk::STANDARD.encode(&digest));
    println!("CRC-32   {}", digits(&buzztail::checksum(&bytes).to_be_bytes()));
    0
}

#[test]
fn reads_back_what_it_writes() {
    let digest = shed::sha256(b"Rattle");
    assert!(hexbite::decode(&digits(&digest)).unwrap() == digest.to_vec());
    let text = basilisk::STANDARD.encode(&digest);
    assert!(basilisk::STANDARD.decode(text.as_bytes()).unwrap() == digest.to_vec());
}
```

## Run it

```sh
rack lock
rack test
rack build
printf 'Rattle\n' > word.txt
"$(rack path)" word.txt
```

```text
SHA-256  b4f7bfc51715596c8bfcf095fd68b531d09c4058d1ca78e31df6ada15813e3ef
Base64   tPe/xRcVWWyL/PCV/Wi1MdCcQFjRynjjHfatoVgT4+8=
CRC-32   bb13ce63
```

`sha256sum word.txt` prints the same digest.

## Hash a large file

`std::fs::read` holds the whole file in memory. For a large one, read pieces and give each to a hasher:

```rattle
/// The SHA-256 digest of the file at `path`, read in pieces.
#[unconfined]
fn digest_of(path: &str) -> std::io::Result<[u8; 32]> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = shed::Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            return Ok(hasher.finish());
        }
        hasher.update(&buffer[..count]);
    }
}
```

`basilisk::Encoder` and `Decoder` take pieces in the same way.

## Read text that may be wrong

`decode` refuses what is not exactly right, and says why. `hexbite::decode` takes digits of either case, and gives `InvalidHex` for anything else.
Both its functions take at most 65,536 bytes at a time, and give `TooLarge` beyond that.
`basilisk::STANDARD.decode` asks for padding and allows no line breaks; for the looser Base64 of `data:` URLs, use `basilisk::decode_forgiving`. For URLs and file
names there is `basilisk::URL_SAFE`.

## Choose the right one

- A **CRC-32** finds damage and stops nobody: whoever changes the data can make its checksum fit. Use SHA-2 where somebody might want to deceive you.
- **SHA-2** is not for storing passwords, which need a hash made to be slow, and not by itself a proof of who wrote something.
- **Hexadecimal and Base64** hide nothing: anybody can read them back.
