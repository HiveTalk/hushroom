/// Reed-Solomon error-correction capability per ISO/IEC 18004.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum QrEcLevel {
    /// ~7% codeword recovery.
    Low,
    /// ~15% codeword recovery.
    Medium,
    /// ~25% codeword recovery (default — balances high density with strong fault tolerance).
    #[default]
    Quartile,
    /// ~30% codeword recovery.
    High,
}

impl QrEcLevel {
    fn format_indicator(self) -> u16 {
        match self {
            QrEcLevel::Low => 0b01,
            QrEcLevel::Medium => 0b00,
            QrEcLevel::Quartile => 0b11,
            QrEcLevel::High => 0b10,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct VersionSpec {
    pub(super) total_codewords: usize,
    pub(super) ec_per_block: usize,
    pub(super) num_blocks: usize,
}

/// ISO/IEC 18004 Table 9 parameters for Versions 1..=6.
pub(super) fn version_spec(version: usize, ec: QrEcLevel) -> VersionSpec {
    match (version, ec) {
        (1, QrEcLevel::Low) => VersionSpec { total_codewords: 26, ec_per_block: 7, num_blocks: 1 },
        (1, QrEcLevel::Medium) => VersionSpec { total_codewords: 26, ec_per_block: 10, num_blocks: 1 },
        (1, QrEcLevel::Quartile) => VersionSpec { total_codewords: 26, ec_per_block: 13, num_blocks: 1 },
        (1, QrEcLevel::High) => VersionSpec { total_codewords: 26, ec_per_block: 17, num_blocks: 1 },

        (2, QrEcLevel::Low) => VersionSpec { total_codewords: 44, ec_per_block: 10, num_blocks: 1 },
        (2, QrEcLevel::Medium) => VersionSpec { total_codewords: 44, ec_per_block: 16, num_blocks: 1 },
        (2, QrEcLevel::Quartile) => VersionSpec { total_codewords: 44, ec_per_block: 22, num_blocks: 1 },
        (2, QrEcLevel::High) => VersionSpec { total_codewords: 44, ec_per_block: 28, num_blocks: 1 },

        (3, QrEcLevel::Low) => VersionSpec { total_codewords: 70, ec_per_block: 15, num_blocks: 1 },
        (3, QrEcLevel::Medium) => VersionSpec { total_codewords: 70, ec_per_block: 26, num_blocks: 1 },
        (3, QrEcLevel::Quartile) => VersionSpec { total_codewords: 70, ec_per_block: 18, num_blocks: 2 },
        (3, QrEcLevel::High) => VersionSpec { total_codewords: 70, ec_per_block: 22, num_blocks: 2 },

        (4, QrEcLevel::Low) => VersionSpec { total_codewords: 100, ec_per_block: 20, num_blocks: 1 },
        (4, QrEcLevel::Medium) => VersionSpec { total_codewords: 100, ec_per_block: 18, num_blocks: 2 },
        (4, QrEcLevel::Quartile) => VersionSpec { total_codewords: 100, ec_per_block: 26, num_blocks: 2 },
        (4, QrEcLevel::High) => VersionSpec { total_codewords: 100, ec_per_block: 16, num_blocks: 4 },

        (5, QrEcLevel::Low) => VersionSpec { total_codewords: 134, ec_per_block: 26, num_blocks: 1 },
        (5, QrEcLevel::Medium) => VersionSpec { total_codewords: 134, ec_per_block: 24, num_blocks: 2 },
        (5, QrEcLevel::Quartile) => VersionSpec { total_codewords: 134, ec_per_block: 18, num_blocks: 4 },
        (5, QrEcLevel::High) => VersionSpec { total_codewords: 134, ec_per_block: 22, num_blocks: 4 },

        (_, QrEcLevel::Low) => VersionSpec { total_codewords: 172, ec_per_block: 18, num_blocks: 2 },
        (_, QrEcLevel::Medium) => VersionSpec { total_codewords: 172, ec_per_block: 16, num_blocks: 4 },
        (_, QrEcLevel::Quartile) => VersionSpec { total_codewords: 172, ec_per_block: 24, num_blocks: 4 },
        (_, QrEcLevel::High) => VersionSpec { total_codewords: 172, ec_per_block: 28, num_blocks: 4 },
    }
}

impl VersionSpec {
    pub(super) fn data_codewords(self) -> usize {
        self.total_codewords - self.ec_per_block * self.num_blocks
    }
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    p
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, &c) in poly.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(c, root);
        }
        poly = next;
        root = gf_mul(root, 0x02);
    }
    poly[1..].to_vec()
}

pub(super) fn rs_remainder(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen_poly = rs_generator(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for j in 0..ec_len {
            rem[j] ^= gf_mul(gen_poly[j], factor);
        }
    }
    rem
}

pub(super) fn format_bits(ec: QrEcLevel, mask: u8) -> u16 {
    let data5 = (ec.format_indicator() << 3) | (mask as u16 & 0b111);
    let mut rem = data5 << 10;
    for bit in (10..15).rev() {
        if (rem >> bit) & 1 != 0 {
            rem ^= 0x537 << (bit - 10);
        }
    }
    ((data5 << 10) | rem) ^ 0x5412
}

pub(super) fn mask_bit(mask: u8, r: usize, c: usize) -> bool {
    match mask {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => (r / 2 + c / 3) % 2 == 0,
        5 => (r * c) % 2 + (r * c) % 3 == 0,
        6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
        _ => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
    }
}
