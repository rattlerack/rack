//! DEFLATE (RFC 1951) at Go's `compress/flate` BestCompression, ported line for line so that a
//! package archive's bytes, and so its SHA-256, are the ones that package writes: the same hash
//! chains, lazy matching, block splitting and Huffman code construction. Only the level rack uses
//! is here. Derived from the Go standard library (BSD-3-Clause, Copyright 2009 The Go Authors;
//! see NOTICE).

// --- tokens (token.go) --------------------------------------------------------------------

const LENGTH_SHIFT: u32 = 22;
const OFFSET_MASK: u32 = (1 << LENGTH_SHIFT) - 1;
const MATCH_TYPE: u32 = 1 << 30;

#[rustfmt::skip]
const LENGTH_CODES: [u8; 256] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 8,
    9, 9, 10, 10, 11, 11, 12, 12, 12, 12,
    13, 13, 13, 13, 14, 14, 14, 14, 15, 15,
    15, 15, 16, 16, 16, 16, 16, 16, 16, 16,
    17, 17, 17, 17, 17, 17, 17, 17, 18, 18,
    18, 18, 18, 18, 18, 18, 19, 19, 19, 19,
    19, 19, 19, 19, 20, 20, 20, 20, 20, 20,
    20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    21, 21, 21, 21, 21, 21, 21, 21, 21, 21,
    21, 21, 21, 21, 21, 21, 22, 22, 22, 22,
    22, 22, 22, 22, 22, 22, 22, 22, 22, 22,
    22, 22, 23, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 27, 27, 27, 27, 27, 27,
    27, 27, 27, 27, 27, 27, 27, 27, 27, 27,
    27, 27, 27, 27, 27, 27, 27, 27, 27, 27,
    27, 27, 27, 27, 27, 28,
];

#[rustfmt::skip]
const OFFSET_CODES: [u8; 256] = [
    0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7,
    8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11,
    12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12,
    12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 12,
    13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13,
    13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13,
    14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
    14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
    14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
    14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
];

fn literal_token(literal: u32) -> u32 {
    literal
}

fn match_token(xlength: u32, xoffset: u32) -> u32 {
    MATCH_TYPE + (xlength << LENGTH_SHIFT) + xoffset
}

fn token_length(t: u32) -> u32 {
    (t - MATCH_TYPE) >> LENGTH_SHIFT
}

fn token_offset(t: u32) -> u32 {
    t & OFFSET_MASK
}

fn length_code(len: u32) -> u32 {
    LENGTH_CODES[len as usize] as u32
}

fn offset_code(off: u32) -> u32 {
    if off < OFFSET_CODES.len() as u32 {
        return OFFSET_CODES[off as usize] as u32;
    }
    if off >> 7 < OFFSET_CODES.len() as u32 {
        return OFFSET_CODES[(off >> 7) as usize] as u32 + 14;
    }
    OFFSET_CODES[(off >> 14) as usize] as u32 + 28
}

// --- Huffman codes (huffman_code.go) -------------------------------------------------------

const MAX_NUM_LIT: usize = 286;
const MAX_BITS_LIMIT: usize = 16;

#[derive(Clone, Copy, Default)]
struct Hcode {
    code: u16,
    len: u16,
}

#[derive(Clone, Copy)]
struct LiteralNode {
    literal: u16,
    freq: i32,
}

#[derive(Clone, Copy, Default)]
struct LevelInfo {
    level: i32,
    last_freq: i32,
    next_char_freq: i32,
    next_pair_freq: i32,
    needed: i32,
}

struct HuffmanEncoder {
    codes: Vec<Hcode>,
    bit_count: [i32; 17],
}

fn reverse_bits(number: u16, bit_length: u8) -> u16 {
    (number << (16 - bit_length as u32)).reverse_bits()
}

impl HuffmanEncoder {
    fn new(size: usize) -> HuffmanEncoder {
        HuffmanEncoder { codes: vec![Hcode::default(); size], bit_count: [0; 17] }
    }

