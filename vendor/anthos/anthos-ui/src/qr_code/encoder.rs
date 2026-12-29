use super::reed_solomon::{
    alignment_positions, format_bits, mask_bit, rs_remainder, version_info_bits, version_spec,
    QrEcLevel,
};

/// Decoded boolean QR matrix (`true` = dark module).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrMatrix {
    pub version: usize,
    pub dimension: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, r: usize, c: usize) -> bool {
        self.modules[r * self.dimension + c]
    }
}

/// Encode `payload` into a genuine ISO/IEC 18004 QR matrix (Versions 1..=6).
pub const MAX_VERSION: usize = 14;

fn count_field_bits(version: usize) -> usize {
    if version <= 9 { 8 } else { 16 }
}

fn fits(version: usize, ec: QrEcLevel, payload_len: usize) -> bool {
    let cap_bits = version_spec(version, ec).data_codewords() * 8;
    4 + count_field_bits(version) + payload_len * 8 <= cap_bits
}

pub fn encode_qr(payload: &[u8], min_version: usize, mut ec: QrEcLevel) -> QrMatrix {
    let min_v = min_version.clamp(1, MAX_VERSION);

    // Pick the smallest version >= min_v that fits the payload at the requested EC level;
    // if none does, gracefully step EC down so long URLs still fit.
    let mut chosen = None;
    for candidate_ec in [ec, QrEcLevel::Medium, QrEcLevel::Low] {
        for v in min_v..=MAX_VERSION {
            if fits(v, candidate_ec, payload.len()) {
                chosen = Some((v, candidate_ec, payload));
                break;
            }
        }
        if chosen.is_some() {
            break;
        }
    }

    let (version, resolved_ec, slice) = chosen.unwrap_or_else(|| {
        ec = QrEcLevel::Low;
        let cap_bits = version_spec(MAX_VERSION, QrEcLevel::Low).data_codewords() * 8;
        let max_bytes = (cap_bits - 4 - count_field_bits(MAX_VERSION)) / 8;
        (
            MAX_VERSION,
            QrEcLevel::Low,
            &payload[..payload.len().min(max_bytes)],
        )
    });

    let spec = version_spec(version, resolved_ec);
    let data_cap_bytes = spec.data_codewords();
    let data_cap_bits = data_cap_bytes * 8;

    // 1. Bitstream construction: 0100 (Byte Mode) + 8-bit length + payload + terminator + 0xEC/0x11 pad
    let mut bits = Vec::with_capacity(data_cap_bits);
    let push_bits = |buf: &mut Vec<bool>, val: u16, count: usize| {
        for shift in (0..count).rev() {
            buf.push(((val >> shift) & 1) != 0);
        }
    };
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, slice.len() as u16, count_field_bits(version));
    for &b in slice {
        push_bits(&mut bits, b as u16, 8);
    }
    let term = (data_cap_bits - bits.len()).min(4);
    for _ in 0..term {
        bits.push(false);
    }
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut data_bytes = Vec::with_capacity(data_cap_bytes);
    for chunk in bits.chunks_exact(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | (bit as u8);
        }
        data_bytes.push(byte);
    }
    let pad_bytes = [0xECu8, 0x11u8];
    let mut pad_idx = 0usize;
    while data_bytes.len() < data_cap_bytes {
        data_bytes.push(pad_bytes[pad_idx % 2]);
        pad_idx += 1;
    }

    // 2. Split into Reed-Solomon blocks and interleave data + EC codewords
    let short_len = data_cap_bytes / spec.num_blocks;
    let num_long = data_cap_bytes % spec.num_blocks;
    let num_short = spec.num_blocks - num_long;

    let mut data_blocks = Vec::with_capacity(spec.num_blocks);
    let mut ec_blocks = Vec::with_capacity(spec.num_blocks);
    let mut cursor = 0usize;
    for b in 0..spec.num_blocks {
        let blk_len = if b < num_short { short_len } else { short_len + 1 };
        let blk = &data_bytes[cursor..cursor + blk_len];
        cursor += blk_len;
        ec_blocks.push(rs_remainder(blk, spec.ec_per_block));
        data_blocks.push(blk);
    }

    let mut codewords = Vec::with_capacity(spec.total_codewords);
    let max_blk_len = if num_long > 0 { short_len + 1 } else { short_len };
    for col in 0..max_blk_len {
        for blk in &data_blocks {
            if col < blk.len() {
                codewords.push(blk[col]);
            }
        }
    }
    for col in 0..spec.ec_per_block {
        for ec_blk in &ec_blocks {
            codewords.push(ec_blk[col]);
        }
    }

    // 3. Function pattern scaffold on N × N grid
    let dim = 17 + 4 * version;
    let mut base_mod = vec![false; dim * dim];
    let mut is_func = vec![false; dim * dim];

    fn set_func(
        base_mod: &mut [bool],
        is_func: &mut [bool],
        dim: usize,
        r: usize,
        c: usize,
        dark: bool,
    ) {
        base_mod[r * dim + c] = dark;
        is_func[r * dim + c] = true;
    }

    // Finder patterns + 1-module white separators
    let mut draw_finder = |fr: isize, fc: isize| {
        for dr in -1..=7isize {
            for dc in -1..=7isize {
                let r = fr + dr;
                let c = fc + dc;
                if r >= 0 && r < dim as isize && c >= 0 && c < dim as isize {
                    let in_box = (0..=6).contains(&dr) && (0..=6).contains(&dc);
                    let dark = in_box
                        && (dr == 0
                            || dr == 6
                            || dc == 0
                            || dc == 6
                            || ((2..=4).contains(&dr) && (2..=4).contains(&dc)));
                    set_func(&mut base_mod, &mut is_func, dim, r as usize, c as usize, dark);
                }
            }
        }
    };
    draw_finder(0, 0);
    draw_finder(0, (dim - 7) as isize);
    draw_finder((dim - 7) as isize, 0);

    // Alignment patterns at every position-grid intersection except the three
    // corners covered by finder patterns.
    let apos = alignment_positions(version);
    let npos = apos.len();
    for (i, &cr) in apos.iter().enumerate() {
        for (j, &cc) in apos.iter().enumerate() {
            if (i == 0 && j == 0) || (i == 0 && j == npos - 1) || (i == npos - 1 && j == 0) {
                continue;
            }
            for dr in -2..=2isize {
                for dc in -2..=2isize {
                    let r = (cr as isize + dr) as usize;
                    let c = (cc as isize + dc) as usize;
                    let dist = dr.abs().max(dc.abs());
                    set_func(&mut base_mod, &mut is_func, dim, r, c, dist == 2 || dist == 0);
                }
            }
        }
    }

    // Version information (Versions 7+): two 18-bit BCH blocks, bottom-left and top-right.
    if version >= 7 {
        let vbits = version_info_bits(version);
        for i in 0..18usize {
            let bit = ((vbits >> i) & 1) != 0;
            let a = dim - 11 + i % 3;
            let b = i / 3;
            set_func(&mut base_mod, &mut is_func, dim, a, b, bit);
            set_func(&mut base_mod, &mut is_func, dim, b, a, bit);
        }
    }

    // Timing tracks
    for i in 8..(dim - 8) {
        if !is_func[6 * dim + i] {
            set_func(&mut base_mod, &mut is_func, dim, 6, i, i % 2 == 0);
        }
        if !is_func[i * dim + 6] {
            set_func(&mut base_mod, &mut is_func, dim, i, 6, i % 2 == 0);
        }
    }

    // Reserve format areas + dark module
    for i in 0..9 {
        if i != 6 {
            is_func[8 * dim + i] = true;
            is_func[i * dim + 8] = true;
        }
    }
    for i in 0..8 {
        is_func[8 * dim + (dim - 1 - i)] = true;
    }
    for i in 0..7 {
        is_func[(dim - 1 - i) * dim + 8] = true;
    }
    set_func(&mut base_mod, &mut is_func, dim, dim - 8, 8, true);

    // 4. Zig-zag 2-column codeword bit placement
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut right = (dim - 1) as isize;
    let mut upward = true;
    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..dim {
            let r = if upward { dim - 1 - step } else { step };
            for dx in 0..2 {
                let c = (right - dx) as usize;
                if !is_func[r * dim + c] {
                    let dark = if bit_idx < total_bits {
                        ((codewords[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    base_mod[r * dim + c] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }

    // 5. Evaluate masks 0..8 and select lowest ISO/IEC 18004 penalty score
    let write_format = |grid: &mut [bool], fmt: u16| {
        let bit = |i: usize| ((fmt >> i) & 1) != 0;
        let copy1 = [
            (8, 0, 14),
            (8, 1, 13),
            (8, 2, 12),
            (8, 3, 11),
            (8, 4, 10),
            (8, 5, 9),
            (8, 7, 8),
            (8, 8, 7),
            (7, 8, 6),
            (5, 8, 5),
            (4, 8, 4),
            (3, 8, 3),
            (2, 8, 2),
            (1, 8, 1),
            (0, 8, 0),
        ];
        for (r, c, b) in copy1 {
            grid[r * dim + c] = bit(b);
        }
        for i in 0..7 {
            grid[(dim - 1 - i) * dim + 8] = bit(14 - i);
        }
        for i in 0..8 {
            grid[8 * dim + (dim - 8 + i)] = bit(7 - i);
        }
    };

    let penalty = |grid: &[bool]| -> u32 {
        let mut score = 0u32;
        // Rule 1: runs of >= 5 identical modules in rows & cols
        for r in 0..dim {
            let mut run = 1usize;
            for c in 1..dim {
                if grid[r * dim + c] == grid[r * dim + c - 1] {
                    run += 1;
                } else {
                    if run >= 5 {
                        score += (run - 2) as u32;
                    }
                    run = 1;
                }
            }
            if run >= 5 {
                score += (run - 2) as u32;
            }
        }
        for c in 0..dim {
            let mut run = 1usize;
            for r in 1..dim {
                if grid[r * dim + c] == grid[(r - 1) * dim + c] {
                    run += 1;
                } else {
                    if run >= 5 {
                        score += (run - 2) as u32;
                    }
                    run = 1;
                }
            }
            if run >= 5 {
                score += (run - 2) as u32;
            }
        }
        // Rule 2: 2x2 solid blocks
        for r in 0..(dim - 1) {
            for c in 0..(dim - 1) {
                let v = grid[r * dim + c];
                if grid[r * dim + c + 1] == v
                    && grid[(r + 1) * dim + c] == v
                    && grid[(r + 1) * dim + c + 1] == v
                {
                    score += 3;
                }
            }
        }
        score
    };

    let mut best_grid = base_mod.clone();
    let mut best_score = u32::MAX;
    for mask in 0..8u8 {
        let mut cand = base_mod.clone();
        for r in 0..dim {
            for c in 0..dim {
                if !is_func[r * dim + c] && mask_bit(mask, r, c) {
                    cand[r * dim + c] = !cand[r * dim + c];
                }
            }
        }
        write_format(&mut cand, format_bits(resolved_ec, mask));
        let sc = penalty(&cand);
        if sc < best_score {
            best_score = sc;
            best_grid = cand;
        }
    }

    QrMatrix {
        version,
        dimension: dim,
        modules: best_grid,
    }
}
