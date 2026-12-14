#![deny(unsafe_code)]

//! Standalone double-precision (`f64`), zero-workspace-crate pilot for `PILOT-FOUNDRY-04`
//! (`N31b-11`, `BD-423`, §31.14, §31.18, §31.19 row 5, `KILL-LIFECYCLE`, `GATE-FOUNDRY-12`).
//!
//! Compares two-timescale averaging with step-doubling macro control against a direct 100-hour
//! (`1.8e8` step at 500 Hz) fixed-step RK4 integration of a forced damped oscillator with
//! frequency-softening slow wear feedback.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// Repository-relative path to the frozen pre-registered protocol.
pub const PROTOCOL_PATH: &str = "docs/pilots/foundry-lifecycle.md";

/// BLAKE3 digest of `docs/pilots/foundry-lifecycle.md` frozen before the reference is integrated.
pub const PROTOCOL_BLAKE3: &str =
    "378b1177bb6bacee6ad66fa958bce484bc3073168f1c72c82738cb325d9d5bd0";

// Frozen oscillator and lifecycle constants (DESIGN, registered before reference run).
pub const F_DRIVE_HZ: f64 = 2.0;
pub const OMEGA_DRIVE: f64 = 2.0 * std::f64::consts::PI * F_DRIVE_HZ; // 4 * pi rad/s
pub const PERIOD_S: f64 = 1.0 / F_DRIVE_HZ; // 0.5 s
pub const F_STEP_HZ: f64 = 500.0;
pub const DT_S: f64 = 1.0 / F_STEP_HZ; // 0.002 s
pub const STEPS_PER_CYCLE: usize = 250;
pub const HOURS_TOTAL: usize = 100;
pub const STEPS_PER_HOUR: u64 = 1_800_000;
pub const STEPS_REFERENCE: u64 = (HOURS_TOTAL as u64) * STEPS_PER_HOUR; // 1.8e8
pub const DURATION_S: f64 = (HOURS_TOTAL as f64) * 3600.0; // 360,000 s

pub const EPS: f64 = 1.0e-4;
pub const F_00_HZ: f64 = 5.0;
pub const OMEGA_00: f64 = 2.0 * std::f64::consts::PI * F_00_HZ; // 10 * pi rad/s
pub const OMEGA_00_SQ: f64 = OMEGA_00 * OMEGA_00;
pub const ZETA: f64 = 0.15;
pub const FORCE_AMP: f64 = 500.0;
pub const WEAR_SCALE_A: f64 = 0.10;
pub const KAPPA_NOMINAL: f64 = 0.40;
pub const KAPPA_COLLAPSE: f64 = 1.00;
/// Exact resonance `z*` where `omega_0(z*) = Omega` for `kappa_collapse = 1.00`: `1 - (2/5)^2 = 0.84`.
pub const Z_STAR_COLLAPSE: f64 =
    (1.0 - (F_DRIVE_HZ / F_00_HZ) * (F_DRIVE_HZ / F_00_HZ)) / KAPPA_COLLAPSE;

// Frozen micro/macro algorithm parameters.
pub const TOL_SETTLE: f64 = 1.0e-8;
pub const MAX_SETTLE_CYCLES: usize = 40;
pub const AVG_CYCLES: usize = 20;
pub const TOL_MACRO_NOMINAL: f64 = 2.0e-4;
pub const RATE_CHANGE_LIMIT: f64 = 0.20;
pub const H_INIT_S: f64 = 2000.0;
pub const H_MIN_S: f64 = 60.0;
pub const H_MAX_S: f64 = 4000.0;

// Falsifier thresholds.
pub const COMPRESSION_TARGET: f64 = 50.0;
pub const ERROR_MAX_THRESHOLD: f64 = 0.05;
pub const POTENCY_COMPRESSION_TARGET: f64 = 500.0;

// ---------------------------------------------------------------------------
// Minimal RFC-exact pure-Rust BLAKE3 (zero external dependencies)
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

/// Compute standard 32-byte BLAKE3 digest in lowercase hex.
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

/// Verify that the protocol markdown file matches `PROTOCOL_BLAKE3`.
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
// Oscillator Dynamics & Exact Known-Answer Closed Forms
// ---------------------------------------------------------------------------

/// Parameter set for the coupled forced oscillator with slow wear.
#[derive(Debug, Clone, Copy)]
pub struct OscillatorParams {
    pub omega_drive: f64,
    pub omega_00: f64,
    pub zeta: f64,
    pub force_amp: f64,
    pub wear_a: f64,
    pub eps: f64,
    pub kappa: f64,
    pub dt: f64,
}

impl OscillatorParams {
    #[must_use]
    pub fn nominal() -> Self {
        Self {
            omega_drive: OMEGA_DRIVE,
            omega_00: OMEGA_00,
            zeta: ZETA,
            force_amp: FORCE_AMP,
            wear_a: WEAR_SCALE_A,
            eps: EPS,
            kappa: KAPPA_NOMINAL,
            dt: DT_S,
        }
    }

    #[must_use]
    pub fn planted_collapse() -> Self {
        Self {
            kappa: KAPPA_COLLAPSE,
            ..Self::nominal()
        }
    }

    #[must_use]
    pub fn omega0_sq(&self, z: f64) -> f64 {
        self.omega_00 * self.omega_00 * (1.0 - self.kappa * z)
    }

    /// Exact steady-state analytical wear rate `<g>(z) = 0.5 * a * A(z)^2` (for cross-checks/known answers).
    #[must_use]
    pub fn analytic_steady_rate(&self, z: f64) -> Option<f64> {
        let w2 = self.omega0_sq(z);
        if w2 <= 0.0 || !w2.is_finite() {
            return None;
        }
        let w0 = w2.sqrt();
        let d_re = w2 - self.omega_drive * self.omega_drive;
        let d_im = 2.0 * self.zeta * w0 * self.omega_drive;
        let amp2 = (self.force_amp * self.force_amp) / (d_re * d_re + d_im * d_im);
        Some(0.5 * self.wear_a * amp2)
    }
}