    fn fixed_literal() -> HuffmanEncoder {
        let mut h = HuffmanEncoder::new(MAX_NUM_LIT);
        for ch in 0..MAX_NUM_LIT as u16 {
            let (bits, size) = match ch {
                0..=143 => (ch + 48, 8),
                144..=255 => (ch + 400 - 144, 9),
                256..=279 => (ch - 256, 7),
                _ => (ch + 192 - 280, 8),
            };
            h.codes[ch as usize] = Hcode { code: reverse_bits(bits, size as u8), len: size };
        }
        h
    }

    fn fixed_offset() -> HuffmanEncoder {
        let mut h = HuffmanEncoder::new(30);
        for ch in 0..30u16 {
            h.codes[ch as usize] = Hcode { code: reverse_bits(ch, 5), len: 5 };
        }
        h
    }

    fn bit_length(&self, freq: &[i32]) -> i64 {
        let mut total = 0i64;
        for (i, &f) in freq.iter().enumerate() {
            if f != 0 {
                total += f as i64 * self.codes[i].len as i64;
            }
        }
        total
    }

    /// The number of literals of each bit length. `list` holds the literals of non-zero
    /// frequency, by increasing frequency, and at least three of them.
    fn bit_counts(&mut self, list: &mut Vec<LiteralNode>, mut max_bits: i32) -> Vec<i32> {
        assert!((max_bits as usize) < MAX_BITS_LIMIT, "flate: maxBits too large");
        let n = list.len() as i32;
        list.push(LiteralNode { literal: u16::MAX, freq: i32::MAX });
        if max_bits > n - 1 {
            max_bits = n - 1;
        }
        let mut levels = [LevelInfo::default(); MAX_BITS_LIMIT];
        let mut leaf_counts = [[0i32; MAX_BITS_LIMIT]; MAX_BITS_LIMIT];
        for level in 1..=max_bits {
            let l = level as usize;
            levels[l] = LevelInfo {
                level,
                last_freq: list[1].freq,
                next_char_freq: list[2].freq,
                next_pair_freq: list[0].freq.wrapping_add(list[1].freq),
                needed: 0,
            };
            leaf_counts[l][l] = 2;
            if level == 1 {
                levels[l].next_pair_freq = i32::MAX;
            }
        }
        levels[max_bits as usize].needed = 2 * n - 4;

        let mut level = max_bits;
        loop {
            let l = level as usize;
            if levels[l].next_pair_freq == i32::MAX && levels[l].next_char_freq == i32::MAX {
                levels[l].needed = 0;
                levels[l + 1].next_pair_freq = i32::MAX;
                level += 1;
                continue;
            }
            let prev_freq = levels[l].last_freq;
            if levels[l].next_char_freq < levels[l].next_pair_freq {
                let n = leaf_counts[l][l] + 1;
                levels[l].last_freq = levels[l].next_char_freq;
                leaf_counts[l][l] = n;
                levels[l].next_char_freq = list[n as usize].freq;
            } else {
                levels[l].last_freq = levels[l].next_pair_freq;
                let (lower, upper) = leaf_counts.split_at_mut(l);
                upper[0][..l].copy_from_slice(&lower[l - 1][..l]);
                levels[levels[l].level as usize - 1].needed = 2;
            }
            levels[l].needed -= 1;
            if levels[l].needed == 0 {
                if levels[l].level == max_bits {
                    break;
                }
                levels[l + 1].next_pair_freq = prev_freq.wrapping_add(levels[l].last_freq);
                level += 1;
            } else {
                while levels[level as usize - 1].needed > 0 {
                    level -= 1;
                }
            }
        }
        assert_eq!(leaf_counts[max_bits as usize][max_bits as usize], n, "leafCounts[maxBits][maxBits] != n");

        let counts = leaf_counts[max_bits as usize];
        let mut bits = 1usize;
        let mut level = max_bits as usize;
        while level > 0 {
            self.bit_count[bits] = counts[level] - counts[level - 1];
            bits += 1;
            level -= 1;
        }
        list.pop();
        self.bit_count[..=max_bits as usize].to_vec()
    }

