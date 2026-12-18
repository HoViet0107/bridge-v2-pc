//! Self-contained pure-Rust ISO/IEC 18004 QR Code SVG generator (`Stage M1 §2.3`).
//!
//! Encodes arbitrary UTF-8 / Byte-mode strings (up to 271 bytes across Versions `1..=10`, ECC Level `L`)
//! with full GF(256) Reed-Solomon parity, multi-block codeword interleaving, finder/separator/alignment/timing
//! function modules, BCH `(15,5)` format information, BCH `(18,6)` version information (`V7..=10`),
//! 8-mask ISO penalty scoring, and single-path crisp `<svg>` rendering for `slint::Image::load_from_svg_data`.
//! Zero external crate dependencies (`DEC-144`).

/// Version parameters for ECC Level `L` (`V1..=V10`).
#[derive(Clone, Copy)]
struct QrVersionSpec {
    version: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data_cw: usize,
    g2_blocks: usize,
    g2_data_cw: usize,
    align_centers: &'static [usize],
}

impl QrVersionSpec {
    const fn size(&self) -> usize {
        17 + 4 * self.version
    }

    const fn total_data_cw(&self) -> usize {
        self.g1_blocks * self.g1_data_cw + self.g2_blocks * self.g2_data_cw
    }

    const fn char_count_bits(&self) -> usize {
        if self.version <= 9 {
            8
        } else {
            16
        }
    }

    const fn max_byte_payload(&self) -> usize {
        let total_bits = self.total_data_cw() * 8;
        let header_bits = 4 + self.char_count_bits();
        (total_bits - header_bits) / 8
    }
}

const QR_VERSIONS_L: [QrVersionSpec; 10] = [
    QrVersionSpec { version: 1,  ec_per_block: 7,  g1_blocks: 1, g1_data_cw: 19,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[] },
    QrVersionSpec { version: 2,  ec_per_block: 10, g1_blocks: 1, g1_data_cw: 34,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 18] },
    QrVersionSpec { version: 3,  ec_per_block: 15, g1_blocks: 1, g1_data_cw: 55,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 22] },
    QrVersionSpec { version: 4,  ec_per_block: 20, g1_blocks: 1, g1_data_cw: 80,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 26] },
    QrVersionSpec { version: 5,  ec_per_block: 26, g1_blocks: 1, g1_data_cw: 108, g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 30] },
    QrVersionSpec { version: 6,  ec_per_block: 18, g1_blocks: 2, g1_data_cw: 68,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 34] },
    QrVersionSpec { version: 7,  ec_per_block: 20, g1_blocks: 2, g1_data_cw: 78,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 22, 38] },
    QrVersionSpec { version: 8,  ec_per_block: 24, g1_blocks: 2, g1_data_cw: 97,  g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 24, 42] },
    QrVersionSpec { version: 9,  ec_per_block: 30, g1_blocks: 2, g1_data_cw: 116, g2_blocks: 0, g2_data_cw: 0,  align_centers: &[6, 26, 46] },
    QrVersionSpec { version: 10, ec_per_block: 18, g1_blocks: 2, g1_data_cw: 68,  g2_blocks: 2, g2_data_cw: 69, align_centers: &[6, 28, 50] },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub version: usize,
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    pub fn get(&self, row: usize, col: usize) -> bool {
        if row < self.size && col < self.size {
            self.modules[row * self.size + col]
        } else {
            false
        }
    }
}

/// Multiplies two bytes in `GF(256)` modulo `x^8 + x^4 + x^3 + x^2 + 1` (`0x11D`).
fn gf256_mul(mut x: u8, mut y: u8) -> u8 {
    let mut z: u8 = 0;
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

/// Computes the Reed-Solomon generator polynomial coefficients (excluding leading `x^degree` term `1`).
fn rs_generator_poly(degree: usize) -> Vec<u8> {
    let mut result = vec![0u8; degree];
    result[degree - 1] = 1;
    let mut root: u8 = 1;
    for _ in 0..degree {
        for j in 0..degree {
            result[j] = gf256_mul(result[j], root);
            if j + 1 < degree {
                result[j] ^= result[j + 1];
            }
        }
        root = gf256_mul(root, 0x02);
    }
    result
}

/// Computes `degree` Reed-Solomon ECC parity bytes for `data`.
fn rs_compute_remainder(data: &[u8], gen: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; gen.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        if let Some(last) = rem.last_mut() {
            *last = 0;
        }
        for (r, &g) in rem.iter_mut().zip(gen.iter()) {
            *r ^= gf256_mul(g, factor);
        }
    }
    rem
}