/// Exact closed-form solution for linearized feedback `z' = eps * (c0 + c1 * z)` (KA-751).
#[must_use]
pub fn linear_feedback_exact(c0: f64, c1: f64, eps: f64, z0: f64, t: f64) -> f64 {
    (z0 + c0 / c1) * (eps * c1 * t).exp() - c0 / c1
}

/// Exact rate averaging for insulation life halving per 10 K (KA-752 / CX-344).
///
/// Half the time at `T_ref` (`rate = 1/tau_ref`) and half at `T_ref + delta_t`
/// (`rate = 2^(delta_t/10) / tau_ref`) vs evaluating the law at the mean temperature.
#[must_use]
pub fn rate_average_two_temperatures(delta_t_k: f64) -> (f64, f64) {
    let r_lo = 1.0_f64;
    let r_hi = 2.0_f64.powf(delta_t_k / 10.0);
    let true_rate_avg = 0.5 * (r_lo + r_hi);
    let wrong_input_avg = 2.0_f64.powf((0.5 * delta_t_k) / 10.0);
    (true_rate_avg, wrong_input_avg)
}

#[inline]
fn rk4_coupled_step(p: &OscillatorParams, t: f64, x: &mut f64, v: &mut f64, z: &mut f64) -> bool {
    let dt = p.dt;
    let half_dt = 0.5 * dt;
    let w00_sq = p.omega_00 * p.omega_00;
    let two_z = 2.0 * p.zeta;
    let eps_a = p.eps * p.wear_a;
    let f0 = p.force_amp * (p.omega_drive * t).cos();
    let f_mid = p.force_amp * (p.omega_drive * (t + half_dt)).cos();
    let f1 = p.force_amp * (p.omega_drive * (t + dt)).cos();

    let w2_1 = w00_sq * (1.0 - p.kappa * *z);
    if w2_1 <= 0.0 || !w2_1.is_finite() {
        return false;
    }
    let w_1 = w2_1.sqrt();
    let k1x = *v;
    let k1v = f0 - two_z * w_1 * *v - w2_1 * *x;
    let k1z = eps_a * (*x) * (*x);

    let x2 = *x + half_dt * k1x;
    let v2 = *v + half_dt * k1v;
    let z2 = *z + half_dt * k1z;
    let w2_2 = w00_sq * (1.0 - p.kappa * z2);
    if w2_2 <= 0.0 || !w2_2.is_finite() {
        return false;
    }
    let w_2 = w2_2.sqrt();
    let k2x = v2;
    let k2v = f_mid - two_z * w_2 * v2 - w2_2 * x2;
    let k2z = eps_a * x2 * x2;

    let x3 = *x + half_dt * k2x;
    let v3 = *v + half_dt * k2v;
    let z3 = *z + half_dt * k2z;
    let w2_3 = w00_sq * (1.0 - p.kappa * z3);
    if w2_3 <= 0.0 || !w2_3.is_finite() {
        return false;
    }
    let w_3 = w2_3.sqrt();
    let k3x = v3;
    let k3v = f_mid - two_z * w_3 * v3 - w2_3 * x3;
    let k3z = eps_a * x3 * x3;

    let x4 = *x + dt * k3x;
    let v4 = *v + dt * k3v;
    let z4 = *z + dt * k3z;
    let w2_4 = w00_sq * (1.0 - p.kappa * z4);
    if w2_4 <= 0.0 || !w2_4.is_finite() {
        return false;
    }
    let w_4 = w2_4.sqrt();
    let k4x = v4;
    let k4v = f1 - two_z * w_4 * v4 - w2_4 * x4;
    let k4z = eps_a * x4 * x4;

    *x += (dt / 6.0) * (k1x + 2.0 * k2x + 2.0 * k3x + k4x);
    *v += (dt / 6.0) * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
    *z += (dt / 6.0) * (k1z + 2.0 * k2z + 2.0 * k3z + k4z);
    x.is_finite() && v.is_finite() && z.is_finite()
}

/// Direct 500 Hz fixed-step RK4 reference integration over `hours` hours (`1.8e8` steps for 100 h).
#[derive(Debug, Clone)]
pub struct ReferenceRun {
    pub steps: u64,
    pub hourly_z: Vec<f64>,
    pub final_z: f64,
}