    fn assign_encoding_and_size(&mut self, bit_count: &[i32], list: &[LiteralNode]) {
        let mut code: u16 = 0;
        let mut list = list;
        for (n, &bits) in bit_count.iter().enumerate() {
            code <<= 1;
            if n == 0 || bits == 0 {
                continue;
            }
            let mut chunk = list[list.len() - bits as usize..].to_vec();
            chunk.sort_by_key(|node| node.literal);
            for node in &chunk {
                self.codes[node.literal as usize] = Hcode { code: reverse_bits(code, n as u8), len: n as u16 };
                code = code.wrapping_add(1);
            }
            list = &list[..list.len() - bits as usize];
        }
    }

    /// Makes this the minimum code for the frequencies, no code longer than `max_bits`.
    fn generate(&mut self, freq: &[i32], max_bits: i32) {
        let mut list = Vec::with_capacity(freq.len() + 1);
        for (i, &f) in freq.iter().enumerate() {
            if f != 0 {
                list.push(LiteralNode { literal: i as u16, freq: f });
            } else {
                self.codes[i].len = 0;
            }
        }
        if list.len() <= 2 {
            for (i, node) in list.iter().enumerate() {
                self.codes[node.literal as usize] = Hcode { code: i as u16, len: 1 };
            }
            return;
        }
        list.sort_by(|a, b| a.freq.cmp(&b.freq).then(a.literal.cmp(&b.literal)));
        let bit_count = self.bit_counts(&mut list, max_bits);
        self.assign_encoding_and_size(&bit_count, &list);
    }
}

// --- the bit writer (huffman_bit_writer.go) ------------------------------------------------

const OFFSET_CODE_COUNT: usize = 30;
const END_BLOCK_MARKER: u32 = 256;
const LENGTH_CODES_START: usize = 257;
const CODEGEN_CODE_COUNT: usize = 19;
const BAD_CODE: u8 = 255;
const BUFFER_FLUSH_SIZE: usize = 240;
const BUFFER_SIZE: usize = BUFFER_FLUSH_SIZE + 8;

const LENGTH_EXTRA_BITS: [i8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const LENGTH_BASE: [u32; 29] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 255];
const OFFSET_EXTRA_BITS: [i8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
#[rustfmt::skip]
const OFFSET_BASE: [u32; 30] = [
    0x000000, 0x000001, 0x000002, 0x000003, 0x000004,
    0x000006, 0x000008, 0x00000c, 0x000010, 0x000018,
    0x000020, 0x000030, 0x000040, 0x000060, 0x000080,
    0x0000c0, 0x000100, 0x000180, 0x000200, 0x000300,
    0x000400, 0x000600, 0x000800, 0x000c00, 0x001000,
    0x001800, 0x002000, 0x003000, 0x004000, 0x006000,
];
const CODEGEN_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Which pair of codes a block is written with.
#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Fixed,
    Dynamic,
}

struct BitWriter {
    out: Vec<u8>,
    bits: u64,
    nbits: u32,
    bytes: [u8; BUFFER_SIZE],
    codegen_freq: [i32; CODEGEN_CODE_COUNT],
    nbytes: usize,
    literal_freq: Vec<i32>,
    offset_freq: Vec<i32>,
    codegen: Vec<u8>,
    literal_encoding: HuffmanEncoder,
    offset_encoding: HuffmanEncoder,
    codegen_encoding: HuffmanEncoder,
    fixed_literal: HuffmanEncoder,
    fixed_offset: HuffmanEncoder,
}

impl BitWriter {
    fn new() -> BitWriter {
        BitWriter {
            out: Vec::new(),
            bits: 0,
            nbits: 0,
            bytes: [0; BUFFER_SIZE],
            codegen_freq: [0; CODEGEN_CODE_COUNT],
            nbytes: 0,
            literal_freq: vec![0; MAX_NUM_LIT],
            offset_freq: vec![0; OFFSET_CODE_COUNT],
            codegen: vec![0; MAX_NUM_LIT + OFFSET_CODE_COUNT + 1],
            literal_encoding: HuffmanEncoder::new(MAX_NUM_LIT),
            offset_encoding: HuffmanEncoder::new(OFFSET_CODE_COUNT),
            codegen_encoding: HuffmanEncoder::new(CODEGEN_CODE_COUNT),
            fixed_literal: HuffmanEncoder::fixed_literal(),
            fixed_offset: HuffmanEncoder::fixed_offset(),
        }
    }