fn push_bits(buf: &mut Vec<u8>, bit_len: &mut usize, val: u32, num_bits: usize) {
    for i in (0..num_bits).rev() {
        let bit = ((val >> i) & 1) as u8;
        let byte_idx = *bit_len / 8;
        if byte_idx >= buf.len() {
            buf.push(0);
        }
        let shift = 7 - (*bit_len % 8);
        buf[byte_idx] |= bit << shift;
        *bit_len += 1;
    }
}

fn encode_byte_mode_codewords(payload: &[u8], spec: &QrVersionSpec) -> Vec<u8> {
    let capacity_cw = spec.total_data_cw();
    let capacity_bits = capacity_cw * 8;
    let mut data = Vec::with_capacity(capacity_cw);
    let mut bit_len = 0usize;

    // Byte mode indicator = 0100 (4 bits)
    push_bits(&mut data, &mut bit_len, 0b0100, 4);
    push_bits(&mut data, &mut bit_len, payload.len() as u32, spec.char_count_bits());
    for &b in payload {
        push_bits(&mut data, &mut bit_len, b as u32, 8);
    }

    // Terminator (up to 4 zero bits)
    let term_bits = 4.min(capacity_bits.saturating_sub(bit_len));
    push_bits(&mut data, &mut bit_len, 0, term_bits);

    // Pad to byte boundary
    let rem_bits = (8 - (bit_len % 8)) % 8;
    push_bits(&mut data, &mut bit_len, 0, rem_bits);

    // Pad alternating 0xEC, 0x11 codewords
    let pad_bytes = [0xECu8, 0x11u8];
    let mut idx = 0usize;
    while data.len() < capacity_cw {
        data.push(pad_bytes[idx & 1]);
        idx += 1;
    }
    data.truncate(capacity_cw);

    // Split into RS blocks & interleave
    let gen = rs_generator_poly(spec.ec_per_block);
    let total_blocks = spec.g1_blocks + spec.g2_blocks;
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(total_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(total_blocks);
    let mut offset = 0usize;
    for b in 0..total_blocks {
        let len = if b < spec.g1_blocks {
            spec.g1_data_cw
        } else {
            spec.g2_data_cw
        };
        let slice = &data[offset..offset + len];
        offset += len;
        ec_blocks.push(rs_compute_remainder(slice, &gen));
        data_blocks.push(slice);
    }

    let max_data_len = spec.g1_data_cw.max(spec.g2_data_cw);
    let mut out = Vec::with_capacity(capacity_cw + total_blocks * spec.ec_per_block);
    for col in 0..max_data_len {
        for blk in &data_blocks {
            if col < blk.len() {
                out.push(blk[col]);
            }
        }
    }
    for col in 0..spec.ec_per_block {
        for ec in &ec_blocks {
            out.push(ec[col]);
        }
    }
    out
}

struct GridBuilder {
    size: usize,
    modules: Vec<bool>,
    is_function: Vec<bool>,
}

impl GridBuilder {
    fn new(size: usize) -> Self {
        Self {
            size,
            modules: vec![false; size * size],
            is_function: vec![false; size * size],
        }
    }

    fn set_func(&mut self, row: isize, col: isize, dark: bool) {
        if row >= 0 && col >= 0 && (row as usize) < self.size && (col as usize) < self.size {
            let idx = (row as usize) * self.size + (col as usize);
            self.modules[idx] = dark;
            self.is_function[idx] = true;
        }
    }

    fn draw_finder(&mut self, center_r: isize, center_c: isize) {
        for dy in -4isize..=4 {
            for dx in -4isize..=4 {
                let dist = dx.abs().max(dy.abs());
                let dark = dist != 2 && dist != 4;
                self.set_func(center_r + dy, center_c + dx, dark);
            }
        }
    }

    fn draw_alignment(&mut self, center_r: isize, center_c: isize) {
        for dy in -2isize..=2 {
            for dx in -2isize..=2 {
                let dark = dx.abs().max(dy.abs()) != 1;
                self.set_func(center_r + dy, center_c + dx, dark);
            }
        }
    }

    fn draw_function_patterns(&mut self, spec: &QrVersionSpec) {
        let sz = self.size as isize;
        // Timing patterns
        for i in 0..sz {
            let dark = (i % 2) == 0;
            self.set_func(6, i, dark);
            self.set_func(i, 6, dark);
        }

        // 3 Finder patterns + white separators
        self.draw_finder(3, 3);
        self.draw_finder(3, sz - 4);
        self.draw_finder(sz - 4, 3);

        // Alignment patterns (skipping corners occupied by finders)
        let n = spec.align_centers.len();
        for (ir, &r) in spec.align_centers.iter().enumerate() {
            for (ic, &c) in spec.align_centers.iter().enumerate() {
                let is_finder_corner =
                    (ir == 0 && ic == 0) || (ir == 0 && ic + 1 == n) || (ir + 1 == n && ic == 0);
                if !is_finder_corner {
                    self.draw_alignment(r as isize, c as isize);
                }
            }
        }

        // Reserve Format Information slots + Dark Module
        self.draw_format_bits(0);

        // Version Information blocks for V7..=10
        if spec.version >= 7 {
            let mut rem = spec.version as u32;
            for _ in 0..12 {
                rem = (rem << 1) ^ (((rem >> 11) & 1) * 0x1F25);
            }
            let bits = ((spec.version as u32) << 12) | rem;
            for i in 0..18usize {
                let dark = ((bits >> i) & 1) != 0;
                let a = (self.size - 11 + (i % 3)) as isize;
                let b = (i / 3) as isize;
                self.set_func(a, b, dark);
                self.set_func(b, a, dark);
            }
        }
    }

    fn draw_format_bits(&mut self, mask: u8) {
        // ECC Level L = 0b01
        let data: u32 = (0b01u32 << 3) | (mask as u32 & 0x07);
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ (((rem >> 9) & 1) * 0x537);
        }
        let bits = ((data << 10) | rem) ^ 0x5412;
        let sz = self.size as isize;

        // First copy around top-left finder
        for i in 0..=5 {
            self.set_func(i, 8, ((bits >> i) & 1) != 0);
        }
        self.set_func(7, 8, ((bits >> 6) & 1) != 0);
        self.set_func(8, 8, ((bits >> 7) & 1) != 0);
        self.set_func(8, 7, ((bits >> 8) & 1) != 0);
        for i in 9..15 {
            self.set_func(8, 14 - i, ((bits >> i) & 1) != 0);
        }

        // Second copy split across top-right and bottom-left finders
        for i in 0..8 {
            self.set_func(8, sz - 1 - i, ((bits >> i) & 1) != 0);
        }
        for i in 8..15 {
            self.set_func(sz - 15 + i, 8, ((bits >> i) & 1) != 0);
        }

        // Always-dark module
        self.set_func(sz - 8, 8, true);
    }

    fn draw_codewords(&mut self, codewords: &[u8]) {
        let total_bits = codewords.len() * 8;
        let mut bit_idx = 0usize;
        let sz = self.size as isize;
        let mut right = sz - 1;
        let mut upward = true;

        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for vert in 0..sz {
                let row = if upward { sz - 1 - vert } else { vert } as usize;
                for j in 0..2isize {
                    let col = (right - j) as usize;
                    let idx = row * self.size + col;
                    if !self.is_function[idx] {
                        let dark = if bit_idx < total_bits {
                            ((codewords[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) != 0
                        } else {
                            false
                        };
                        self.modules[idx] = dark;
                        bit_idx += 1;
                    }
                }
            }
            upward = !upward;
            right -= 2;
        }
    }

    fn apply_mask(&mut self, mask: u8) {
        for r in 0..self.size {
            for c in 0..self.size {
                let idx = r * self.size + c;
                if self.is_function[idx] {
                    continue;
                }
                let invert = match mask {
                    0 => (r + c) % 2 == 0,
                    1 => r % 2 == 0,
                    2 => c % 3 == 0,
                    3 => (r + c) % 3 == 0,
                    4 => (r / 2 + c / 3) % 2 == 0,
                    5 => (r * c) % 2 + (r * c) % 3 == 0,
                    6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
                    _ => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
                };
                if invert {
                    self.modules[idx] = !self.modules[idx];
                }
            }
        }
    }

    fn penalty_score(&self) -> u32 {
        let sz = self.size;
        let get = |r: usize, c: usize| self.modules[r * sz + c];
        let mut score = 0u32;

        // Rule 1: runs of >= 5 identical modules in rows & cols
        for r in 0..sz {
            let mut run_color = get(r, 0);
            let mut run_len = 1u32;
            for c in 1..sz {
                if get(r, c) == run_color {
                    run_len += 1;
                    if run_len == 5 {
                        score += 3;
                    } else if run_len > 5 {
                        score += 1;
                    }
                } else {
                    run_color = get(r, c);
                    run_len = 1;
                }
            }
        }
        for c in 0..sz {
            let mut run_color = get(0, c);
            let mut run_len = 1u32;
            for r in 1..sz {
                if get(r, c) == run_color {
                    run_len += 1;
                    if run_len == 5 {
                        score += 3;
                    } else if run_len > 5 {
                        score += 1;
                    }
                } else {
                    run_color = get(r, c);
                    run_len = 1;
                }
            }
        }

        // Rule 2: 2x2 solid blocks
        for r in 0..sz.saturating_sub(1) {
            for c in 0..sz.saturating_sub(1) {
                let v = get(r, c);
                if get(r, c + 1) == v && get(r + 1, c) == v && get(r + 1, c + 1) == v {
                    score += 3;
                }
            }
        }

        // Rule 3: finder-like 1:1:3:1:1 with 4 light quiet modules in rows/cols
        let matches_finder_like = |slice: &[bool]| -> u32 {
            let mut hits = 0u32;
            let pat_a = [false, false, false, false, true, false, true, true, true, false, true];
            let pat_b = [true, false, true, true, true, false, true, false, false, false, false];
            for w in slice.windows(11) {
                if w == pat_a || w == pat_b {
                    hits += 40;
                }
            }
            hits
        };
        let mut line_buf = vec![false; sz];
        for r in 0..sz {
            for c in 0..sz {
                line_buf[c] = get(r, c);
            }
            score += matches_finder_like(&line_buf);
        }
        for c in 0..sz {
            for r in 0..sz {
                line_buf[r] = get(r, c);
            }
            score += matches_finder_like(&line_buf);
        }

        // Rule 4: dark/light balance
        let dark_count = self.modules.iter().filter(|&&b| b).count() as i32;
        let total = (sz * sz) as i32;
        let k = (((dark_count * 20 - total * 10).abs() + total - 1) / total).saturating_sub(1);
        score += (k.max(0) as u32) * 10;

        score
    }
}

/// Encodes `text` into a deterministic ISO/IEC 18004 QR Code matrix (`Versions 1..=10`, ECC Level `L`).
pub fn encode_qr_matrix(text: &str) -> Result<QrMatrix, String> {
    let bytes = text.as_bytes();
    let spec = QR_VERSIONS_L
        .iter()
        .find(|s| bytes.len() <= s.max_byte_payload())
        .ok_or_else(|| {
            format!(
                "QR payload length {} exceeds Version 10-L maximum (271 bytes).",
                bytes.len()
            )
        })?;

    let codewords = encode_byte_mode_codewords(bytes, spec);
    let mut base = GridBuilder::new(spec.size());
    base.draw_function_patterns(spec);
    base.draw_codewords(&codewords);

    let mut best_mask = 0u8;
    let mut best_penalty = u32::MAX;
    let mut best_modules = Vec::new();
    for mask in 0..8u8 {
        let mut cand = GridBuilder {
            size: base.size,
            modules: base.modules.clone(),
            is_function: base.is_function.clone(),
        };
        cand.apply_mask(mask);
        cand.draw_format_bits(mask);
        let pen = cand.penalty_score();
        if pen < best_penalty {
            best_penalty = pen;
            best_mask = mask;
            best_modules = cand.modules;
        }
    }
    let _ = best_mask;

    Ok(QrMatrix {
        version: spec.version,
        size: spec.size(),
        modules: best_modules,
    })
}

/// Generates a crisp Light-Theme `<svg>` QR Code document (with 4-module quiet zone) suitable for
/// `slint::Image::load_from_svg_data(svg.as_bytes())`.
pub fn generate_qr_svg(text: &str) -> Result<String, String> {
    let mat = encode_qr_matrix(text)?;
    let border = 4usize;
    let dim = mat.size + border * 2;
    let mut path = String::with_capacity(mat.size * mat.size * 8);
    for r in 0..mat.size {
        for c in 0..mat.size {
            if mat.get(r, c) {
                use std::fmt::Write;
                let _ = write!(path, "M{},{}h1v1h-1z", c + border, r + border);
            }
        }
    }
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" width="256" height="256" shape-rendering="crispEdges"><rect width="{dim}" height="{dim}" fill="#FFFFFF"/><path d="{path}" fill="#0F172A"/></svg>"##
    ))
}
