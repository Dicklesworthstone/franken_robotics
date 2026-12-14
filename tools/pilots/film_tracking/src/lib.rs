#![deny(unsafe_code)]

//! Standalone exact-rational host pilot for `PILOT-HAB-02` (`N19b-07`, `WP-73`, `BD-413`,
//! §19.10.3, `KILL-ADVECT`).
//!
//! Computes exact tracked low-friction revolutions `N = max{k >= 1 : h_c * f * (1 - f)^(k-1) >= sigma}`
//! and lengths `l = N * 2 * pi * r` across the admitted parameter box using arbitrary-precision
//! unsigned integer cross-multiplication so floating-point rounding never decides a boundary.

use std::cmp::Ordering;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// Repository-relative path to the frozen pre-registered protocol.
pub const PROTOCOL_PATH: &str = "docs/pilots/hab-film-tracking.md";

/// BLAKE3 digest of `docs/pilots/hab-film-tracking.md` frozen in Commit 1 (`56618621`) before running.
pub const PROTOCOL_BLAKE3: &str =
    "ea6c1cadd212d739bed40ef188881cb21fd0c6daeebed04749474091d5d14a92";

/// Reference wheel radii [m] from design corpus wheeled archetypes + §19.10.3 worked point.
pub const WHEEL_RADII_M: [f64; 5] = [0.050, 0.060, 0.075, 0.100, 0.150];
/// Reference legged footfall stride [m] for the secondary legged table (`01_quad_a.fbot`).
pub const LEGGED_STRIDE_M: f64 = 0.40;

// ---------------------------------------------------------------------------
// Minimal arbitrary-precision BigUint (overflow-proof exact rational arithmetic)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct BigUint {
    /// Little-endian base-2^64 limbs; normalized so trailing zero limbs are absent.
    limbs: Vec<u64>,
}

impl BigUint {
    fn from_u64(v: u64) -> Self {
        if v == 0 {
            Self { limbs: Vec::new() }
        } else {
            Self { limbs: vec![v] }
        }
    }

    fn mul_u64(&mut self, factor: u64) {
        if self.limbs.is_empty() || factor == 1 {
            return;
        }
        if factor == 0 {
            self.limbs.clear();
            return;
        }
        let f = u128::from(factor);
        let mut carry = 0_u128;
        for limb in &mut self.limbs {
            let prod = u128::from(*limb) * f + carry;
            *limb = prod as u64;
            carry = prod >> 64;
        }
        if carry > 0 {
            self.limbs.push(carry as u64);
        }
    }
}

impl Ord for BigUint {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.limbs.len().cmp(&other.limbs.len()) {
            Ordering::Equal => {
                for (&a, &b) in self.limbs.iter().rev().zip(other.limbs.iter().rev()) {
                    match a.cmp(&b) {
                        Ordering::Equal => continue,
                        ord => return ord,
                    }
                }
                Ordering::Equal
            }
            ord => ord,
        }
    }
}