    fn flush(&mut self) {
        let mut n = self.nbytes;
        while self.nbits != 0 {
            self.bytes[n] = self.bits as u8;
            self.bits >>= 8;
            if self.nbits > 8 {
                self.nbits -= 8;
            } else {
                self.nbits = 0;
            }
            n += 1;
        }
        self.bits = 0;
        self.out.extend_from_slice(&self.bytes[..n]);
        self.nbytes = 0;
    }

    fn put48(&mut self) {
        let bits = self.bits;
        self.bits >>= 48;
        self.nbits -= 48;
        let mut n = self.nbytes;
        for k in 0..6 {
            self.bytes[n + k] = (bits >> (8 * k)) as u8;
        }
        n += 6;
        if n >= BUFFER_FLUSH_SIZE {
            self.out.extend_from_slice(&self.bytes[..n]);
            n = 0;
        }
        self.nbytes = n;
    }

    fn write_bits(&mut self, b: i32, nb: u32) {
        self.bits |= (b as u32 as u64) << self.nbits;
        self.nbits += nb;
        if self.nbits >= 48 {
            self.put48();
        }
    }

    fn write_code(&mut self, c: Hcode) {
        self.bits |= (c.code as u64) << self.nbits;
        self.nbits += c.len as u32;
        if self.nbits >= 48 {
            self.put48();
        }
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        let mut n = self.nbytes;
        assert!(self.nbits & 7 == 0, "flate: writeBytes with unfinished bits");
        while self.nbits != 0 {
            self.bytes[n] = self.bits as u8;
            self.bits >>= 8;
            self.nbits -= 8;
            n += 1;
        }
        if n != 0 {
            self.out.extend_from_slice(&self.bytes[..n]);
        }
        self.nbytes = 0;
        self.out.extend_from_slice(bytes);
    }

    fn generate_codegen(&mut self, num_literals: usize, num_offsets: usize, encoding: Encoding) {
        self.codegen_freq = [0; CODEGEN_CODE_COUNT];
        let (lit, off) = match encoding {
            Encoding::Dynamic => (&self.literal_encoding, &self.offset_encoding),
            Encoding::Fixed => (&self.fixed_literal, &self.fixed_offset),
        };
        let codegen = &mut self.codegen;
        for i in 0..num_literals {
            codegen[i] = lit.codes[i].len as u8;
        }
        for i in 0..num_offsets {
            codegen[num_literals + i] = off.codes[i].len as u8;
        }
        codegen[num_literals + num_offsets] = BAD_CODE;

        let mut size = codegen[0];
        let mut count: i32 = 1;
        let mut out_index = 0usize;
        let mut in_index = 1usize;
        while size != BAD_CODE {
            let next_size = codegen[in_index];
            in_index += 1;
            if next_size == size {
                count += 1;
                continue;
            }
            if size != 0 {
                codegen[out_index] = size;
                out_index += 1;
                self.codegen_freq[size as usize] += 1;
                count -= 1;
                while count >= 3 {
                    let n = count.min(6);
                    codegen[out_index] = 16;
                    out_index += 1;
                    codegen[out_index] = (n - 3) as u8;
                    out_index += 1;
                    self.codegen_freq[16] += 1;
                    count -= n;
                }
            } else {
                while count >= 11 {
                    let n = count.min(138);
                    codegen[out_index] = 18;
                    out_index += 1;
                    codegen[out_index] = (n - 11) as u8;
                    out_index += 1;
                    self.codegen_freq[18] += 1;
                    count -= n;
                }
                if count >= 3 {
                    codegen[out_index] = 17;
                    out_index += 1;
                    codegen[out_index] = (count - 3) as u8;
                    out_index += 1;
                    self.codegen_freq[17] += 1;
                    count = 0;
                }
            }
            count -= 1;
            while count >= 0 {
                codegen[out_index] = size;
                out_index += 1;
                self.codegen_freq[size as usize] += 1;
                count -= 1;
            }
            size = next_size;
            count = 1;
        }
        codegen[out_index] = BAD_CODE;
    }

