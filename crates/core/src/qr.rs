//! Pure-Rust ISO/IEC 18004 QR Code encoder (Byte mode, EC level L, Versions 1..=6).
//!
//! Covers up to 134 UTF-8 bytes — plenty for local LAN Phone Drop URLs
//! (e.g. `http://192.168.1.42:48321/?t=a9f3c2`, ~36 bytes -> Version 3 `29×29`).
//! Zero external crates, zero allocations on idle.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrCode {
    pub size: usize,
    modules: Vec<bool>,
}

impl QrCode {
    /// Returns `true` when module `(x, y)` is dark.
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        self.modules[y * self.size + x]
    }

    /// Encode arbitrary bytes into an ISO/IEC 18004 QR code (EC level L, versions 1..=6).
    /// Returns `None` if `data.len() > 134`.
    pub fn encode(data: &[u8]) -> Option<QrCode> {
        let ver = choose_version(data.len())?;
        let spec = &SPECS[ver - 1];
        let codewords = make_codewords(data, spec);
        let interleaved = add_ecc_and_interleave(&codewords, spec);

        let size = ver * 4 + 17;
        let mut grid = Grid::new(size);
        grid.place_function_patterns(ver);
        grid.place_data(&interleaved);

        let mut best_mask = 0u8;
        let mut best_score = u32::MAX;
        let mut best_modules = Vec::new();
        for mask in 0..8u8 {
            let mut trial = grid.modules.clone();
            apply_mask(&mut trial, &grid.is_func, size, mask);
            draw_format_bits(&mut trial, size, mask);
            let score = penalty(&trial, size);
            if score < best_score {
                best_score = score;
                best_mask = mask;
                best_modules = trial;
            }
        }
        let _ = best_mask;
        Some(QrCode { size, modules: best_modules })
    }
}

struct VersionSpec {
    total_data: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
}

// ISO/IEC 18004 Table 9 — Error Correction Level L, Versions 1..=6.
const SPECS: [VersionSpec; 6] = [
    VersionSpec { total_data: 19, ec_per_block: 7, g1_blocks: 1, g1_data: 19, g2_blocks: 0, g2_data: 0 },
    VersionSpec { total_data: 34, ec_per_block: 10, g1_blocks: 1, g1_data: 34, g2_blocks: 0, g2_data: 0 },
    VersionSpec { total_data: 55, ec_per_block: 15, g1_blocks: 1, g1_data: 55, g2_blocks: 0, g2_data: 0 },
    VersionSpec { total_data: 80, ec_per_block: 20, g1_blocks: 1, g1_data: 80, g2_blocks: 0, g2_data: 0 },
    VersionSpec { total_data: 108, ec_per_block: 26, g1_blocks: 1, g1_data: 108, g2_blocks: 0, g2_data: 0 },
    VersionSpec { total_data: 136, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 0, g2_data: 0 },
];

fn choose_version(len: usize) -> Option<usize> {
    // Byte mode header: 4 bits mode + 8 bits length (for V1..=9) + 8*len data bits + <=4 terminator.
    let need_bytes = (12 + len * 8).div_ceil(8);
    SPECS.iter().position(|s| need_bytes <= s.total_data).map(|i| i + 1)
}

fn push_bits(bits: &mut Vec<u8>, val: u32, count: u8) {
    for i in (0..count).rev() {
        bits.push(((val >> i) & 1) as u8);
    }
}

fn make_codewords(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let mut bits = Vec::with_capacity(spec.total_data * 8);
    // Byte mode indicator (0100) + 8-bit length.
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, data.len() as u32, 8);
    for &b in data {
        push_bits(&mut bits, b as u32, 8);
    }
    let cap_bits = spec.total_data * 8;
    let term = (cap_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term as u8);
    while !bits.len().is_multiple_of(8) {
        bits.push(0);
    }
    let mut out = Vec::with_capacity(spec.total_data);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &b in chunk {
            byte = (byte << 1) | b;
        }
        out.push(byte);
    }
    let mut pad_toggle = false;
    while out.len() < spec.total_data {
        out.push(if pad_toggle { 0x11 } else { 0xEC });
        pad_toggle = !pad_toggle;
    }
    out
}

// ---------------------------------------------------------------------------
// GF(256) arithmetic (primitive polynomial 0x11D) & Reed-Solomon ECC
// ---------------------------------------------------------------------------