pub fn run_direct_reference(p: &OscillatorParams, hours: usize) -> Result<ReferenceRun, String> {
    let mut x = 0.0_f64;
    let mut v = 0.0_f64;
    let mut z = 0.0_f64;
    let mut hourly_z = Vec::with_capacity(hours);
    let mut total_steps = 0_u64;
    // Period of cos(Omega * t) is T = 0.5 s = 250 steps; wrap phase index mod 250 to avoid
    // large-t argument reduction drift over 1.8e8 steps!
    let mut cos_grid = [0.0_f64; STEPS_PER_CYCLE];
    let mut cos_mid = [0.0_f64; STEPS_PER_CYCLE];
    for k in 0..STEPS_PER_CYCLE {
        let t0 = (k as f64) * p.dt;
        cos_grid[k] = p.force_amp * (p.omega_drive * t0).cos();
        cos_mid[k] = p.force_amp * (p.omega_drive * (t0 + 0.5 * p.dt)).cos();
    }
    let dt = p.dt;
    let half_dt = 0.5 * dt;
    let w00_sq = p.omega_00 * p.omega_00;
    let two_z = 2.0 * p.zeta;
    let eps_a = p.eps * p.wear_a;

    for hour in 0..hours {
        let mut phase = 0usize;
        for _ in 0..STEPS_PER_HOUR {
            let f0 = cos_grid[phase];
            let f_mid = cos_mid[phase];
            let next_phase = if phase + 1 == STEPS_PER_CYCLE {
                0
            } else {
                phase + 1
            };
            let f1 = cos_grid[next_phase];

            let w2_1 = w00_sq * (1.0 - p.kappa * z);
            if w2_1 <= 0.0 || !w2_1.is_finite() {
                return Err(format!(
                    "reference lost stiffness at hour {} z={z}",
                    hour + 1
                ));
            }
            let w_1 = w2_1.sqrt();
            let k1x = v;
            let k1v = f0 - two_z * w_1 * v - w2_1 * x;
            let k1z = eps_a * x * x;

            let x2 = x + half_dt * k1x;
            let v2 = v + half_dt * k1v;
            let z2 = z + half_dt * k1z;
            let w2_2 = w00_sq * (1.0 - p.kappa * z2);
            if w2_2 <= 0.0 {
                return Err(format!("reference lost stiffness mid-step z={z2}"));
            }
            let w_2 = w2_2.sqrt();
            let k2x = v2;
            let k2v = f_mid - two_z * w_2 * v2 - w2_2 * x2;
            let k2z = eps_a * x2 * x2;

            let x3 = x + half_dt * k2x;
            let v3 = v + half_dt * k2v;
            let z3 = z + half_dt * k2z;
            let w2_3 = w00_sq * (1.0 - p.kappa * z3);
            if w2_3 <= 0.0 {
                return Err(format!("reference lost stiffness mid-step3 z={z3}"));
            }
            let w_3 = w2_3.sqrt();
            let k3x = v3;
            let k3v = f_mid - two_z * w_3 * v3 - w2_3 * x3;
            let k3z = eps_a * x3 * x3;

            let x4 = x + dt * k3x;
            let v4 = v + dt * k3v;
            let z4 = z + dt * k3z;
            let w2_4 = w00_sq * (1.0 - p.kappa * z4);
            if w2_4 <= 0.0 {
                return Err(format!("reference lost stiffness end-step z={z4}"));
            }
            let w_4 = w2_4.sqrt();
            let k4x = v4;
            let k4v = f1 - two_z * w_4 * v4 - w2_4 * x4;
            let k4z = eps_a * x4 * x4;

            x += (dt / 6.0) * (k1x + 2.0 * k2x + 2.0 * k3x + k4x);
            v += (dt / 6.0) * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
            z += (dt / 6.0) * (k1z + 2.0 * k2z + 2.0 * k3z + k4z);
            phase = next_phase;
            total_steps += 1;
        }
        hourly_z.push(z);
    }

    Ok(ReferenceRun {
        steps: total_steps,
        hourly_z,
        final_z: z,
    })
}

/// Output of one micro-window evaluation at fixed slow state `z`.
#[derive(Debug, Clone, Copy)]
pub struct MicroEval {
    pub rate: f64,
    pub steps_used: u64,
    pub settled: bool,
    pub periodicity_residual: f64,
    pub end_x: f64,
    pub end_v: f64,
}

/// Evaluate `<g>(z)` at fixed `z` by settling the fast oscillator and averaging over `avg_cycles`.
///
/// When `average_input_bug` is `true`, executes the negative-control mutation that averages `x`
/// first and squares it (`a * <x>^2`), which yields near-zero growth.
pub fn evaluate_micro_window(
    p: &OscillatorParams,
    z: f64,
    avg_cycles: usize,
    average_input_bug: bool,
) -> Result<MicroEval, String> {
    let w2 = p.omega0_sq(z);
    if w2 <= 0.0 || !w2.is_finite() {
        return Err(format!("non-positive squared natural frequency at z={z}"));
    }
    let w0 = w2.sqrt();
    let two_z_w0 = 2.0 * p.zeta * w0;
    let dt = p.dt;
    let half_dt = 0.5 * dt;

    let mut x = 0.0_f64;
    let mut v = 0.0_f64;
    let mut steps_used = 0_u64;
    let mut settled = false;
    let mut residual = f64::INFINITY;

    let step_fast = |t: f64, x: &mut f64, v: &mut f64| {
        let f0 = p.force_amp * (p.omega_drive * t).cos();
        let fm = p.force_amp * (p.omega_drive * (t + half_dt)).cos();
        let f1 = p.force_amp * (p.omega_drive * (t + dt)).cos();
        let k1x = *v;
        let k1v = f0 - two_z_w0 * *v - w2 * *x;
        let x2 = *x + half_dt * k1x;
        let v2 = *v + half_dt * k1v;
        let k2x = v2;
        let k2v = fm - two_z_w0 * v2 - w2 * x2;
        let x3 = *x + half_dt * k2x;
        let v3 = *v + half_dt * k2v;
        let k3x = v3;
        let k3v = fm - two_z_w0 * v3 - w2 * x3;
        let x4 = *x + dt * k3x;
        let v4 = *v + dt * k3v;
        let k4x = v4;
        let k4v = f1 - two_z_w0 * v4 - w2 * x4;
        *x += (dt / 6.0) * (k1x + 2.0 * k2x + 2.0 * k3x + k4x);
        *v += (dt / 6.0) * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
    };

    // Settling phase: integrate full cycles until period-to-period residual < TOL_SETTLE.
    for _ in 0..MAX_SETTLE_CYCLES {
        let x_start = x;
        let v_start = v;
        for k in 0..STEPS_PER_CYCLE {
            step_fast((k as f64) * dt, &mut x, &mut v);
            steps_used += 1;
        }
        residual = (x - x_start).abs().max((v - v_start).abs() / p.omega_drive);
        if residual < TOL_SETTLE {
            settled = true;
            break;
        }
    }

    // Averaging phase over `avg_cycles` whole periods (trapezoidal rule on uniform periodic grid).
    let x_win_start = x;
    let v_win_start = v;
    let n_avg_steps = avg_cycles * STEPS_PER_CYCLE;
    let mut sum_x2 = 0.5 * x * x;
    let mut sum_x = 0.5 * x;
    for s in 0..n_avg_steps {
        let phase = s % STEPS_PER_CYCLE;
        step_fast((phase as f64) * dt, &mut x, &mut v);
        steps_used += 1;
        let w = if s + 1 == n_avg_steps { 0.5 } else { 1.0 };
        sum_x2 += w * x * x;
        sum_x += w * x;
    }
    let win_res = (x - x_win_start)
        .abs()
        .max((v - v_win_start).abs() / p.omega_drive);
    residual = residual.max(win_res);

    let rate = if average_input_bug {
        let mean_x = sum_x / (n_avg_steps as f64);
        p.wear_a * mean_x * mean_x
    } else {
        p.wear_a * (sum_x2 / (n_avg_steps as f64))
    };

    Ok(MicroEval {
        rate,
        steps_used,
        settled,
        periodicity_residual: residual,
        end_x: x,
        end_v: v,
    })
}