    fn dynamic_size(&self, extra_bits: i64) -> (i64, usize) {
        let mut num_codegens = self.codegen_freq.len();
        while num_codegens > 4 && self.codegen_freq[CODEGEN_ORDER[num_codegens - 1]] == 0 {
            num_codegens -= 1;
        }
        let header = 3 + 5 + 5 + 4 + (3 * num_codegens as i64)
            + self.codegen_encoding.bit_length(&self.codegen_freq)
            + self.codegen_freq[16] as i64 * 2
            + self.codegen_freq[17] as i64 * 3
            + self.codegen_freq[18] as i64 * 7;
        let size = header + self.literal_encoding.bit_length(&self.literal_freq) + self.offset_encoding.bit_length(&self.offset_freq) + extra_bits;
        (size, num_codegens)
    }

    fn fixed_size(&self, extra_bits: i64) -> i64 {
        3 + self.fixed_literal.bit_length(&self.literal_freq) + self.fixed_offset.bit_length(&self.offset_freq) + extra_bits
    }

    fn write_dynamic_header(&mut self, num_literals: usize, num_offsets: usize, num_codegens: usize, eof: bool) {
        self.write_bits(if eof { 5 } else { 4 }, 3);
        self.write_bits((num_literals - 257) as i32, 5);
        self.write_bits((num_offsets - 1) as i32, 5);
        self.write_bits((num_codegens - 4) as i32, 4);
        for &order in &CODEGEN_ORDER[..num_codegens] {
            let value = self.codegen_encoding.codes[order].len;
            self.write_bits(value as i32, 3);
        }
        let mut i = 0;
        loop {
            let code_word = self.codegen[i];
            i += 1;
            if code_word == BAD_CODE {
                break;
            }
            let c = self.codegen_encoding.codes[code_word as usize];
            self.write_code(c);
            let extra = match code_word {
                16 => 2,
                17 => 3,
                18 => 7,
                _ => 0,
            };
            if extra > 0 {
                let v = self.codegen[i];
                self.write_bits(v as i32, extra);
                i += 1;
            }
        }
    }

    fn write_stored_header(&mut self, length: usize, eof: bool) {
        self.write_bits(if eof { 1 } else { 0 }, 3);
        self.flush();
        self.write_bits(length as i32, 16);
        self.write_bits(!(length as u16) as i32, 16);
    }

    fn write_fixed_header(&mut self, eof: bool) {
        self.write_bits(if eof { 3 } else { 2 }, 3);
    }

    /// Writes a block of tokens, stored, with the fixed codes or with dynamic ones, whichever is
    /// smallest. `input` is the block's bytes, when they are still in the window.
    fn write_block(&mut self, tokens: &[u32], eof: bool, input: Option<&[u8]>) {
        let mut tokens = tokens.to_vec();
        tokens.push(END_BLOCK_MARKER);
        let (num_literals, num_offsets) = self.index_tokens(&tokens);

        let mut extra_bits = 0i64;
        let stored = input.filter(|i| i.len() <= MAX_STORE_BLOCK_SIZE).map(|i| ((i.len() + 5) * 8) as i64);
        if stored.is_some() {
            for code in LENGTH_CODES_START + 8..num_literals {
                extra_bits += self.literal_freq[code] as i64 * LENGTH_EXTRA_BITS[code - LENGTH_CODES_START] as i64;
            }
            for code in 4..num_offsets {
                extra_bits += self.offset_freq[code] as i64 * OFFSET_EXTRA_BITS[code] as i64;
            }
        }
        let mut encoding = Encoding::Fixed;
        let mut size = self.fixed_size(extra_bits);

        self.generate_codegen(num_literals, num_offsets, Encoding::Dynamic);
        let freq = self.codegen_freq;
        self.codegen_encoding.generate(&freq, 7);
        let (dynamic_size, num_codegens) = self.dynamic_size(extra_bits);
        if dynamic_size < size {
            size = dynamic_size;
            encoding = Encoding::Dynamic;
        }
        if let (Some(stored_size), Some(input)) = (stored, input)
            && stored_size < size
        {
            self.write_stored_header(input.len(), eof);
            self.write_bytes(input);
            return;
        }
        match encoding {
            Encoding::Fixed => self.write_fixed_header(eof),
            Encoding::Dynamic => self.write_dynamic_header(num_literals, num_offsets, num_codegens, eof),
        }
        self.write_tokens(&tokens, encoding);
    }

