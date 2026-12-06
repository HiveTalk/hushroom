//! Damaged input for the fuzz tests: a small generator of byte changes and
//! the loop that runs a target over them.
//!
//! No fuzzing engine is needed, so the tests run under plain `cargo test` on
//! every system CI builds for. Each run repeats exactly: the changes come
//! from a fixed seed. `HUSHROOM_FUZZ_ITERS` sets how many cases each test
//! tries (a long local run), `HUSHROOM_FUZZ_SEED` picks other cases.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// SplitMix64: small, fast, and the same on every system.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n`; 0 when `n` is 0.
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// Bytes that sit on the edges of the length and tag encodings in use: the
/// variable-length integer's prefixes, sign bits, and the ends of a byte.
const EDGES: [u8; 12] = [
    0x00, 0x01, 0x02, 0x3f, 0x40, 0x41, 0x7f, 0x80, 0xbf, 0xc0, 0xfe, 0xff,
];

/// Four-byte lengths a decoder must not trust: far past the input, just past
/// the largest field allowed, and the largest values the integer holds.
const LENGTHS: [[u8; 4]; 6] = [
    [0xff, 0xff, 0xff, 0xff],
    [0xbf, 0xff, 0xff, 0xff],
    [0x80, 0x10, 0x00, 0x01],
    [0x80, 0x00, 0x00, 0x00],
    [0x7f, 0xff, 0xff, 0xff],
    [0x00, 0x00, 0x00, 0x00],
];

fn change(rng: &mut Rng, data: &mut Vec<u8>, other: &[u8]) {
    let len = data.len();
    match rng.below(12) {
        0 if len > 0 => {
            let at = rng.below(len);
            data[at] ^= 1 << rng.below(8);
        }
        1 if len > 0 => {
            let at = rng.below(len);
            data[at] = EDGES[rng.below(EDGES.len())];
        }
        2 if len > 0 => {
            let at = rng.below(len);
            data[at] = rng.next() as u8;
        }
        3 if len > 0 => {
            let at = rng.below(len);
            data[at] = if rng.below(2) == 0 {
                data[at].wrapping_add(1)
            } else {
                data[at].wrapping_sub(1)
            };
        }
        4 => data.truncate(rng.below(len + 1)),
        5 if len > 0 => {
            let start = rng.below(len);
            let end = (start + 1 + rng.below(16)).min(len);
            data.drain(start..end);
        }
        6 if len > 0 => {
            let start = rng.below(len);
            let end = (start + 1 + rng.below(32)).min(len);
            let piece = data[start..end].to_vec();
            let at = rng.below(len + 1);
            data.splice(at..at, piece);
        }
        7 => {
            let at = rng.below(len + 1);
            let piece: Vec<u8> = (0..1 + rng.below(8)).map(|_| rng.next() as u8).collect();
            data.splice(at..at, piece);
        }
        8 if len >= 4 => {
            let at = rng.below(len - 3);
            data[at..at + 4].copy_from_slice(&LENGTHS[rng.below(LENGTHS.len())]);
        }
        9 if len >= 2 => {
            let at = rng.below(len - 1);
            let wide = [[0x7f, 0xff], [0x40, 0x00], [0xff, 0xff], [0x3f, 0xff]];
            data[at..at + 2].copy_from_slice(&wide[rng.below(wide.len())]);
        }
        10 if !other.is_empty() => {
            // The head of this input on the tail of another one.
            let cut = rng.below(len + 1);
            let from = rng.below(other.len());
            data.truncate(cut);
            data.extend_from_slice(&other[from..]);
        }
        11 if !other.is_empty() && len > 0 => {
            // A piece of another input written over this one.
            let from = rng.below(other.len());
            let count = (1 + rng.below(48)).min(other.len() - from);
            let at = rng.below(len);
            let count = count.min(len - at);
            data[at..at + count].copy_from_slice(&other[from..from + count]);
        }
        _ => data.push(rng.next() as u8),
    }
}

/// `seed` with one to four changes made to it.
pub fn mutate(rng: &mut Rng, seed: &[u8], other: &[u8]) -> Vec<u8> {
    let mut data = seed.to_vec();
    for _ in 0..1 + rng.below(4) {
        change(rng, &mut data, other);
    }
    data
}

fn env_number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// How many cases a test tries: `default`, unless `HUSHROOM_FUZZ_ITERS` says.
pub fn iterations(default: usize) -> usize {
    env_number("HUSHROOM_FUZZ_ITERS").map_or(default, |n| n as usize)
}

fn hex(bytes: &[u8]) -> String {
    const SHOWN: usize = 4096;
    let mut out: String = bytes
        .iter()
        .take(SHOWN)
        .map(|b| format!("{b:02x}"))
        .collect();
    if bytes.len() > SHOWN {
        out.push_str(&format!("... ({} bytes in all)", bytes.len()));
    }
    out
}

/// One input through the target. A panic or a case that takes longer than
/// any honest input could fails the test and prints the input, so the case
/// can be kept as a regression test.
fn one_case(
    name: &str,
    case: usize,
    which: usize,
    input: &[u8],
    target: &mut dyn FnMut(&[u8], usize),
) {
    let started = Instant::now();
    let outcome = catch_unwind(AssertUnwindSafe(|| target(input, which)));
    if outcome.is_err() {
        panic!(
            "{name}: case {case} (from input {which}) panicked on\n{}",
            hex(input)
        );
    }
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(20),
        "{name}: case {case} (from input {which}) took {took:?} on\n{}",
        hex(input)
    );
}

/// Runs `target` over each input as it is, then over damaged copies of them.
/// `target` gets the bytes and the index of the input they were made from.
pub fn fuzz(
    name: &str,
    inputs: &[Vec<u8>],
    default_cases: usize,
    mut target: impl FnMut(&[u8], usize),
) {
    assert!(!inputs.is_empty(), "{name}: nothing to start from");
    let seed = env_number("HUSHROOM_FUZZ_SEED").unwrap_or(0x4855_5348_524f_4f4d);
    let mut rng = Rng::new(seed ^ name.len() as u64);
    for (which, input) in inputs.iter().enumerate() {
        one_case(name, which, which, input, &mut target);
    }
    for case in 0..iterations(default_cases) {
        let which = rng.below(inputs.len());
        let other = &inputs[rng.below(inputs.len())];
        let damaged = mutate(&mut rng, &inputs[which], other);
        one_case(name, case, which, &damaged, &mut target);
    }
}