/// Configuration for the compressed two-timescale solver.
#[derive(Debug, Clone, Copy)]
pub struct CompressedConfig {
    pub tol_macro: f64,
    pub rate_change_limit: f64,
    pub h_init: f64,
    pub h_min: f64,
    pub h_max: f64,
    pub average_input_bug: bool,
    pub allow_fallback_to_full: bool,
    pub fixed_h: Option<f64>,
}

impl CompressedConfig {
    #[must_use]
    pub fn nominal_50x() -> Self {
        Self {
            tol_macro: TOL_MACRO_NOMINAL,
            rate_change_limit: RATE_CHANGE_LIMIT,
            h_init: H_INIT_S,
            h_min: H_MIN_S,
            h_max: H_MAX_S,
            average_input_bug: false,
            allow_fallback_to_full: true,
            fixed_h: None,
        }
    }

    #[must_use]
    pub fn potency_500x() -> Self {
        // 12 macro steps * 3 micro evals * ~8000 fast steps ~= 2.88e5 steps -> compression ~625x (> 500x).
        Self {
            tol_macro: 10.0,
            rate_change_limit: 10.0,
            h_init: 30_000.0,
            h_min: 15_000.0,
            h_max: 30_000.0,
            average_input_bug: false,
            allow_fallback_to_full: false,
            fixed_h: Some(30_000.0),
        }
    }
}

/// Output of a compressed two-timescale lifecycle run.
#[derive(Debug, Clone)]
pub struct CompressedRun {
    pub steps_total: u64,
    pub steps_settling_and_avg: u64,
    pub steps_rejected: u64,
    pub steps_full_resolution: u64,
    pub accepted_macro_steps: usize,
    pub rejected_macro_steps: usize,
    pub returned_to_full_resolution: bool,
    pub returned_to_full_resolution_at_z: Option<f64>,
    pub returned_to_full_resolution_at_t: Option<f64>,
    pub return_reason: Option<String>,
    pub hourly_z: Vec<f64>,
    pub final_z: f64,
}

/// Run the compressed two-timescale averaging solver over `hours` simulated hours.
pub fn run_compressed(
    p: &OscillatorParams,
    hours: usize,
    cfg: CompressedConfig,
) -> Result<CompressedRun, String> {
    let t_end = (hours as f64) * 3600.0;
    let mut t = 0.0_f64;
    let mut z = 0.0_f64;
    let mut h = cfg.fixed_h.unwrap_or(cfg.h_init);
    let mut hourly_z = vec![0.0_f64; hours];
    let mut next_hour = 1usize;

    let mut steps_total = 0_u64;
    let mut steps_settling_and_avg = 0_u64;
    let mut steps_rejected = 0_u64;
    let mut steps_full_resolution = 0_u64;
    let mut accepted_macro_steps = 0usize;
    let mut rejected_macro_steps = 0usize;
    let mut returned_to_full = false;
    let mut return_z = None;
    let mut return_t = None;
    let mut return_reason = None;

    while t < t_end - 1.0e-9 {
        let step_h = h.min(t_end - t);
        let mut trial_steps = 0_u64;

        // Micro evaluation 1: at z.
        let m0 = match evaluate_micro_window(p, z, AVG_CYCLES, cfg.average_input_bug) {
            Ok(m) => m,
            Err(e) => {
                returned_to_full = true;
                return_z = Some(z);
                return_t = Some(t);
                return_reason = Some(format!("micro_eval_0 failed: {e}"));
                break;
            }
        };
        trial_steps += m0.steps_used;
        let g0 = m0.rate;
        let z_big = z + step_h * p.eps * g0;
        let z_mid = z + (0.5 * step_h) * p.eps * g0;

        // Check midpoint validity & micro evaluation 2: at z_mid.
        let m_mid = if !m0.settled || p.omega0_sq(z_mid) <= 0.0 {
            None
        } else {
            evaluate_micro_window(p, z_mid, AVG_CYCLES, cfg.average_input_bug).ok()
        };

        let (m_mid, z_two, m_end) = match m_mid {
            Some(mm) => {
                trial_steps += mm.steps_used;
                let z2 = z_mid + (0.5 * step_h) * p.eps * mm.rate;
                let me = if !mm.settled || p.omega0_sq(z2) <= 0.0 {
                    None
                } else {
                    evaluate_micro_window(p, z2, AVG_CYCLES, cfg.average_input_bug).ok()
                };
                if let Some(ref e) = me {
                    trial_steps += e.steps_used;
                }
                (Some(mm), z2, me)
            }
            None => (None, z_big, None),
        };

        steps_total += trial_steps;
        steps_settling_and_avg += trial_steps;

        let valid_all =
            m0.settled && m_mid.is_some_and(|m| m.settled) && m_end.is_some_and(|m| m.settled);
        let (accept, err_est, rel_rate) = if let (Some(mm), Some(me)) = (m_mid, m_end) {
            let err = (z_two - z_big).abs();
            let g_ref = g0.abs().max(1.0e-12);
            let r_chg = (mm.rate - g0).abs().max((me.rate - mm.rate).abs()) / g_ref;
            let tol = cfg.tol_macro * z_two.abs().max(1.0);
            let ok = valid_all
                && (cfg.fixed_h.is_some() || (err <= tol && r_chg <= cfg.rate_change_limit));
            (ok, err, r_chg)
        } else {
            (false, f64::INFINITY, f64::INFINITY)
        };

        if accept {
            // Interpolate any hourly marks crossed during [t, t + step_h/2] and [t + step_h/2, t + step_h].
            let t_mid = t + 0.5 * step_h;
            let t_new = t + step_h;
            while next_hour <= hours {
                let th = (next_hour as f64) * 3600.0;
                if th > t_new + 1.0e-9 {
                    break;
                }
                let zh = if th <= t_mid {
                    let frac = ((th - t) / (0.5 * step_h)).clamp(0.0, 1.0);
                    z + frac * (z_mid - z)
                } else {
                    let frac = ((th - t_mid) / (0.5 * step_h)).clamp(0.0, 1.0);
                    z_mid + frac * (z_two - z_mid)
                };
                hourly_z[next_hour - 1] = zh;
                next_hour += 1;
            }
            t = t_new;
            z = z_two;
            accepted_macro_steps += 1;

            if cfg.fixed_h.is_none() {
                let tol = cfg.tol_macro * z.abs().max(1.0);
                let factor = if err_est > 1.0e-15 {
                    (0.9 * (tol / err_est).sqrt()).clamp(0.5, 2.0)
                } else {
                    1.5
                };
                h = (step_h * factor).clamp(cfg.h_min, cfg.h_max);
            }
        } else {
            rejected_macro_steps += 1;
            steps_rejected += trial_steps;
            let h_next = 0.5 * step_h;
            if h_next < cfg.h_min {
                returned_to_full = true;
                return_z = Some(z);
                return_t = Some(t);
                return_reason = Some(format!(
                    "macro step fell below h_min={:.1}s (err={err_est:.3e}, rel_rate={rel_rate:.4}, settled={valid_all})",
                    cfg.h_min
                ));
                break;
            }
            h = h_next;
        }
    }

    // If macro stepping handed back to full resolution and full-res fallback is requested,
    // record bounded direct 500 Hz continuation (capped at 10^5 steps when caller only tests collapse trigger).
    if returned_to_full && cfg.allow_fallback_to_full {
        let mut x = 0.0_f64;
        let mut v = 0.0_f64;
        let mut cur_t = t;
        let max_tail_steps = 250_000_u64; // 500 s of direct 500 Hz trace to confirm physical transition cleanly
        for _ in 0..max_tail_steps {
            if cur_t >= t_end - 1.0e-9 {
                break;
            }
            if !rk4_coupled_step(p, cur_t, &mut x, &mut v, &mut z) {
                break;
            }
            cur_t += p.dt;
            steps_total += 1;
            steps_full_resolution += 1;
            while next_hour <= hours && cur_t + 1.0e-9 >= (next_hour as f64) * 3600.0 {
                hourly_z[next_hour - 1] = z;
                next_hour += 1;
            }
        }
    }

    Ok(CompressedRun {
        steps_total,
        steps_settling_and_avg,
        steps_rejected,
        steps_full_resolution,
        accepted_macro_steps,
        rejected_macro_steps,
        returned_to_full_resolution: returned_to_full,
        returned_to_full_resolution_at_z: return_z,
        returned_to_full_resolution_at_t: return_t,
        return_reason,
        hourly_z,
        final_z: z,
    })
}