    fn index_tokens(&mut self, tokens: &[u32]) -> (usize, usize) {
        self.literal_freq.iter_mut().for_each(|f| *f = 0);
        self.offset_freq.iter_mut().for_each(|f| *f = 0);
        for &t in tokens {
            if t < MATCH_TYPE {
                self.literal_freq[t as usize] += 1;
                continue;
            }
            self.literal_freq[LENGTH_CODES_START + length_code(token_length(t)) as usize] += 1;
            self.offset_freq[offset_code(token_offset(t)) as usize] += 1;
        }
        let mut num_literals = self.literal_freq.len();
        while self.literal_freq[num_literals - 1] == 0 {
            num_literals -= 1;
        }
        let mut num_offsets = self.offset_freq.len();
        while num_offsets > 0 && self.offset_freq[num_offsets - 1] == 0 {
            num_offsets -= 1;
        }
        if num_offsets == 0 {
            self.offset_freq[0] = 1;
            num_offsets = 1;
        }
        let lf = self.literal_freq.clone();
        self.literal_encoding.generate(&lf, 15);
        let of = self.offset_freq.clone();
        self.offset_encoding.generate(&of, 15);
        (num_literals, num_offsets)
    }

    fn write_tokens(&mut self, tokens: &[u32], encoding: Encoding) {
        for &t in tokens {
            let (le, oe) = match encoding {
                Encoding::Dynamic => (&self.literal_encoding, &self.offset_encoding),
                Encoding::Fixed => (&self.fixed_literal, &self.fixed_offset),
            };
            if t < MATCH_TYPE {
                let c = le.codes[t as usize];
                self.write_code(c);
                continue;
            }
            let length = token_length(t);
            let lcode = length_code(length) as usize;
            let c = le.codes[lcode + LENGTH_CODES_START];
            let offset = token_offset(t);
            let ocode = offset_code(offset) as usize;
            let oc = oe.codes[ocode];
            self.write_code(c);
            let extra_length_bits = LENGTH_EXTRA_BITS[lcode] as u32;
            if extra_length_bits > 0 {
                self.write_bits((length - LENGTH_BASE[lcode]) as i32, extra_length_bits);
            }
            self.write_code(oc);
            let extra_offset_bits = OFFSET_EXTRA_BITS[ocode] as u32;
            if extra_offset_bits > 0 {
                self.write_bits((offset - OFFSET_BASE[ocode]) as i32, extra_offset_bits);
            }
        }
    }
}

// --- the compressor (deflate.go), at BestCompression ---------------------------------------

const LOG_WINDOW_SIZE: usize = 15;
const WINDOW_SIZE: usize = 1 << LOG_WINDOW_SIZE;
const WINDOW_MASK: usize = WINDOW_SIZE - 1;
const BASE_MATCH_LENGTH: i64 = 3;
const MIN_MATCH_LENGTH: i64 = 4;
const MAX_MATCH_LENGTH: i64 = 258;
const BASE_MATCH_OFFSET: i64 = 1;
const MAX_FLATE_BLOCK_TOKENS: usize = 1 << 14;
const MAX_STORE_BLOCK_SIZE: usize = 65535;
const HASH_BITS: u32 = 17;
const HASH_SIZE: usize = 1 << HASH_BITS;
const HASH_MASK: u32 = (1 << HASH_BITS) - 1;
const MAX_HASH_OFFSET: i64 = 1 << 24;
const HASHMUL: u32 = 0x1e35a7bd;

// BestCompression's parameters: good, lazy, nice and chain.
const GOOD: i64 = 32;
const LAZY: i64 = 258;
const NICE: i64 = 258;
const CHAIN: i64 = 4096;

fn hash4(b: &[u8]) -> u32 {
    ((b[3] as u32 | (b[2] as u32) << 8 | (b[1] as u32) << 16 | (b[0] as u32) << 24).wrapping_mul(HASHMUL)) >> (32 - HASH_BITS)
}

