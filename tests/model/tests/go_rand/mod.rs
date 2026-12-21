//! Go's math/rand/v2 random source, shared by the model tests: its seeds are fixed, so that their cases
//! are the same in every run. Each test uses part of it.
#![allow(dead_code)]

/// Go's math/rand/v2 `PCG` (go1.26.12, src/math/rand/v2/pcg.go), with `Rand.IntN` on a 64-bit
/// system (rand.go's `uint64n`).
pub struct Pcg {
    hi: u64,
    lo: u64,
}

impl Pcg {
    pub fn new(seed1: u64, seed2: u64) -> Pcg {
        Pcg { hi: seed1, lo: seed2 }
    }

    fn next(&mut self) -> (u64, u64) {
        const MUL_HI: u64 = 2549297995355413924;
        const MUL_LO: u64 = 4865540595714422341;
        const INC_HI: u64 = 6364136223846793005;
        const INC_LO: u64 = 1442695040888963407;
        let wide = self.lo as u128 * MUL_LO as u128;
        let mut hi = (wide >> 64) as u64;
        let lo = wide as u64;
        hi = hi.wrapping_add(self.hi.wrapping_mul(MUL_LO)).wrapping_add(self.lo.wrapping_mul(MUL_HI));
        let (lo, carry) = lo.overflowing_add(INC_LO);
        let hi = hi.wrapping_add(INC_HI).wrapping_add(carry as u64);
        self.hi = hi;
        self.lo = lo;
        (hi, lo)
    }

    pub fn uint64(&mut self) -> u64 {
        let (mut hi, lo) = self.next();
        const CHEAP_MUL: u64 = 0xda942042e4dd58b5;
        hi ^= hi >> 32;
        hi = hi.wrapping_mul(CHEAP_MUL);
        hi ^= hi >> 48;
        hi.wrapping_mul(lo | 1)
    }

    pub fn int_n(&mut self, n: usize) -> usize {
        let n = n as u64;
        if n & (n - 1) == 0 {
            return (self.uint64() & (n - 1)) as usize;
        }
        let mul = |x: u64| -> (u64, u64) {
            let w = x as u128 * n as u128;
            ((w >> 64) as u64, w as u64)
        };
        let (mut hi, mut lo) = mul(self.uint64());
        if lo < n {
            let thresh = n.wrapping_neg() % n;
            while lo < thresh {
                (hi, lo) = mul(self.uint64());
            }
        }
        hi as usize
    }

    /// `Rand.Shuffle` (rand.go): Fisher–Yates from the last element down, each swap with an
    /// element drawn by `uint64n`.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.int_n(i + 1);
            items.swap(i, j);
        }
    }

    /// An element of `from`, drawn as rack's `pick` draws it.
    pub fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.int_n(from.len())].clone()
    }
}