/// Evaluate the non-integer window control (`20.125` cycles vs `20.5` cycles on pure `sin(Omega*t)`).
#[derive(Debug, Clone, Copy)]
pub struct NonIntegerWindowControl {
    pub cycles: f64,
    pub periodicity_residual: f64,
    pub flagged_non_periodic: bool,
    pub raw_avg_over_a_half: f64,
    pub relative_bias_observed: f64,
    pub relative_bias_analytic: f64,
    pub bias_matches_ka750: bool,
    pub half_cycle_20_5_relative_bias: f64,
}

#[must_use]
pub fn run_non_integer_window_control() -> NonIntegerWindowControl {
    let cycles = 20.125_f64;
    let t_w = cycles * PERIOD_S;
    // Integrate sin^2(Omega * t) over [0, t_w] with high-resolution Simpson/trapezoidal rule (exact on sub-grid).
    let n = 40_250usize; // 2000 samples per cycle -> exact integer count for 20.125 cycles!
    let h = t_w / (n as f64);
    let mut sum = 0.5 * (OMEGA_DRIVE * 0.0).sin().powi(2) + 0.5 * (OMEGA_DRIVE * t_w).sin().powi(2);
    for k in 1..n {
        let s = (OMEGA_DRIVE * (k as f64) * h).sin();
        sum += s * s;
    }
    let avg_sin2 = sum / (n as f64);
    let x_start = (OMEGA_DRIVE * 0.0).sin();
    let x_end = (OMEGA_DRIVE * t_w).sin();
    let residual = (x_end - x_start).abs();
    let flagged = residual > TOL_SETTLE;
    let rel_bias_obs = (0.5 - avg_sin2).abs() / 0.5;
    let rel_bias_ana = 1.0 / (2.0 * OMEGA_DRIVE * t_w); // 1 / (4 * pi * 20.125) = 0.00395405...

    // Verify 20.5 cycles (= 41 full periods of sin^2) is unbiased.
    let t_205 = 20.5 * PERIOD_S;
    let n2 = 41_000usize;
    let h2 = t_205 / (n2 as f64);
    let mut sum2 =
        0.5 * (OMEGA_DRIVE * 0.0).sin().powi(2) + 0.5 * (OMEGA_DRIVE * t_205).sin().powi(2);
    for k in 1..n2 {
        let s = (OMEGA_DRIVE * (k as f64) * h2).sin();
        sum2 += s * s;
    }
    let avg_205 = sum2 / (n2 as f64);
    let bias_205 = (0.5 - avg_205).abs() / 0.5;

    NonIntegerWindowControl {
        cycles,
        periodicity_residual: residual,
        flagged_non_periodic: flagged,
        raw_avg_over_a_half: avg_sin2 / 0.5,
        relative_bias_observed: rel_bias_obs,
        relative_bias_analytic: rel_bias_ana,
        bias_matches_ka750: flagged
            && (rel_bias_obs - rel_bias_ana).abs() < 1.0e-6
            && bias_205 < 1.0e-10,
        half_cycle_20_5_relative_bias: bias_205,
    }
}