fn match_len(a: &[u8], b: &[u8], max: usize) -> usize {
    let a = &a[..max];
    let b = &b[..max];
    for i in 0..max {
        if a[i] != b[i] {
            return i;
        }
    }
    max
}

/// A DEFLATE compressor at Go's BestCompression. What it writes depends only on the bytes given
/// and how they are split across [`Deflater::write`] calls, as Go's does.
pub struct Deflater {
    w: BitWriter,
    window: Vec<u8>,
    index: i64,
    window_end: i64,
    block_start: i64,
    byte_available: bool,
    sync: bool,
    tokens: Vec<u32>,
    length: i64,
    offset: i64,
    max_insert_index: i64,
    chain_head: i64,
    hash_head: Vec<u32>,
    hash_prev: Vec<u32>,
    hash_offset: i64,
}

impl Default for Deflater {
    fn default() -> Deflater {
        Deflater::new()
    }
}

impl Deflater {
    pub fn new() -> Deflater {
        Deflater {
            w: BitWriter::new(),
            window: vec![0; 2 * WINDOW_SIZE],
            index: 0,
            window_end: 0,
            block_start: 0,
            byte_available: false,
            sync: false,
            tokens: Vec::with_capacity(MAX_FLATE_BLOCK_TOKENS + 1),
            length: MIN_MATCH_LENGTH - 1,
            offset: 0,
            max_insert_index: 0,
            chain_head: -1,
            hash_head: vec![0; HASH_SIZE],
            hash_prev: vec![0; WINDOW_SIZE],
            hash_offset: 1,
        }
    }

    fn fill(&mut self, b: &[u8]) -> usize {
        if self.index >= (2 * WINDOW_SIZE) as i64 - (MIN_MATCH_LENGTH + MAX_MATCH_LENGTH) {
            self.window.copy_within(WINDOW_SIZE..2 * WINDOW_SIZE, 0);
            self.index -= WINDOW_SIZE as i64;
            self.window_end -= WINDOW_SIZE as i64;
            if self.block_start >= WINDOW_SIZE as i64 {
                self.block_start -= WINDOW_SIZE as i64;
            } else {
                self.block_start = i32::MAX as i64;
            }
            self.hash_offset += WINDOW_SIZE as i64;
            if self.hash_offset > MAX_HASH_OFFSET {
                let delta = self.hash_offset - 1;
                self.hash_offset -= delta;
                self.chain_head -= delta;
                for v in self.hash_prev.iter_mut().chain(self.hash_head.iter_mut()) {
                    *v = if *v as i64 > delta { (*v as i64 - delta) as u32 } else { 0 };
                }
            }
        }
        let end = self.window_end as usize;
        let n = b.len().min(self.window.len() - end);
        self.window[end..end + n].copy_from_slice(&b[..n]);
        self.window_end += n as i64;
        n
    }

    fn write_block(&mut self, index: i64) {
        if index > 0 {
            let window = if self.block_start <= index { Some(&self.window[self.block_start as usize..index as usize]) } else { None };
            self.block_start = index;
            self.w.write_block(&self.tokens, false, window);
        }
    }

    fn find_match(&self, pos: i64, prev_head: i64, prev_length: i64, lookahead: i64) -> Option<(i64, i64)> {
        let min_match_look = MAX_MATCH_LENGTH.min(lookahead);
        let win = &self.window[..(pos + min_match_look) as usize];
        let nice = (win.len() as i64 - pos).min(NICE);
        let mut tries = CHAIN;
        let mut length = prev_length;
        if length >= GOOD {
            tries >>= 2;
        }
        let mut found = None;
        let mut w_end = win[(pos + length) as usize];
        let w_pos = &win[pos as usize..];
        let min_index = pos - WINDOW_SIZE as i64;
        let mut i = prev_head;
        while tries > 0 {
            if w_end == win[(i + length) as usize] {
                let n = match_len(&win[i as usize..], w_pos, min_match_look as usize) as i64;
                if n > length && (n > MIN_MATCH_LENGTH || pos - i <= 4096) {
                    length = n;
                    found = Some((n, pos - i));
                    if n >= nice {
                        break;
                    }
                    w_end = win[(pos + n) as usize];
                }
            }
            if i == min_index {
                break;
            }
            i = self.hash_prev[i as usize & WINDOW_MASK] as i64 - self.hash_offset;
            if i < min_index || i < 0 {
                break;
            }
            tries -= 1;
        }
        found
    }