#[inline]
fn gf_mul(mut x: u8, mut y: u8) -> u8 {
    let mut z = 0u8;
    for _ in 0..8 {
        if (y & 1) != 0 {
            z ^= x;
        }
        let hi = (x & 0x80) != 0;
        x <<= 1;
        if hi {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    z
}

fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut res = vec![0u8; degree];
    res[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            res[j] = gf_mul(res[j], root);
            if j + 1 < degree {
                res[j] ^= res[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    res
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        let last = rem.len() - 1;
        rem[last] = 0;
        for (r, &coef) in rem.iter_mut().zip(divisor.iter()) {
            *r ^= gf_mul(coef, factor);
        }
    }
    rem
}

fn add_ecc_and_interleave(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let divisor = rs_divisor(spec.ec_per_block);
    let mut blocks = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);
    let mut eccs = Vec::with_capacity(spec.g1_blocks + spec.g2_blocks);
    let mut off = 0usize;
    for _ in 0..spec.g1_blocks {
        let blk = &data[off..off + spec.g1_data];
        off += spec.g1_data;
        eccs.push(rs_remainder(blk, &divisor));
        blocks.push(blk);
    }
    for _ in 0..spec.g2_blocks {
        let blk = &data[off..off + spec.g2_data];
        off += spec.g2_data;
        eccs.push(rs_remainder(blk, &divisor));
        blocks.push(blk);
    }
    let max_data = blocks.iter().map(|b| b.len()).max().unwrap_or(0);
    let mut out = Vec::with_capacity(spec.total_data + blocks.len() * spec.ec_per_block);
    for i in 0..max_data {
        for blk in &blocks {
            if i < blk.len() {
                out.push(blk[i]);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for ec in &eccs {
            out.push(ec[i]);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Matrix construction, alignment patterns, zigzag placement, masking
// ---------------------------------------------------------------------------

struct Grid {
    size: usize,
    modules: Vec<bool>,
    is_func: Vec<bool>,
}

impl Grid {
    fn new(size: usize) -> Self {
        let n = size * size;
        Self { size, modules: vec![false; n], is_func: vec![false; n] }
    }

    fn set_func(&mut self, x: usize, y: usize, dark: bool) {
        let idx = y * self.size + x;
        self.modules[idx] = dark;
        self.is_func[idx] = true;
    }

    fn draw_finder(&mut self, ox: isize, oy: isize) {
        for dy in -1..=7isize {
            for dx in -1..=7isize {
                let x = ox + dx;
                let y = oy + dy;
                if x < 0 || y < 0 || x >= self.size as isize || y >= self.size as isize {
                    continue;
                }
                let in_outer = (0..=6).contains(&dx) && (0..=6).contains(&dy);
                let dark = in_outer
                    && (dx == 0
                        || dx == 6
                        || dy == 0
                        || dy == 6
                        || ((2..=4).contains(&dx) && (2..=4).contains(&dy)));
                self.set_func(x as usize, y as usize, dark);
            }
        }
    }

    fn draw_alignment(&mut self, cx: usize, cy: usize) {
        for dy in -2..=2isize {
            for dx in -2..=2isize {
                let x = (cx as isize + dx) as usize;
                let y = (cy as isize + dy) as usize;
                let dist = dx.abs().max(dy.abs());
                self.set_func(x, y, dist != 1);
            }
        }
    }

    fn place_function_patterns(&mut self, ver: usize) {
        let s = self.size;
        // Timing patterns.
        for i in 0..s {
            self.set_func(6, i, i % 2 == 0);
            self.set_func(i, 6, i % 2 == 0);
        }
        // Three 7×7 finder patterns with 1-module white separators.
        self.draw_finder(0, 0);
        self.draw_finder(s as isize - 7, 0);
        self.draw_finder(0, s as isize - 7);

        // Alignment pattern for V2..=V6 (single bottom-right center).
        if ver >= 2 {
            let pos = s - 7;
            self.draw_alignment(pos, pos);
        }

        // Reserve format information strips.
        for i in 0..=8 {
            if i != 6 {
                self.set_func(8, i, false);
                self.set_func(i, 8, false);
            }
        }
        for i in 0..8 {
            self.set_func(s - 1 - i, 8, false);
            self.set_func(8, s - 1 - i, false);
        }
        // Always-dark module per ISO/IEC 18004 §7.9.
        self.set_func(8, 4 * ver + 9, true);
    }

    fn place_data(&mut self, codewords: &[u8]) {
        let s = self.size as isize;
        let total_bits = codewords.len() * 8;
        let mut bit_idx = 0usize;
        let mut right = s - 1;
        while right >= 1 {
            if right == 6 {
                right -= 1;
            }
            for vert in 0..s {
                for j in 0..2isize {
                    let x = (right - j) as usize;
                    let upward = ((right + 1) & 2) == 0;
                    let y = (if upward { s - 1 - vert } else { vert }) as usize;
                    let idx = y * self.size + x;
                    if !self.is_func[idx] && bit_idx < total_bits {
                        let byte = codewords[bit_idx >> 3];
                        let bit = ((byte >> (7 - (bit_idx & 7))) & 1) != 0;
                        self.modules[idx] = bit;
                        bit_idx += 1;
                    }
                }
            }
            right -= 2;
        }
    }
}

#[inline]
fn mask_bit(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => ((y / 2) + (x / 3)).is_multiple_of(2),
        5 => ((x * y) % 2) + ((x * y) % 3) == 0,
        6 => (((x * y) % 2) + ((x * y) % 3)).is_multiple_of(2),
        _ => (((x + y) % 2) + ((x * y) % 3)).is_multiple_of(2),
    }
}

fn apply_mask(modules: &mut [bool], is_func: &[bool], size: usize, mask: u8) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if !is_func[idx] && mask_bit(mask, x, y) {
                modules[idx] = !modules[idx];
            }
        }
    }
}

/// BCH(15,5) format bits for Error Correction Level L (`01`) + `mask` (XOR `0x5412`).
fn format_bits(mask: u8) -> u32 {
    let data = (0b01u32 << 3) | (mask as u32 & 0x7);
    let mut rem = data << 10;
    for i in (0..5).rev() {
        if ((rem >> (i + 10)) & 1) != 0 {
            rem ^= 0x537 << i;
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

fn draw_format_bits(modules: &mut [bool], size: usize, mask: u8) {
    let bits = format_bits(mask);
    let bit = |i: usize| ((bits >> i) & 1) != 0;

    // Copy 1: around top-left finder.
    for i in 0..=5 {
        modules[i * size + 8] = bit(i);
    }
    modules[7 * size + 8] = bit(6);
    modules[8 * size + 8] = bit(7);
    modules[8 * size + 7] = bit(8);
    for i in 9..15 {
        modules[8 * size + (14 - i)] = bit(i);
    }

    // Copy 2: bottom-left vertical & top-right horizontal.
    for i in 0..8 {
        modules[8 * size + (size - 1 - i)] = bit(i);
    }
    for i in 8..15 {
        modules[(size - 15 + i) * size + 8] = bit(i);
    }
}

fn penalty(modules: &[bool], size: usize) -> u32 {
    let at = |x: usize, y: usize| modules[y * size + x];
    let mut score = 0u32;

    // Rule 1: 5+ consecutive same-color modules in rows & columns.
    for y in 0..size {
        let mut run_col = at(0, y);
        let mut run_len = 1u32;
        for x in 1..size {
            if at(x, y) == run_col {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    score += 3 + (run_len - 5);
                }
                run_col = at(x, y);
                run_len = 1;
            }
        }
        if run_len >= 5 {
            score += 3 + (run_len - 5);
        }
    }
    for x in 0..size {
        let mut run_col = at(x, 0);
        let mut run_len = 1u32;
        for y in 1..size {
            if at(x, y) == run_col {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    score += 3 + (run_len - 5);
                }
                run_col = at(x, y);
                run_len = 1;
            }
        }
        if run_len >= 5 {
            score += 3 + (run_len - 5);
        }
    }

    // Rule 2: 2×2 blocks of same color.
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = at(x, y);
            if at(x + 1, y) == c && at(x, y + 1) == c && at(x + 1, y + 1) == c {
                score += 3;
            }
        }
    }

    // Rule 4: dark/light balance deviation from 50%.
    let dark = modules.iter().filter(|&&m| m).count();
    let total = modules.len();
    let pct = (dark * 100) / total;
    let diff = pct.abs_diff(50) / 5;
    score += (diff as u32) * 10;

    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_lan_drop_url_with_valid_structure() {
        let url = b"http://192.168.1.42:48321/?t=a9f3c2";
        let qr = QrCode::encode(url).expect("url fits in V3");
        // 35 bytes -> Version 3 (29×29).
        assert_eq!(qr.size, 29);
        // Check all three 7×7 finder corners are dark with white inner ring and dark center.
        for &(ox, oy) in &[(0, 0), (qr.size - 7, 0), (0, qr.size - 7)] {
            assert!(qr.get(ox, oy));
            assert!(qr.get(ox + 6, oy));
            assert!(qr.get(ox, oy + 6));
            assert!(qr.get(ox + 6, oy + 6));
            assert!(!qr.get(ox + 1, oy + 1));
            assert!(qr.get(ox + 3, oy + 3));
        }
        // Check timing pattern alternation along row 6.
        for i in 8..qr.size - 8 {
            assert_eq!(qr.get(i, 6), i % 2 == 0);
        }
        // Always-dark module at (8, size - 8).
        assert!(qr.get(8, qr.size - 8));
    }

    #[test]
    fn rejects_payload_over_v6_capacity_and_handles_v1_to_v6() {
        assert_eq!(QrCode::encode(b"hi").unwrap().size, 21);
        assert_eq!(QrCode::encode(&[b'a'; 25]).unwrap().size, 25);
        assert_eq!(QrCode::encode(&[b'a'; 45]).unwrap().size, 29);
        assert_eq!(QrCode::encode(&[b'a'; 70]).unwrap().size, 33);
        assert_eq!(QrCode::encode(&[b'a'; 95]).unwrap().size, 37);
        assert_eq!(QrCode::encode(&[b'a'; 125]).unwrap().size, 41);
        assert!(QrCode::encode(&[b'a'; 140]).is_none());
    }

    #[test]
    fn format_bits_match_iso_table_for_ec_l_mask_0() {
        // ISO/IEC 18004 Annex C: Level L, mask 0 => 0x77C4 (111011111000100).
        assert_eq!(format_bits(0), 0x77C4);
    }
}