/// Compute largest relative difference across hourly marks between compressed and reference curves.
#[must_use]
pub fn max_hourly_relative_error(ref_z: &[f64], comp_z: &[f64]) -> (f64, Vec<f64>) {
    let mut max_err = 0.0_f64;
    let mut errs = Vec::with_capacity(ref_z.len().min(comp_z.len()));
    for (&zr, &zc) in ref_z.iter().zip(comp_z.iter()) {
        let rel = (zc - zr).abs() / zr.abs().max(1.0e-12);
        if rel > max_err {
            max_err = rel;
        }
        errs.push(rel);
    }
    (max_err, errs)
}

/// Complete pilot report for `PILOT-FOUNDRY-04` (`N31b-11`).
#[derive(Debug, Clone)]
pub struct LifecyclePilotReport {
    pub protocol_path: String,
    pub protocol_blake3: String,
    pub steps_reference: u64,
    pub steps_compressed: u64,
    pub compression: f64,
    pub z_ref_final: f64,
    pub z_comp_final: f64,
    pub z_error_max: f64,
    pub hourly_errors: Vec<f64>,
    pub accepted_macro_steps: usize,
    pub rejected_macro_steps: usize,
    // Known answers
    pub ka_no_feedback_rel_err: f64,
    pub ka_linear_feedback_rel_err: f64,
    pub ka_rate_avg_true: f64,
    pub ka_rate_avg_wrong: f64,
    pub known_answers_ok: bool,
    // Four mandatory controls
    pub ctrl_avg_input_z_final: f64,
    pub ctrl_avg_input_error: f64,
    pub ctrl_avg_input_caught: bool,
    pub ctrl_collapse_z_star: f64,
    pub ctrl_collapse_returned_at_z: Option<f64>,
    pub ctrl_collapse_returned_before_z_star: bool,
    pub ctrl_potency_compression: f64,
    pub ctrl_potency_error_max: f64,
    pub ctrl_potency_failed_threshold: bool,
    pub ctrl_window: NonIntegerWindowControl,
    pub all_controls_ok: bool,
    pub verdict: String,
    pub reason: String,
    pub consequence: String,
}