    fn insert_hash(&mut self, index: i64) {
        let hash = hash4(&self.window[index as usize..(index + MIN_MATCH_LENGTH) as usize]);
        let hh = &mut self.hash_head[(hash & HASH_MASK) as usize];
        self.hash_prev[index as usize & WINDOW_MASK] = *hh;
        *hh = (index + self.hash_offset) as u32;
    }

    fn deflate(&mut self) {
        if self.window_end - self.index < MIN_MATCH_LENGTH + MAX_MATCH_LENGTH && !self.sync {
            return;
        }
        self.max_insert_index = self.window_end - (MIN_MATCH_LENGTH - 1);
        loop {
            assert!(self.index <= self.window_end, "index > windowEnd");
            let lookahead = self.window_end - self.index;
            if lookahead < MIN_MATCH_LENGTH + MAX_MATCH_LENGTH {
                if !self.sync {
                    break;
                }
                if lookahead == 0 {
                    if self.byte_available {
                        self.tokens.push(literal_token(self.window[self.index as usize - 1] as u32));
                        self.byte_available = false;
                    }
                    if !self.tokens.is_empty() {
                        self.write_block(self.index);
                        self.tokens.clear();
                    }
                    break;
                }
            }
            if self.index < self.max_insert_index {
                let hash = hash4(&self.window[self.index as usize..(self.index + MIN_MATCH_LENGTH) as usize]);
                let hh = &mut self.hash_head[(hash & HASH_MASK) as usize];
                self.chain_head = *hh as i64;
                self.hash_prev[self.index as usize & WINDOW_MASK] = self.chain_head as u32;
                *hh = (self.index + self.hash_offset) as u32;
            }
            let prev_length = self.length;
            let prev_offset = self.offset;
            self.length = MIN_MATCH_LENGTH - 1;
            self.offset = 0;
            let min_index = (self.index - WINDOW_SIZE as i64).max(0);

            if self.chain_head - self.hash_offset >= min_index
                && lookahead > prev_length
                && prev_length < LAZY
                && let Some((length, offset)) = self.find_match(self.index, self.chain_head - self.hash_offset, MIN_MATCH_LENGTH - 1, lookahead)
            {
                self.length = length;
                self.offset = offset;
            }
            if prev_length >= MIN_MATCH_LENGTH && self.length <= prev_length {
                // There was a match at the previous step, and this one is no better.
                self.tokens.push(match_token((prev_length - BASE_MATCH_LENGTH) as u32, (prev_offset - BASE_MATCH_OFFSET) as u32));
                let new_index = self.index + prev_length - 1;
                let mut index = self.index + 1;
                while index < new_index {
                    if index < self.max_insert_index {
                        self.insert_hash(index);
                    }
                    index += 1;
                }
                self.index = index;
                self.byte_available = false;
                self.length = MIN_MATCH_LENGTH - 1;
                if self.tokens.len() == MAX_FLATE_BLOCK_TOKENS {
                    self.write_block(self.index);
                    self.tokens.clear();
                }
            } else {
                if self.byte_available {
                    let i = self.index - 1;
                    self.tokens.push(literal_token(self.window[i as usize] as u32));
                    if self.tokens.len() == MAX_FLATE_BLOCK_TOKENS {
                        self.write_block(i + 1);
                        self.tokens.clear();
                    }
                }
                self.index += 1;
                self.byte_available = true;
            }
        }
    }

    /// Compresses `b`, as one call of Go's Writer.Write.
    pub fn write(&mut self, mut b: &[u8]) {
        while !b.is_empty() {
            self.deflate();
            let n = self.fill(b);
            b = &b[n..];
        }
    }

    /// Ends the stream and returns everything compressed.
    pub fn finish(mut self) -> Vec<u8> {
        self.sync = true;
        self.deflate();
        self.w.write_stored_header(0, true);
        self.w.flush();
        self.w.out
    }
}
