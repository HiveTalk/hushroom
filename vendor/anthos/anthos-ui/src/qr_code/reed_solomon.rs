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

        (6, QrEcLevel::Low) => VersionSpec { total_codewords: 172, ec_per_block: 18, num_blocks: 2 },
        (6, QrEcLevel::Medium) => VersionSpec { total_codewords: 172, ec_per_block: 16, num_blocks: 4 },
        (6, QrEcLevel::Quartile) => VersionSpec { total_codewords: 172, ec_per_block: 24, num_blocks: 4 },
        (6, QrEcLevel::High) => VersionSpec { total_codewords: 172, ec_per_block: 28, num_blocks: 4 },

        (7, QrEcLevel::Low) => VersionSpec { total_codewords: 196, ec_per_block: 20, num_blocks: 2 },
        (7, QrEcLevel::Medium) => VersionSpec { total_codewords: 196, ec_per_block: 18, num_blocks: 4 },
        (7, QrEcLevel::Quartile) => VersionSpec { total_codewords: 196, ec_per_block: 18, num_blocks: 6 },
        (7, QrEcLevel::High) => VersionSpec { total_codewords: 196, ec_per_block: 26, num_blocks: 5 },

        (8, QrEcLevel::Low) => VersionSpec { total_codewords: 242, ec_per_block: 24, num_blocks: 2 },
        (8, QrEcLevel::Medium) => VersionSpec { total_codewords: 242, ec_per_block: 22, num_blocks: 4 },
        (8, QrEcLevel::Quartile) => VersionSpec { total_codewords: 242, ec_per_block: 22, num_blocks: 6 },
        (8, QrEcLevel::High) => VersionSpec { total_codewords: 242, ec_per_block: 26, num_blocks: 6 },

        (9, QrEcLevel::Low) => VersionSpec { total_codewords: 292, ec_per_block: 30, num_blocks: 2 },
        (9, QrEcLevel::Medium) => VersionSpec { total_codewords: 292, ec_per_block: 22, num_blocks: 5 },
        (9, QrEcLevel::Quartile) => VersionSpec { total_codewords: 292, ec_per_block: 20, num_blocks: 8 },
        (9, QrEcLevel::High) => VersionSpec { total_codewords: 292, ec_per_block: 24, num_blocks: 8 },

        (10, QrEcLevel::Low) => VersionSpec { total_codewords: 346, ec_per_block: 18, num_blocks: 4 },
        (10, QrEcLevel::Medium) => VersionSpec { total_codewords: 346, ec_per_block: 26, num_blocks: 5 },
        (10, QrEcLevel::Quartile) => VersionSpec { total_codewords: 346, ec_per_block: 24, num_blocks: 8 },
        (10, QrEcLevel::High) => VersionSpec { total_codewords: 346, ec_per_block: 28, num_blocks: 8 },

        (11, QrEcLevel::Low) => VersionSpec { total_codewords: 404, ec_per_block: 20, num_blocks: 4 },
        (11, QrEcLevel::Medium) => VersionSpec { total_codewords: 404, ec_per_block: 30, num_blocks: 5 },
        (11, QrEcLevel::Quartile) => VersionSpec { total_codewords: 404, ec_per_block: 28, num_blocks: 8 },
        (11, QrEcLevel::High) => VersionSpec { total_codewords: 404, ec_per_block: 24, num_blocks: 11 },

        (12, QrEcLevel::Low) => VersionSpec { total_codewords: 466, ec_per_block: 24, num_blocks: 4 },
        (12, QrEcLevel::Medium) => VersionSpec { total_codewords: 466, ec_per_block: 22, num_blocks: 8 },
        (12, QrEcLevel::Quartile) => VersionSpec { total_codewords: 466, ec_per_block: 26, num_blocks: 10 },
        (12, QrEcLevel::High) => VersionSpec { total_codewords: 466, ec_per_block: 28, num_blocks: 11 },

        (13, QrEcLevel::Low) => VersionSpec { total_codewords: 532, ec_per_block: 26, num_blocks: 4 },
        (13, QrEcLevel::Medium) => VersionSpec { total_codewords: 532, ec_per_block: 22, num_blocks: 9 },
        (13, QrEcLevel::Quartile) => VersionSpec { total_codewords: 532, ec_per_block: 24, num_blocks: 12 },
        (13, QrEcLevel::High) => VersionSpec { total_codewords: 532, ec_per_block: 22, num_blocks: 16 },

        (_, QrEcLevel::Low) => VersionSpec { total_codewords: 581, ec_per_block: 30, num_blocks: 4 },
        (_, QrEcLevel::Medium) => VersionSpec { total_codewords: 581, ec_per_block: 24, num_blocks: 9 },
        (_, QrEcLevel::Quartile) => VersionSpec { total_codewords: 581, ec_per_block: 20, num_blocks: 16 },
        (_, QrEcLevel::High) => VersionSpec { total_codewords: 581, ec_per_block: 24, num_blocks: 16 },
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

/// Alignment-pattern center coordinates per ISO/IEC 18004 Table E.1 (Versions 1..=14).
pub(super) fn alignment_positions(version: usize) -> &'static [usize] {
    match version {
        1 => &[],
        2 => &[6, 18],
        3 => &[6, 22],
        4 => &[6, 26],
        5 => &[6, 30],
        6 => &[6, 34],
        7 => &[6, 22, 38],
        8 => &[6, 24, 42],
        9 => &[6, 26, 46],
        10 => &[6, 28, 50],
        11 => &[6, 30, 54],
        12 => &[6, 32, 58],
        13 => &[6, 34, 62],
        _ => &[6, 26, 46, 66],
    }
}

/// 18-bit version information block (BCH (18, 6), generator 0x1F25) for Versions 7+.
pub(super) fn version_info_bits(version: usize) -> u32 {
    let mut rem = version as u32;
    for _ in 0..12 {
        rem = (rem << 1) ^ (((rem >> 11) & 1) * 0x1F25);
    }
    ((version as u32) << 12) | (rem & 0xFFF)
}