impl PartialOrd for BigUint {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Exact non-negative rational `num / den` (`den > 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactRat {
    pub num: u64,
    pub den: u64,
}

impl ExactRat {
    pub const fn new(num: u64, den: u64) -> Result<Self, &'static str> {
        if den == 0 {
            return Err("rational denominator must be positive");
        }
        Ok(Self { num, den })
    }

    #[must_use]
    pub fn to_f64(self) -> f64 {
        (self.num as f64) / (self.den as f64)
    }
}

/// Exact result for one `(h_c, f, sigma)` parameter point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointEval {
    /// Number of low-friction revolutions `N = max{k >= 1 : d_k >= sigma}` (`0` if `d_1 < sigma`).
    pub revolutions: u32,
    /// Whether any deposit `d_k` equaled `sigma` exactly (`Lambda_k == 1` exact boundary hit).
    pub hit_exact_boundary: bool,
}

/// Exact rational evaluation of `N = max{k >= 1 : h_c * f * (1 - f)^(k - 1) >= sigma}`.
///
/// Requires `0 < f < 1`, `h_c >= 0`, `sigma > 0`. Uses arbitrary-precision `BigUint`
/// cross-multiplication so floating-point rounding never decides any inequality.
pub fn exact_tracked_revolutions(
    h_c_um: ExactRat,
    f: ExactRat,
    sigma_um: ExactRat,
) -> Result<PointEval, String> {
    if h_c_um.den == 0 || f.den == 0 || sigma_um.den == 0 {
        return Err("zero denominator in rational input".to_owned());
    }
    if f.num == 0 || f.num >= f.den {
        return Err(format!(
            "transfer fraction f = {}/{} must satisfy 0 < f < 1",
            f.num, f.den
        ));
    }
    if sigma_um.num == 0 {
        return Err("roughness sigma must be strictly positive".to_owned());
    }
    if h_c_um.num == 0 {
        return Ok(PointEval {
            revolutions: 0,
            hit_exact_boundary: false,
        });
    }

    // At k = 1: d_1 = (h_c * f) >= sigma  <=>  h_num * f_num * s_den >= s_num * h_den * f_den.
    // At step k -> k + 1: multiply lhs by (f_den - f_num) and rhs by f_den.
    let q_num = f.den - f.num;
    let q_den = f.den;

    let mut lhs = BigUint::from_u64(h_c_um.num);
    lhs.mul_u64(f.num);
    lhs.mul_u64(sigma_um.den);

    let mut rhs = BigUint::from_u64(sigma_um.num);
    rhs.mul_u64(h_c_um.den);
    rhs.mul_u64(f.den);

    let mut n = 0_u32;
    let mut hit_exact = false;
    loop {
        match lhs.cmp(&rhs) {
            Ordering::Less => break,
            Ordering::Equal => {
                hit_exact = true;
                n += 1;
            }
            Ordering::Greater => {
                n += 1;
            }
        }
        lhs.mul_u64(q_num);
        rhs.mul_u64(q_den);
    }

    Ok(PointEval {
        revolutions: n,
        hit_exact_boundary: hit_exact,
    })
}

/// Floating-point closed-form cross-check `max(0, 1 + floor(ln(sigma/(h_c*f)) / ln(1 - f)))`.
///
/// Valid only as a cross-check away from exact equality `d_k == sigma` (where floating-point
/// log/quotient rounding can land just below an integer).
#[must_use]
pub fn closed_form_f64_crosscheck(h_c_um: f64, f: f64, sigma_um: f64) -> u32 {
    let d1 = h_c_um * f;
    if d1 < sigma_um {
        return 0;
    }
    let ratio = (sigma_um / d1).ln() / (1.0 - f).ln();
    let k = 1.0 + ratio.floor();
    if k <= 0.0 { 0 } else { k as u32 }
}

/// Exact deposits `d_k` for the first `count` revolutions as reduced `(num, den)` pairs [um].
pub fn exact_deposits_um(h_c_um: ExactRat, f: ExactRat, count: usize) -> Vec<(u128, u128)> {
    let mut out = Vec::with_capacity(count);
    let q_num = u128::from(f.den - f.num);
    let q_den = u128::from(f.den);
    let mut num = u128::from(h_c_um.num) * u128::from(f.num);
    let mut den = u128::from(h_c_um.den) * u128::from(f.den);
    for _ in 0..count {
        let g = gcd_u128(num, den);
        num /= g;
        den /= g;
        out.push((num, den));
        num *= q_num;
        den *= q_den;
    }
    out
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

/// Tracked low-friction length [m] for `revolutions` of a wheel of radius `r_m`.
#[must_use]
pub fn tracked_length_m(revolutions: u32, r_m: f64) -> f64 {
    f64::from(revolutions) * 2.0 * std::f64::consts::PI * r_m
}

// ---------------------------------------------------------------------------
// Pure-Rust BLAKE3 for protocol & receipt hash verification
// ---------------------------------------------------------------------------

const B3_IV: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const B3_MSG_PERM: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const B3_CHUNK_START: u32 = 1 << 0;
const B3_CHUNK_END: u32 = 1 << 1;
const B3_PARENT: u32 = 1 << 2;
const B3_ROOT: u32 = 1 << 3;
const B3_BLOCK_LEN: usize = 64;
const B3_CHUNK_LEN: usize = 1024;

fn b3_g(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, mx: u32, my: u32) {
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(mx);
    s[d] = (s[d] ^ s[a]).rotate_right(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(12);
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(my);
    s[d] = (s[d] ^ s[a]).rotate_right(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(7);
}

fn b3_round(s: &mut [u32; 16], m: &[u32; 16]) {
    b3_g(s, 0, 4, 8, 12, m[0], m[1]);
    b3_g(s, 1, 5, 9, 13, m[2], m[3]);
    b3_g(s, 2, 6, 10, 14, m[4], m[5]);
    b3_g(s, 3, 7, 11, 15, m[6], m[7]);
    b3_g(s, 0, 5, 10, 15, m[8], m[9]);
    b3_g(s, 1, 6, 11, 12, m[10], m[11]);
    b3_g(s, 2, 7, 8, 13, m[12], m[13]);
    b3_g(s, 3, 4, 9, 14, m[14], m[15]);
}

fn b3_compress(
    cv: &[u32; 8],
    block_words: &[u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
) -> [u32; 16] {
    let mut s = [
        cv[0],
        cv[1],
        cv[2],
        cv[3],
        cv[4],
        cv[5],
        cv[6],
        cv[7],
        B3_IV[0],
        B3_IV[1],
        B3_IV[2],
        B3_IV[3],
        counter as u32,
        (counter >> 32) as u32,
        block_len,
        flags,
    ];
    let mut m = *block_words;
    for r in 0..7 {
        b3_round(&mut s, &m);
        if r < 6 {
            let mut next = [0u32; 16];
            for i in 0..16 {
                next[i] = m[B3_MSG_PERM[i]];
            }
            m = next;
        }
    }
    for i in 0..8 {
        s[i] ^= s[i + 8];
        s[i + 8] ^= cv[i];
    }
    s
}

fn b3_words_from_le(block: &[u8]) -> [u32; 16] {
    let mut padded = [0u8; B3_BLOCK_LEN];
    padded[..block.len()].copy_from_slice(block);
    let mut words = [0u32; 16];
    for (i, w) in words.iter_mut().enumerate() {
        let base = 4 * i;
        *w = u32::from_le_bytes([
            padded[base],
            padded[base + 1],
            padded[base + 2],
            padded[base + 3],
        ]);
    }
    words
}

fn b3_first_8(out: [u32; 16]) -> [u32; 8] {
    [
        out[0], out[1], out[2], out[3], out[4], out[5], out[6], out[7],
    ]
}

#[derive(Clone, Copy)]
struct B3Output {
    input_cv: [u32; 8],
    block_words: [u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
}

impl B3Output {
    fn chaining_value(self) -> [u32; 8] {
        b3_first_8(b3_compress(
            &self.input_cv,
            &self.block_words,
            self.counter,
            self.block_len,
            self.flags,
        ))
    }

    fn root_hash_bytes(self) -> [u8; 32] {
        let words = b3_compress(
            &self.input_cv,
            &self.block_words,
            0,
            self.block_len,
            self.flags | B3_ROOT,
        );
        let mut out = [0u8; 32];
        for i in 0..8 {
            out[4 * i..4 * i + 4].copy_from_slice(&words[i].to_le_bytes());
        }
        out
    }
}

fn b3_chunk_output(chunk: &[u8], chunk_counter: u64) -> B3Output {
    let mut cv = B3_IV;
    if chunk.is_empty() {
        return B3Output {
            input_cv: cv,
            block_words: [0u32; 16],
            counter: chunk_counter,
            block_len: 0,
            flags: B3_CHUNK_START | B3_CHUNK_END,
        };
    }
    let n_blocks = chunk.len().div_ceil(B3_BLOCK_LEN);
    let last_b = n_blocks - 1;
    for b in 0..last_b {
        let start = b * B3_BLOCK_LEN;
        let slice = &chunk[start..start + B3_BLOCK_LEN];
        let words = b3_words_from_le(slice);
        let flags = if b == 0 { B3_CHUNK_START } else { 0 };
        cv = b3_first_8(b3_compress(
            &cv,
            &words,
            chunk_counter,
            B3_BLOCK_LEN as u32,
            flags,
        ));
    }
    let last_slice = &chunk[last_b * B3_BLOCK_LEN..];
    let last_words = b3_words_from_le(last_slice);
    let mut last_flags = B3_CHUNK_END;
    if last_b == 0 {
        last_flags |= B3_CHUNK_START;
    }
    B3Output {
        input_cv: cv,
        block_words: last_words,
        counter: chunk_counter,
        block_len: last_slice.len() as u32,
        flags: last_flags,
    }
}

fn b3_parent_output(left: [u32; 8], right: [u32; 8]) -> B3Output {
    let mut words = [0u32; 16];
    words[..8].copy_from_slice(&left);
    words[8..].copy_from_slice(&right);
    B3Output {
        input_cv: B3_IV,
        block_words: words,
        counter: 0,
        block_len: B3_BLOCK_LEN as u32,
        flags: B3_PARENT,
    }
}

#[must_use]
pub fn blake3_hex(input: &[u8]) -> String {
    let bytes = if input.len() <= B3_CHUNK_LEN {
        b3_chunk_output(input, 0).root_hash_bytes()
    } else {
        let mut stack: Vec<[u32; 8]> = Vec::new();
        let n_chunks = input.len().div_ceil(B3_CHUNK_LEN);
        let last_c = n_chunks - 1;
        for c in 0..last_c {
            let start = c * B3_CHUNK_LEN;
            let out = b3_chunk_output(&input[start..start + B3_CHUNK_LEN], c as u64);
            let mut new_cv = out.chaining_value();
            let mut total = (c as u64) + 1;
            while (total & 1) == 0 {
                if let Some(left) = stack.pop() {
                    new_cv = b3_parent_output(left, new_cv).chaining_value();
                }
                total >>= 1;
            }
            stack.push(new_cv);
        }
        let mut cur = b3_chunk_output(&input[last_c * B3_CHUNK_LEN..], last_c as u64);
        while let Some(left) = stack.pop() {
            cur = b3_parent_output(left, cur.chaining_value());
        }
        cur.root_hash_bytes()
    };
    let mut hex = String::with_capacity(64);
    for b in bytes {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

pub fn verify_protocol_hash(protocol_file: &Path) -> Result<String, String> {
    let bytes = fs::read(protocol_file)
        .map_err(|e| format!("failed to read protocol {}: {e}", protocol_file.display()))?;
    let actual = blake3_hex(&bytes);
    if actual != PROTOCOL_BLAKE3 {
        return Err(format!(
            "protocol-edited-after-registration: {} hashes to blake3:{actual}, expected blake3:{PROTOCOL_BLAKE3}",
            protocol_file.display()
        ));
    }
    Ok(actual)
}

// ---------------------------------------------------------------------------
// Box Sweep & Controls
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ParameterBox {
    pub name: String,
    pub h_c_values_um: Vec<ExactRat>,
    pub f_values: Vec<ExactRat>,
    pub sigma_values_um: Vec<ExactRat>,
}

impl ParameterBox {
    /// Frozen admitted box (`20 x 17 x 20 = 6,800` exact rational grid points, all `assumed`).
    #[must_use]
    pub fn admitted_registered() -> Self {
        let h_c_values_um = (1..=20).map(|k| ExactRat { num: k * 5, den: 1 }).collect();
        let f_values = (2..=18).map(|k| ExactRat { num: k, den: 20 }).collect();
        let sigma_values_um = (1..=20).map(|k| ExactRat { num: k, den: 1 }).collect();
        Self {
            name: "admitted_assumed_box".to_owned(),
            h_c_values_um,
            f_values,
            sigma_values_um,
        }
    }

    /// Planted negative-control box (`h_c * f <= 2 < 5 <= sigma` everywhere -> `N = 0` everywhere).
    #[must_use]
    pub fn planted_no_tracking() -> Self {
        Self {
            name: "planted_negative_no_tracking".to_owned(),
            h_c_values_um: (1..=4).map(|k| ExactRat { num: k, den: 1 }).collect(),
            f_values: (1..=5).map(|k| ExactRat { num: k, den: 10 }).collect(),
            sigma_values_um: (5..=20).map(|k| ExactRat { num: k, den: 1 }).collect(),
        }
    }

    /// Planted positive-control box containing the §19.10.3 worked point `(20 um, 1/2, 5 um)`.
    #[must_use]
    pub fn planted_positive_worked() -> Self {
        Self {
            name: "planted_positive_worked_box".to_owned(),
            h_c_values_um: vec![
                ExactRat { num: 15, den: 1 },
                ExactRat { num: 20, den: 1 },
                ExactRat { num: 25, den: 1 },
            ],
            f_values: vec![
                ExactRat { num: 4, den: 10 },
                ExactRat { num: 1, den: 2 },
                ExactRat { num: 6, den: 10 },
            ],
            sigma_values_um: vec![
                ExactRat { num: 4, den: 1 },
                ExactRat { num: 5, den: 1 },
                ExactRat { num: 6, den: 1 },
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridPoint {
    pub h_c_um: ExactRat,
    pub f: ExactRat,
    pub sigma_um: ExactRat,
    pub revolutions: u32,
}

#[derive(Debug, Clone)]
pub struct CornerEntry {
    pub h_c_um: f64,
    pub f: f64,
    pub sigma_um: f64,
    pub revolutions: u32,
}

#[derive(Debug, Clone)]
pub struct BoxSummary {
    pub name: String,
    pub grid_points: usize,
    pub grid: Vec<GridPoint>,
    pub min_revolutions: u32,
    pub median_revolutions: f64,
    pub max_revolutions: u32,
    pub count_at_least_one: usize,
    pub count_zero: usize,
    pub share_at_least_one: f64,
    pub share_zero: f64,
    pub exact_boundary_hits: usize,
    pub closed_form_mismatches_non_boundary: usize,
    pub corners: Vec<CornerEntry>,
    pub active_h_c_min_um: Option<f64>,
    pub active_sigma_max_um: Option<f64>,
    pub zero_subbox_condition: String,
    pub verdict: String,
}

pub fn evaluate_box(pbox: &ParameterBox) -> Result<BoxSummary, String> {
    let total = pbox.h_c_values_um.len() * pbox.f_values.len() * pbox.sigma_values_um.len();
    if total == 0 {
        return Err("parameter box is empty".to_owned());
    }
    let mut ns = Vec::with_capacity(total);
    let mut grid = Vec::with_capacity(total);
    let mut count_ge1 = 0usize;
    let mut count_zero = 0usize;
    let mut exact_hits = 0usize;
    let mut cf_mismatches = 0usize;
    let mut active_hc_min: Option<f64> = None;
    let mut active_sig_max: Option<f64> = None;

    for &hc in &pbox.h_c_values_um {
        for &f in &pbox.f_values {
            for &roughness in &pbox.sigma_values_um {
                let ev = exact_tracked_revolutions(hc, f, roughness)?;
                if ev.hit_exact_boundary {
                    exact_hits += 1;
                } else {
                    let cf =
                        closed_form_f64_crosscheck(hc.to_f64(), f.to_f64(), roughness.to_f64());
                    if cf != ev.revolutions {
                        cf_mismatches += 1;
                    }
                }
                if ev.revolutions >= 1 {
                    count_ge1 += 1;
                    let hfv = hc.to_f64();
                    let rfv = roughness.to_f64();
                    active_hc_min = Some(active_hc_min.map_or(hfv, |m| m.min(hfv)));
                    active_sig_max = Some(active_sig_max.map_or(rfv, |m| m.max(rfv)));
                } else {
                    count_zero += 1;
                }
                ns.push(ev.revolutions);
                grid.push(GridPoint {
                    h_c_um: hc,
                    f,
                    sigma_um: roughness,
                    revolutions: ev.revolutions,
                });
            }
        }
    }
    ns.sort_unstable();
    let min_rev = ns[0];
    let max_rev = ns[ns.len() - 1];
    let median_rev = if ns.len() % 2 == 1 {
        f64::from(ns[ns.len() / 2])
    } else {
        0.5 * (f64::from(ns[ns.len() / 2 - 1]) + f64::from(ns[ns.len() / 2]))
    };

    // Evaluate all 8 corners of the box.
    let hc_ends = [
        pbox.h_c_values_um[0],
        *pbox.h_c_values_um.last().unwrap_or(&pbox.h_c_values_um[0]),
    ];
    let f_ends = [
        pbox.f_values[0],
        *pbox.f_values.last().unwrap_or(&pbox.f_values[0]),
    ];
    let rough_ends = [
        pbox.sigma_values_um[0],
        *pbox
            .sigma_values_um
            .last()
            .unwrap_or(&pbox.sigma_values_um[0]),
    ];
    let mut corners = Vec::with_capacity(8);
    for &hc in &hc_ends {
        for &f in &f_ends {
            for &roughness in &rough_ends {
                let ev = exact_tracked_revolutions(hc, f, roughness)?;
                corners.push(CornerEntry {
                    h_c_um: hc.to_f64(),
                    f: f.to_f64(),
                    sigma_um: roughness.to_f64(),
                    revolutions: ev.revolutions,
                });
            }
        }
    }

    let share_ge1 = (count_ge1 as f64) / (total as f64);
    let share_zero = (count_zero as f64) / (total as f64);
    let verdict = if count_ge1 == 0 {
        "falsifier-holds".to_owned()
    } else {
        "falsifier-rejected".to_owned()
    };

    Ok(BoxSummary {
        name: pbox.name.clone(),
        grid_points: total,
        grid,
        min_revolutions: min_rev,
        median_revolutions: median_rev,
        max_revolutions: max_rev,
        count_at_least_one: count_ge1,
        count_zero,
        share_at_least_one: share_ge1,
        share_zero,
        exact_boundary_hits: exact_hits,
        closed_form_mismatches_non_boundary: cf_mismatches,
        corners,
        active_h_c_min_um: active_hc_min,
        active_sigma_max_um: active_sig_max,
        zero_subbox_condition: "exact condition N = 0 iff h_c * f < sigma (d_1 < sigma)".to_owned(),
        verdict,
    })
}

#[derive(Debug, Clone)]
pub struct FilmTrackingReport {
    pub protocol_path: String,
    pub protocol_blake3: String,
    pub worked_n: u32,
    pub worked_length_m: f64,
    pub worked_deposits_um: Vec<(u128, u128)>,
    pub worked_ok: bool,
    pub admitted: BoxSummary,
    pub ctrl_negative: BoxSummary,
    pub ctrl_positive: BoxSummary,
    pub controls_ok: bool,
    pub verdict: String,
    pub consequence: String,
}

pub fn run_registered_pilot(protocol_file: &Path) -> Result<FilmTrackingReport, String> {
    let protocol_blake3 = verify_protocol_hash(protocol_file)?;

    // Worked point: (20 um, 1/2, 5 um, r = 0.1 m) -> d = [10, 5, 5/2] um, N = 2, l = 2*pi*0.2 m.
    let wp_hc = ExactRat { num: 20, den: 1 };
    let wp_f = ExactRat { num: 1, den: 2 };
    let wp_roughness = ExactRat { num: 5, den: 1 };
    let wp = exact_tracked_revolutions(wp_hc, wp_f, wp_roughness)?;
    let wp_deps = exact_deposits_um(wp_hc, wp_f, 3);
    let wp_len = tracked_length_m(wp.revolutions, 0.1);
    let expected_len = 2.0 * std::f64::consts::PI * 0.2;
    let worked_ok = wp.revolutions == 2
        && wp.hit_exact_boundary
        && wp_deps == vec![(10, 1), (5, 1), (5, 2)]
        && (wp_len - expected_len).abs() < 1.0e-12;

    let admitted = evaluate_box(&ParameterBox::admitted_registered())?;
    let ctrl_negative = evaluate_box(&ParameterBox::planted_no_tracking())?;
    let ctrl_positive = evaluate_box(&ParameterBox::planted_positive_worked())?;

    let controls_ok = worked_ok
        && admitted.closed_form_mismatches_non_boundary == 0
        && ctrl_negative.verdict == "falsifier-holds"
        && ctrl_negative.max_revolutions == 0
        && ctrl_positive.verdict == "falsifier-rejected"
        && ctrl_positive.max_revolutions >= 2;

    let verdict = if !controls_ok {
        "inconclusive".to_owned()
    } else {
        admitted.verdict.clone()
    };

    let consequence = if verdict == "falsifier-rejected" {
        format!(
            "falsifier rejected: tracked low-friction length reaches at least one circumference on {:.2}% ({}/{}) of the assumed admitted box (median {:.1} rev, max {} rev; N = 0 strictly on h_c * f < sigma); N19b-08..N19b-10 may proceed pending OPEN-HAB-8 parameter sourcing and KILL-ADVECT spill-battery measurement in N19b-11",
            admitted.share_at_least_one * 100.0,
            admitted.count_at_least_one,
            admitted.grid_points,
            admitted.median_revolutions,
            admitted.max_revolutions
        )
    } else if verdict == "falsifier-holds" {
        "falsifier holds: tracked low-friction length is under one wheel circumference across the entire admitted box; N19b-08..N19b-10 are not funded and static film-friction patches ship (KILL-ADVECT)".to_owned()
    } else {
        "inconclusive: a known answer or planted-box negative control failed".to_owned()
    };

    Ok(FilmTrackingReport {
        protocol_path: PROTOCOL_PATH.to_owned(),
        protocol_blake3,
        worked_n: wp.revolutions,
        worked_length_m: wp_len,
        worked_deposits_um: wp_deps,
        worked_ok,
        admitted,
        ctrl_negative,
        ctrl_positive,
        controls_ok,
        verdict,
        consequence,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Canonical sorted-key JSON receipt containing the box, the exact rational grid, corners,
/// summary, worked point, controls, and wheel/legged length tables.
#[must_use]
pub fn report_to_canonical_json(r: &FilmTrackingReport) -> String {
    let mut corners = String::from("[");
    for (i, c) in r.admitted.corners.iter().enumerate() {
        if i > 0 {
            corners.push(',');
        }
        let _ = write!(
            corners,
            "{{\"f\":{:.2},\"h_c_um\":{:.1},\"revolutions\":{},\"sigma_um\":{:.1}}}",
            c.f, c.h_c_um, c.revolutions, c.sigma_um
        );
    }
    corners.push(']');

    // Compact exact rational grid: each tuple is [h_c_um, f_num, f_den, sigma_um, revolutions].
    let mut grid = String::with_capacity(r.admitted.grid.len() * 18 + 2);
    grid.push('[');
    for (i, g) in r.admitted.grid.iter().enumerate() {
        if i > 0 {
            grid.push(',');
        }
        let _ = write!(
            grid,
            "[{},{},{},{},{}]",
            g.h_c_um.num, g.f.num, g.f.den, g.sigma_um.num, g.revolutions
        );
    }
    grid.push(']');

    let mut wheel_table = String::from("[");
    for (i, &rad) in WHEEL_RADII_M.iter().enumerate() {
        if i > 0 {
            wheel_table.push(',');
        }
        let _ = write!(
            wheel_table,
            "{{\"circumference_m\":{:.6},\"max_length_m\":{:.6},\"median_length_m\":{:.6},\"radius_m\":{:.3}}}",
            2.0 * std::f64::consts::PI * rad,
            tracked_length_m(r.admitted.max_revolutions, rad),
            r.admitted.median_revolutions * 2.0 * std::f64::consts::PI * rad,
            rad
        );
    }
    wheel_table.push(']');

    let mut deps = String::from("[");
    for (i, &(n, d)) in r.worked_deposits_um.iter().enumerate() {
        if i > 0 {
            deps.push(',');
        }
        let _ = write!(deps, "\"{n}/{d}\"");
    }
    deps.push(']');

    let mut out = String::with_capacity(grid.len() + 2048);
    let _ = writeln!(
        out,
        "{{\
\"admitted_box\":{{\
\"closed_form_mismatches_non_boundary\":{},\
\"corners\":{},\
\"count_at_least_one\":{},\
\"count_zero\":{},\
\"exact_boundary_hits\":{},\
\"f_range\":[0.10,0.90],\
\"grid_points\":{},\
\"h_c_range_um\":[5,100],\
\"max_revolutions\":{},\
\"median_revolutions\":{:.3},\
\"min_revolutions\":{},\
\"provenance\":\"assumed_pending_OPEN-HAB-8\",\
\"share_at_least_one\":{:.6},\
\"share_zero\":{:.6},\
\"sigma_range_um\":[1,20],\
\"zero_subbox_condition\":{}\
}},\
\"consequence\":{},\
\"controls\":{{\
\"all_ok\":{},\
\"planted_negative_no_tracking\":{{\"max_revolutions\":{},\"share_at_least_one\":{:.6},\"verdict\":{}}},\
\"planted_positive_worked_box\":{{\"max_revolutions\":{},\"share_at_least_one\":{:.6},\"verdict\":{}}}\
}},\
\"grid\":{},\
\"grid_columns\":[\"h_c_um\",\"f_num\",\"f_den\",\"sigma_um\",\"revolutions\"],\
\"legged_footfall_table\":{{\"max_tracked_length_m\":{:.6},\"median_tracked_length_m\":{:.6},\"stride_m\":{:.2}}},\
\"pilot_id\":\"PILOT-HAB-02\",\
\"protocol_blake3\":{},\
\"protocol_path\":{},\
\"verdict\":{},\
\"wheel_length_table\":{},\
\"worked_point\":{{\"deposits_um\":{},\"length_m\":{:.6},\"ok\":{},\"revolutions\":{}}}\
}}",
        r.admitted.closed_form_mismatches_non_boundary,
        corners,
        r.admitted.count_at_least_one,
        r.admitted.count_zero,
        r.admitted.exact_boundary_hits,
        r.admitted.grid_points,
        r.admitted.max_revolutions,
        r.admitted.median_revolutions,
        r.admitted.min_revolutions,
        r.admitted.share_at_least_one,
        r.admitted.share_zero,
        json_escape(&r.admitted.zero_subbox_condition),
        json_escape(&r.consequence),
        r.controls_ok,
        r.ctrl_negative.max_revolutions,
        r.ctrl_negative.share_at_least_one,
        json_escape(&r.ctrl_negative.verdict),
        r.ctrl_positive.max_revolutions,
        r.ctrl_positive.share_at_least_one,
        json_escape(&r.ctrl_positive.verdict),
        grid,
        f64::from(r.admitted.max_revolutions) * LEGGED_STRIDE_M,
        r.admitted.median_revolutions * LEGGED_STRIDE_M,
        LEGGED_STRIDE_M,
        json_escape(&format!("blake3:{}", r.protocol_blake3)),
        json_escape(&r.protocol_path),
        json_escape(&r.verdict),
        wheel_table,
        deps,
        r.worked_length_m,
        r.worked_ok,
        r.worked_n,
    );
    out
}

/// Find the first differing `[h_c_um,f_num,f_den,sigma_um,revolutions]` grid tuple between two
/// canonical JSON receipts (diagnostic helper for `--verify`).
#[must_use]
pub fn first_differing_grid_tuple(expected_json: &str, observed_json: &str) -> Option<String> {
    fn extract(s: &str) -> Option<Vec<&str>> {
        let marker = "\"grid\":[";
        let start = s.find(marker)? + marker.len();
        let rest = &s[start..];
        let end = rest.find("],\"grid_columns\"")?;
        let inner = &rest[..end];
        Some(inner.split("],[").collect())
    }
    let left = extract(expected_json)?;
    let right = extract(observed_json)?;
    for (idx, (&a, &b)) in left.iter().zip(right.iter()).enumerate() {
        if a != b {
            return Some(format!(
                "grid index {idx}: expected [{}], observed [{}]",
                a.trim_matches(&['[', ']'][..]),
                b.trim_matches(&['[', ']'][..])
            ));
        }
    }
    if left.len() != right.len() {
        return Some(format!(
            "grid length mismatch: expected {}, observed {}",
            left.len(),
            right.len()
        ));
    }
    None
}

#[cfg(test)]
#[path = "../tests.rs"]
mod tests;