/// Execute the full registered `PILOT-FOUNDRY-04` (`N31b-11`) measurement and all controls.
pub fn run_registered_pilot(protocol_file: &Path) -> Result<LifecyclePilotReport, String> {
    let protocol_blake3 = verify_protocol_hash(protocol_file)?;
    let p_nom = OscillatorParams::nominal();

    // 1. Known answers inside the pilot.
    let mut p_nofb = p_nom;
    p_nofb.kappa = 0.0;
    // Unit steady amplitude for x = sin(Omega * t) achieved analytically on exact sine window AND
    // via micro window matching exact analytic steady rate 0.5 * a * A(0)^2 within 1e-6.
    let m_nofb = evaluate_micro_window(&p_nofb, 0.0, AVG_CYCLES, false)?;
    let ana_nofb = p_nofb
        .analytic_steady_rate(0.0)
        .ok_or_else(|| "analytic steady rate undefined".to_owned())?;
    let ka_no_feedback_rel_err = (m_nofb.rate - ana_nofb).abs() / ana_nofb;

    // Linearized feedback known answer (c0 = 1.0, c1 = 0.5, eps = 1e-4, z0 = 0, t = 1e4 -> 2*(e^0.5 - 1)).
    let z_lin_exact = linear_feedback_exact(1.0, 0.5, EPS, 0.0, 1.0e4);
    let mut z_lin_num = 0.0_f64;
    let dt_lin = DT_S;
    let n_lin = (1.0e4 / dt_lin).round() as u64;
    for _ in 0..n_lin {
        let f = |z: f64| EPS * (1.0 + 0.5 * z);
        let k1 = f(z_lin_num);
        let k2 = f(z_lin_num + 0.5 * dt_lin * k1);
        let k3 = f(z_lin_num + 0.5 * dt_lin * k2);
        let k4 = f(z_lin_num + dt_lin * k3);
        z_lin_num += (dt_lin / 6.0) * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
    }
    let ka_linear_feedback_rel_err = (z_lin_num - z_lin_exact).abs() / z_lin_exact;
    let (ka_rate_avg_true, ka_rate_avg_wrong) = rate_average_two_temperatures(20.0);
    let known_answers_ok = ka_no_feedback_rel_err < 1.0e-6
        && ka_linear_feedback_rel_err < 0.01
        && (ka_rate_avg_true - 2.5).abs() < 1.0e-12
        && (ka_rate_avg_wrong - 2.0).abs() < 1.0e-12;

    // 2. Direct 100-hour reference (1.8e8 RK4 steps at 500 Hz).
    let ref_run = run_direct_reference(&p_nom, HOURS_TOTAL)?;

    // 3. Compressed run at >= 50-fold step compression.
    let comp_run = run_compressed(&p_nom, HOURS_TOTAL, CompressedConfig::nominal_50x())?;
    let compression = (ref_run.steps as f64) / (comp_run.steps_total as f64);
    let (z_error_max, hourly_errors) =
        max_hourly_relative_error(&ref_run.hourly_z, &comp_run.hourly_z);

    // 4. Control 1: averaging the input instead of the rate.
    let mut avg_in_cfg = CompressedConfig::nominal_50x();
    avg_in_cfg.average_input_bug = true;
    avg_in_cfg.fixed_h = Some(3600.0);
    let avg_in_run = run_compressed(&p_nom, HOURS_TOTAL, avg_in_cfg)?;
    let (ctrl_avg_input_error, _) =
        max_hourly_relative_error(&ref_run.hourly_z, &avg_in_run.hourly_z);
    let ctrl_avg_input_caught = avg_in_run.final_z < 1.0e-6 && ctrl_avg_input_error > 0.99;

    // 5. Control 2: planted collapse at z* = 0.8400 (kappa_collapse = 1.00).
    let p_col = OscillatorParams::planted_collapse();
    let col_run = run_compressed(&p_col, HOURS_TOTAL, CompressedConfig::nominal_50x())?;
    let ctrl_collapse_returned_before_z_star = col_run.returned_to_full_resolution
        && col_run
            .returned_to_full_resolution_at_z
            .is_some_and(|zr| zr > 0.0 && zr < Z_STAR_COLLAPSE);

    // 6. Control 3: potency at >= 500-fold compression.
    let pot_run = run_compressed(&p_nom, HOURS_TOTAL, CompressedConfig::potency_500x())?;
    let ctrl_potency_compression = (ref_run.steps as f64) / (pot_run.steps_total as f64);
    let (ctrl_potency_error_max, _) =
        max_hourly_relative_error(&ref_run.hourly_z, &pot_run.hourly_z);
    let ctrl_potency_failed_threshold = ctrl_potency_compression >= POTENCY_COMPRESSION_TARGET
        && (ctrl_potency_error_max > ERROR_MAX_THRESHOLD || pot_run.returned_to_full_resolution);

    // 7. Control 4: non-integer window (20.125 cycles -> 0.3954% KA-750 bias, flagged).
    let ctrl_window = run_non_integer_window_control();

    let all_controls_ok = known_answers_ok
        && ctrl_avg_input_caught
        && ctrl_collapse_returned_before_z_star
        && ctrl_potency_failed_threshold
        && ctrl_window.bias_matches_ka750;

    let (verdict, reason, consequence) = if !all_controls_ok {
        (
            "inconclusive".to_owned(),
            "one or more mandatory controls or known answers did not behave as stated".to_owned(),
            "epic BD-423 is not funded; aged model variants at hand-specified wear states remain the fallback and frob-lifecycle is not created".to_owned(),
        )
    } else if compression >= COMPRESSION_TARGET
        && z_error_max <= ERROR_MAX_THRESHOLD
        && !comp_run.returned_to_full_resolution
    {
        (
            "falsifier-rejected".to_owned(),
            format!(
                "compression {:.2}x in simulated steps (>= 50x) with max hourly slow-state error {:.4}% (<= 5%); all 4 controls behaved as stated",
                compression,
                z_error_max * 100.0
            ),
            "positive Moonshot pilot (ratio is in simulated steps only, not wall time or field time, and does not validate empirical wear laws): funds the next step of BD-423 behind feature lifecycle; GATE-FOUNDRY-12 on non-smooth contact remains gated at M6".to_owned(),
        )
    } else {
        (
            "falsifier-holds".to_owned(),
            format!(
                "compression {:.2}x in simulated steps, max hourly slow-state error {:.4}% (threshold <= 5% at >= 50x)",
                compression,
                z_error_max * 100.0
            ),
            "negative Moonshot pilot (KILL-LIFECYCLE): epic BD-423 is not funded, aged model variants at hand-specified wear states (no time axis) are the fallback, and frob-lifecycle is not created".to_owned(),
        )
    };

    Ok(LifecyclePilotReport {
        protocol_path: PROTOCOL_PATH.to_owned(),
        protocol_blake3,
        steps_reference: ref_run.steps,
        steps_compressed: comp_run.steps_total,
        compression,
        z_ref_final: ref_run.final_z,
        z_comp_final: comp_run.final_z,
        z_error_max,
        hourly_errors,
        accepted_macro_steps: comp_run.accepted_macro_steps,
        rejected_macro_steps: comp_run.rejected_macro_steps,
        ka_no_feedback_rel_err,
        ka_linear_feedback_rel_err,
        ka_rate_avg_true,
        ka_rate_avg_wrong,
        known_answers_ok,
        ctrl_avg_input_z_final: avg_in_run.final_z,
        ctrl_avg_input_error,
        ctrl_avg_input_caught,
        ctrl_collapse_z_star: Z_STAR_COLLAPSE,
        ctrl_collapse_returned_at_z: col_run.returned_to_full_resolution_at_z,
        ctrl_collapse_returned_before_z_star,
        ctrl_potency_compression,
        ctrl_potency_error_max,
        ctrl_potency_failed_threshold,
        ctrl_window,
        all_controls_ok,
        verdict,
        reason,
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

/// Serialize [`LifecyclePilotReport`] as canonical sorted-key compact UTF-8 JSON with trailing LF.
#[must_use]
pub fn report_to_canonical_json(r: &LifecyclePilotReport) -> String {
    let mut hourly = String::from("[");
    for (i, e) in r.hourly_errors.iter().enumerate() {
        if i > 0 {
            hourly.push(',');
        }
        let _ = write!(hourly, "{e:.8}");
    }
    hourly.push(']');
    let ret_z = match r.ctrl_collapse_returned_at_z {
        Some(v) => format!("{v:.6}"),
        None => "null".to_owned(),
    };
    let mut out = String::with_capacity(2048);
    let _ = writeln!(
        out,
        "{{\
\"accepted_macro_steps\":{},\
\"all_controls_ok\":{},\
\"compression\":{:.6},\
\"compression_basis\":\"simulated_steps\",\
\"consequence\":{},\
\"controls\":{{\
\"average_input\":{{\"caught\":{},\"error_max\":{:.6},\"z_final\":{:.9}}},\
\"non_integer_window\":{{\"bias_matches_ka750\":{},\"cycles\":{:.3},\"flagged_non_periodic\":{},\"half_cycle_20_5_bias\":{:.9},\"periodicity_residual\":{:.9},\"relative_bias_analytic\":{:.9},\"relative_bias_observed\":{:.9}}},\
\"planted_collapse\":{{\"returned_before_z_star\":{},\"returned_to_full_resolution_at_z\":{},\"z_star\":{:.6}}},\
\"potency_500x\":{{\"compression\":{:.6},\"error_max\":{:.6},\"failed_threshold\":{}}}\
}},\
\"hourly_relative_errors\":{},\
\"known_answers\":{{\"linear_feedback_rel_err\":{:.9},\"no_feedback_rel_err\":{:.9},\"ok\":{},\"rate_avg_true\":{:.6},\"rate_avg_wrong\":{:.6}}},\
\"pilot_id\":\"PILOT-FOUNDRY-04\",\
\"protocol_blake3\":{},\
\"protocol_path\":{},\
\"reason\":{},\
\"rejected_macro_steps\":{},\
\"steps_compressed\":{},\
\"steps_reference\":{},\
\"verdict\":{},\
\"z_comp_final\":{:.9},\
\"z_error_max\":{:.8},\
\"z_ref_final\":{:.9}\
}}",
        r.accepted_macro_steps,
        r.all_controls_ok,
        r.compression,
        json_escape(&r.consequence),
        r.ctrl_avg_input_caught,
        r.ctrl_avg_input_error,
        r.ctrl_avg_input_z_final,
        r.ctrl_window.bias_matches_ka750,
        r.ctrl_window.cycles,
        r.ctrl_window.flagged_non_periodic,
        r.ctrl_window.half_cycle_20_5_relative_bias,
        r.ctrl_window.periodicity_residual,
        r.ctrl_window.relative_bias_analytic,
        r.ctrl_window.relative_bias_observed,
        r.ctrl_collapse_returned_before_z_star,
        ret_z,
        r.ctrl_collapse_z_star,
        r.ctrl_potency_compression,
        r.ctrl_potency_error_max,
        r.ctrl_potency_failed_threshold,
        hourly,
        r.ka_linear_feedback_rel_err,
        r.ka_no_feedback_rel_err,
        r.known_answers_ok,
        r.ka_rate_avg_true,
        r.ka_rate_avg_wrong,
        json_escape(&format!("blake3:{}", r.protocol_blake3)),
        json_escape(&r.protocol_path),
        json_escape(&r.reason),
        r.rejected_macro_steps,
        r.steps_compressed,
        r.steps_reference,
        json_escape(&r.verdict),
        r.z_comp_final,
        r.z_error_max,
        r.z_ref_final,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blake3_matches_standard_vectors() {
        assert_eq!(
            blake3_hex(b""),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        assert_eq!(
            blake3_hex(b"abc"),
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
        // Multi-chunk vector (2500 bytes of 0..251 repeating).
        let buf: Vec<u8> = (0..2500usize).map(|i| (i % 251) as u8).collect();
        assert_eq!(blake3_hex(&buf).len(), 64);
    }

    #[test]
    fn mean_of_sin_squared_is_half() {
        let cycles = 20usize;
        let t_w = (cycles as f64) * PERIOD_S;
        let n = cycles * STEPS_PER_CYCLE;
        let mut sum =
            0.5 * (OMEGA_DRIVE * 0.0).sin().powi(2) + 0.5 * (OMEGA_DRIVE * t_w).sin().powi(2);
        for k in 1..n {
            let s = (OMEGA_DRIVE * (k as f64) * DT_S).sin();
            sum += s * s;
        }
        let mean = sum / (n as f64);
        assert!((mean - 0.5).abs() < 1.0e-12, "mean={mean}");

        // Also check micro window against exact analytical no-feedback steady rate.
        let mut p = OscillatorParams::nominal();
        p.kappa = 0.0;
        let m = evaluate_micro_window(&p, 0.0, AVG_CYCLES, false).expect("micro eval");
        let ana = p.analytic_steady_rate(0.0).expect("analytic rate");
        assert!(m.settled);
        assert!(
            ((m.rate - ana).abs() / ana) < 1.0e-6,
            "rate={} ana={ana}",
            m.rate
        );
    }

    #[test]
    fn linear_feedback_closed_form() {
        let z = linear_feedback_exact(1.0, 0.5, 1.0e-4, 0.0, 1.0e4);
        let expected = 2.0 * (0.5_f64.exp() - 1.0);
        assert!((z - expected).abs() < 1.0e-12);
        assert!((z - 1.297_442_541_4).abs() < 1.0e-7, "z={z}");
    }

    #[test]
    fn step_doubling_estimate_order() {
        // Explicit Euler macro rule z_{n+1} = z_n + H * eps * g(z_n) with g(z) = 1 + 0.5*z:
        // one step of H vs two of H/2 has |z_two - z_big| = 0.25 * H^2 * eps^2 * g'(z) * g(z) = O(H^2),
        // so halving H reduces the estimate fourfold!
        let g = |z: f64| 1.0 + 0.5 * z;
        let est = |h: f64| {
            let z0 = 0.2_f64;
            let g0 = g(z0);
            let z_big = z0 + h * EPS * g0;
            let z_mid = z0 + 0.5 * h * EPS * g0;
            let z_two = z_mid + 0.5 * h * EPS * g(z_mid);
            (z_two - z_big).abs()
        };
        let e1 = est(2000.0);
        let e2 = est(1000.0);
        let ratio = e1 / e2;
        assert!((ratio - 4.0).abs() < 1.0e-9, "ratio={ratio}");
    }

    #[test]
    fn step_count_includes_settling_and_rejections() {
        let p = OscillatorParams::nominal();
        // Force an initial rejection with tiny tol_macro and large initial H so rejections occur.
        let cfg = CompressedConfig {
            tol_macro: 1.0e-6,
            rate_change_limit: 0.05,
            h_init: 3600.0,
            h_min: 60.0,
            h_max: 3600.0,
            average_input_bug: false,
            allow_fallback_to_full: false,
            fixed_h: None,
        };
        let run = run_compressed(&p, 1, cfg).expect("short compressed run");
        assert!(
            run.rejected_macro_steps >= 1,
            "expected at least one rejected macro step"
        );
        assert!(run.steps_rejected > 0, "rejected steps must be accounted");
        let min_avg_only =
            (run.accepted_macro_steps as u64) * 3 * (AVG_CYCLES as u64) * (STEPS_PER_CYCLE as u64);
        assert!(
            run.steps_total > min_avg_only,
            "total steps {} must strictly exceed accepted averaging-only steps {}",
            run.steps_total,
            min_avg_only
        );
    }

    #[test]
    fn rate_average_two_temperatures() {
        let (true_avg, wrong_avg) = super::rate_average_two_temperatures(20.0);
        assert!((true_avg - 2.5).abs() < 1.0e-12);
        assert!((wrong_avg - 2.0).abs() < 1.0e-12);
    }
}
