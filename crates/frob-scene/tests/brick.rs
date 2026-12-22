#![forbid(unsafe_code)]

//! Band-brick codec, palette, metadata bound word, and CPU reference sampler
//! unit and property tests (bead `N19b-01`, §19.4, KA-426..428, CX-188).
//!
//! Run as: `cargo test -p frob-scene --test brick`
//! No mocks; all fixtures are synthetic and deterministic.

use std::collections::BTreeMap;

use frob_core::id::hash_blob;
use frob_scene::brick::{
    BRICK_DIM, BRICK_META_BYTES, BRICK_PALETTE_BYTES, BRICK_POOLED_BYTES, BRICK_RECORD_BYTES,
    BRICK_SAMPLES, BRICK_SAMPLES_BYTES, BRICK_SELECTORS_BYTES, BrickBoundComponents,
    BrickDirectory, BrickError, BrickMeta, BrickRecord, CpuReferenceSampler, FLAG_PALETTE_OVERFLOW,
    FieldParams, PALETTE_UNUSED, REFUSAL_RANGED_FIELD_BOUND, RegionPalette, Saturation,
    SliceBrickPool, Slot, decode, encode, get_selector, half_quant_step, linear_index,
    lipschitz_worst_case_m, quant_step as calc_quant_step, set_selector, truncate,
};

/// Deterministic SplitMix64 PRNG (class D0, zero external crates).
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0.0, 1.0)` using the top 53 bits.
    fn unit_f64(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        (bits as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    fn range_usize(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
}

/// Simple map-backed directory for synthetic multi-brick test scenes.
struct MapDirectory {
    slots: BTreeMap<[i32; 3], Slot>,
    default_slot: Slot,
}

impl MapDirectory {
    fn new(default_slot: Slot) -> Self {
        Self {
            slots: BTreeMap::new(),
            default_slot,
        }
    }

    fn insert(&mut self, coarse: [i32; 3], slot: Slot) {
        self.slots.insert(coarse, slot);
    }
}

impl BrickDirectory for MapDirectory {
    fn slot(&self, coarse: [i32; 3]) -> Slot {
        self.slots
            .get(&coarse)
            .copied()
            .unwrap_or(self.default_slot)
    }
}

/// Helper: synthesize a brick by evaluating an analytic field `f([x, y, z])` and
/// region classifier `r([x, y, z])` at every node `(i, j, k)` of coarse cell `coarse`.
fn synthesize_brick(
    origin: [f64; 3],
    params: FieldParams,
    coarse: [i32; 3],
    bound_m: f64,
    field: impl Fn([f64; 3]) -> f64,
    region_fn: impl Fn([f64; 3]) -> u16,
) -> (BrickRecord, BrickMeta) {
    let mut dists = [0.0f64; BRICK_SAMPLES];
    let mut regs = [0u16; BRICK_SAMPLES];
    for k in 0..BRICK_DIM {
        for j in 0..BRICK_DIM {
            for i in 0..BRICK_DIM {
                let p = [
                    origin[0]
                        + f64::from(coarse[0]) * params.coarse_spacing_m
                        + (i as f64) * params.fine_spacing_m,
                    origin[1]
                        + f64::from(coarse[1]) * params.coarse_spacing_m
                        + (j as f64) * params.fine_spacing_m,
                    origin[2]
                        + f64::from(coarse[2]) * params.coarse_spacing_m
                        + (k as f64) * params.fine_spacing_m,
                ];
                let (clamped, _) = truncate(field(p), params.truncation_m).expect("truncate");
                let idx = linear_index(i, j, k);
                dists[idx] = clamped;
                regs[idx] = region_fn(p);
            }
        }
    }
    let (rec, overflow) =
        BrickRecord::encode_from_fields(&dists, &regs, params.truncation_m).expect("encode brick");
    let meta = BrickMeta::from_bound_m(bound_m, overflow).expect("meta word");
    (rec, meta)
}

#[test]
fn quant_step() {
    // KA-427: T = 0.08 m -> Δq = 0.16 / 65,535 ≈ 2.4414 µm;
    // half step * 10^5 N/m ≈ 0.122 N per contact sample.
    let t = 0.08_f64;
    let dq = calc_quant_step(t);
    let dq_um = dq * 1_000_000.0;
    assert!(
        (dq_um - 2.441_443_5).abs() < 1e-4,
        "expected Δq ≈ 2.4414 µm, got {dq_um}"
    );
    let half_step = half_quant_step(t);
    let ripple_n = half_step * 1.0e5;
    assert!(
        (ripple_n - 0.122_072_2).abs() < 1e-3,
        "expected half-step ripple ≈ 0.122 N at 10^5 N/m, got {ripple_n}"
    );

    // CX-188: withdrawn ±10 m quantization over 65,536 levels -> ~0.305 mm step and ~30.5 N ripple.
    let withdrawn_step_m = 20.0_f64 / 65_536.0_f64;
    let withdrawn_step_mm = withdrawn_step_m * 1_000.0;
    let withdrawn_force_n = withdrawn_step_m * 1.0e5;
    assert!(
        (withdrawn_step_mm - 0.305_175_8).abs() < 1e-4,
        "CX-188 step expected 0.305 mm, got {withdrawn_step_mm}"
    );
    assert!(
        (withdrawn_force_n - 30.517_578).abs() < 0.05,
        "CX-188 force step expected 30.5 N, got {withdrawn_force_n}"
    );
}

#[test]
fn quant_roundtrip_half_step() {
    let t = 0.08_f64;
    let dq = calc_quant_step(t);
    let half = half_quant_step(t);
    let ulp = f64::from_bits(t.to_bits() + 1) - t;

    // Exact boundary values.
    assert_eq!(encode(-t, t).unwrap(), 0);
    assert_eq!(decode(0, t), -t);
    assert_eq!(encode(t, t).unwrap(), u16::MAX);
    assert!((decode(u16::MAX, t) - t).abs() <= ulp);

    // Exact ties round to even (verified with exact dyadic step Δq = 1.0 so ties are exact).
    let t_exact = f64::from(u16::MAX) * 0.5; // Δq = 1.0 exactly
    assert_eq!(calc_quant_step(t_exact), 1.0);
    assert_eq!(encode(-t_exact + 0.5, t_exact).unwrap(), 0); // 0.5 -> 0 (even)
    assert_eq!(encode(-t_exact + 1.5, t_exact).unwrap(), 2); // 1.5 -> 2 (even)
    assert_eq!(encode(-t_exact + 2.5, t_exact).unwrap(), 2); // 2.5 -> 2 (even)
    assert_eq!(encode(-t_exact + 3.5, t_exact).unwrap(), 4); // 3.5 -> 4 (even)
    assert_eq!(encode(0.0, t).unwrap(), 32_768); // 32767.5 -> 32768 (even)

    // Property test over 10^6 seeded values in [-T, +T]: |decode(encode(φ)) - φ| <= Δq/2.
    let mut rng = SplitMix64(0x19B0_1000_0000_0001);
    let mut max_err = 0.0_f64;
    for sample_idx in 0..1_000_000usize {
        let u = rng.unit_f64();
        let phi = -t + 2.0 * t * u;
        let q = encode(phi, t).unwrap_or_else(|e| panic!("sample {sample_idx} phi={phi}: {e}"));
        let decoded = decode(q, t);
        let err = (decoded - phi).abs();
        if err > max_err {
            max_err = err;
        }
        assert!(
            err <= half + ulp,
            "sample {sample_idx}: phi={phi}, q={q}, decoded={decoded}, err={err} > half={half} (dq={dq})"
        );
    }
    assert!(max_err <= half + ulp);
}

#[test]
fn encode_out_of_range_is_error() {
    let t = 0.08_f64;
    assert_eq!(
        encode(0.0801, t),
        Err(BrickError::OutOfStatedRange {
            value: 0.0801,
            truncation_m: t
        })
    );
    assert_eq!(
        encode(-0.09, t),
        Err(BrickError::OutOfStatedRange {
            value: -0.09,
            truncation_m: t
        })
    );
    assert_eq!(truncate(0.0801, t), Ok((0.08, true)));
    assert_eq!(truncate(-0.09, t), Ok((-0.08, true)));
    assert_eq!(truncate(0.04, t), Ok((0.04, false)));
    assert!(matches!(
        encode(f64::NAN, t),
        Err(BrickError::NonFiniteInput { .. })
    ));
}

#[test]
fn layout_bytes() {
    // KA-428 exact byte sizes.
    assert_eq!(BRICK_SAMPLES_BYTES, 1_024);
    assert_eq!(BRICK_SELECTORS_BYTES, 128);
    assert_eq!(BRICK_PALETTE_BYTES, 8);
    assert_eq!(BRICK_RECORD_BYTES, 1_160);
    assert_eq!(BRICK_META_BYTES, 4);
    assert_eq!(BRICK_POOLED_BYTES, 1_164);

    let mut samples = [0u16; BRICK_SAMPLES];
    for (idx, slot) in samples.iter_mut().enumerate() {
        *slot = (idx as u16).wrapping_mul(127);
    }
    let mut selectors = [0u8; BRICK_SELECTORS_BYTES];
    // Sample 511 must occupy the top two bits (bits 7:6) of byte 127.
    set_selector(&mut selectors, 511, 0b11).expect("set selector 511");
    assert_eq!(selectors[127], 0b1100_0000);
    for byte in &selectors[..127] {
        assert_eq!(*byte, 0);
    }
    assert_eq!(get_selector(&selectors, 511).unwrap(), 0b11);
    assert_eq!(get_selector(&selectors, 510).unwrap(), 0);

    // Sample 0 occupies bits 1:0 of byte 0; sample 1 occupies bits 3:2.
    set_selector(&mut selectors, 0, 0b10).expect("set selector 0");
    set_selector(&mut selectors, 1, 0b01).expect("set selector 1");
    assert_eq!(selectors[0], 0b0000_0110);

    let palette = RegionPalette {
        entries: [10, 20, 30, PALETTE_UNUSED],
    };
    let rec = BrickRecord::new(samples, selectors, palette);
    let wire = rec.to_le_bytes();
    assert_eq!(wire.len(), 1_160);
    assert_eq!(wire[1_024 + 127], 0b1100_0000);
    assert_eq!(
        u16::from_le_bytes([wire[1_152], wire[1_153]]),
        10,
        "palette entry 0 little-endian"
    );
    assert_eq!(
        u16::from_le_bytes([wire[1_158], wire[1_159]]),
        PALETTE_UNUSED,
        "palette entry 3 unused sentinel 0xFFFF"
    );

    let decoded = BrickRecord::from_le_bytes(&wire).expect("decode brick record");
    assert_eq!(decoded, rec);

    // Content identity covers record + metadata word: equal samples with different bounds differ.
    let m1 = BrickMeta::from_bound_m(0.001, false).unwrap();
    let m2 = BrickMeta::from_bound_m(0.002, false).unwrap();
    assert_ne!(rec.content_hash(m1), rec.content_hash(m2));
}

#[test]
fn meta_word() {
    // 17.3205 mm -> 17,321 µm (rounded UP) -> read back as 0.017321 m.
    let meta = BrickMeta::from_bound_m(0.017_320_5, false).expect("valid meta");
    assert_eq!(meta.bound_um, 17_321);
    assert_eq!(meta.flags, 0);
    assert!(!meta.palette_overflow());

    let wire = meta.to_le_bytes();
    assert_eq!(wire.len(), 4);
    let parsed = BrickMeta::from_le_bytes(&wire).expect("parse meta");
    assert_eq!(parsed, meta);
    if !frob_core::planted!(frob_scene::planted::CATALOG, "halve-bound") {
        assert_eq!(parsed.bound_m(), 0.017_321);
    }

    // palette_overflow is bit 0 of flags.
    let ov = BrickMeta::from_bound_m(0.005, true).expect("overflow meta");
    assert_eq!(ov.flags, FLAG_PALETTE_OVERFLOW);
    assert!(ov.palette_overflow());
    assert_eq!(BrickMeta::from_le_bytes(&ov.to_le_bytes()).unwrap(), ov);

    // Reserved bits 1..15 non-zero must be refused.
    assert!(matches!(
        BrickMeta::from_le_bytes(&[0x00, 0x01, 0x02, 0x00]),
        Err(BrickError::ReservedFlagsNonZero { flags: 0x0002 })
    ));

    // Bound of 0.070 m (70,000 µm > 65,535 µm) is refused (FROB-REF-303), never clamped to 65,535.
    let err = BrickMeta::from_bound_m(0.070, false).expect_err("70 mm bound must be refused");
    assert_eq!(err.refusal_code(), Some(REFUSAL_RANGED_FIELD_BOUND));
    assert!(matches!(
        err,
        BrickError::BoundOverflow {
            required_um: 70_000,
            max_um: 65_535,
            ..
        }
    ));

    // KA-426 structured bound components: ε_chart + ε_tri + Δq/2.
    let comps = BrickBoundComponents::new(0.000_5, 0.001_0, half_quant_step(0.08)).unwrap();
    let expected_sum = 0.000_5 + 0.001_0 + half_quant_step(0.08);
    assert!((comps.total_m() - expected_sum).abs() < 1e-15);
    assert_eq!(comps.to_meta(false).unwrap().bound_um, 1_502);

    // Exhaustive exact round-trip across every integer micrometre 0..=65,535 (zero +1 um float drift).
    if !frob_core::planted!(frob_scene::planted::CATALOG, "halve-bound") {
        for um in 0..=u16::MAX {
            let m = f64::from(um) / 1_000_000.0;
            let rt = BrickMeta::from_bound_m(m, false)
                .unwrap_or_else(|e| panic!("exact um={um} ({m} m) must round-trip: {e}"));
            assert_eq!(rt.bound_um, um, "exact um={um} drifted to {}", rt.bound_um);
            assert_eq!(rt.bound_m(), m);
        }
    }
}

#[test]
fn linear_field_exact() {
    // φ(x, y, z) = 0.6*x + 0.8*z - 0.03; unit normal (0.6, 0, 0.8).
    let params = FieldParams::DEFAULT_M2; // s=0.02, S=0.16, T=0.08
    let origin = [-0.16, -0.16, -0.16];
    let phi_fn = |p: [f64; 3]| 0.6 * p[0] + 0.8 * p[2] - 0.03;
    let bound_m = half_quant_step(params.truncation_m);

    // Build 3x3x3 coarse bricks around origin so all query points near 0 stay strictly inside [-T, T].
    let mut records = Vec::new();
    let mut metas = Vec::new();
    let mut dir = MapDirectory::new(Slot::FarOutside);
    for cz in 0..3i32 {
        for cy in 0..3i32 {
            for cx in 0..3i32 {
                let (rec, meta) =
                    synthesize_brick(origin, params, [cx, cy, cz], bound_m, phi_fn, |_| 7);
                let slot = records.len() as u32;
                records.push(rec);
                metas.push(meta);
                dir.insert([cx, cy, cz], Slot::Brick(slot));
            }
        }
    }
    let pool = SliceBrickPool::new(&records, &metas).expect("pool");
    let sampler = CpuReferenceSampler::new(origin, params, &dir, &pool).expect("sampler");

    let half = half_quant_step(params.truncation_m);
    let ulp = f64::from_bits(params.truncation_m.to_bits() + 1) - params.truncation_m;
    let allowed = half + 4.0 * ulp;
    let grad_tol = 2.0 * params.quant_step() / params.fine_spacing_m + 1e-12;

    let mut rng = SplitMix64(0x19B0_1000_0000_0002);
    for q_idx in 0..10_000usize {
        // Keep |0.6*x + 0.8*z - 0.03| <= 0.045 < T=0.08 across all 8 cell corners.
        let x = -0.02 + 0.06 * rng.unit_f64();
        let y = -0.04 + 0.08 * rng.unit_f64();
        let z = -0.02 + 0.06 * rng.unit_f64();
        let sample = sampler.sample_f64([x, y, z]).expect("sample linear");
        let exact = phi_fn([x, y, z]);
        let err = (sample.value - exact).abs();
        assert!(
            err <= allowed,
            "query {q_idx} at [{x},{y},{z}]: err={err} > allowed={allowed} (exact={exact}, sample={})",
            sample.value
        );
        assert_eq!(sample.saturated, Saturation::None);
        assert_eq!(sample.region, 7);
        assert!((sample.gradient[0] - 0.6).abs() <= grad_tol);
        assert!(sample.gradient[1].abs() <= grad_tol);
        assert!((sample.gradient[2] - 0.8).abs() <= grad_tol);
    }
}

#[test]
fn face_continuity() {
    // 2x2x2 non-trivial bricks with distinct per-brick bounds and smooth varied field.
    let params = FieldParams::DEFAULT_M2;
    let origin = [0.0, 0.0, 0.0];
    let phi_fn = |p: [f64; 3]| {
        0.04 * (p[0] * 7.3 + 0.2).sin()
            + 0.02 * (p[1] * 11.1 - 0.4).cos()
            + 0.015 * (p[2] * 5.7 + 0.8).sin()
    };
    let reg_fn = |p: [f64; 3]| ((p[0] * 13.0).floor() as i32).rem_euclid(4) as u16 + 1;

    let mut records = Vec::new();
    let mut metas = Vec::new();
    let mut dir = MapDirectory::new(Slot::FarOutside);
    for cz in 0..2i32 {
        for cy in 0..2i32 {
            for cx in 0..2i32 {
                let bound_m = 0.001 + 0.0005 * f64::from(cx + 2 * cy + 4 * cz);
                let (rec, meta) =
                    synthesize_brick(origin, params, [cx, cy, cz], bound_m, phi_fn, reg_fn);
                let slot = records.len() as u32;
                records.push(rec);
                metas.push(meta);
                dir.insert([cx, cy, cz], Slot::Brick(slot));
            }
        }
    }
    let pool = SliceBrickPool::new(&records, &metas).expect("pool");
    let sampler = CpuReferenceSampler::new(origin, params, &dir, &pool).expect("sampler");

    let mut rng = SplitMix64(0x19B0_1000_0000_0003);

    // 1. 7,000 points on shared brick FACES (x=S, y=S, z=S) evaluated from both sides.
    for idx in 0..7_000usize {
        let axis = idx % 3;
        let f_a = rng.range_usize(BRICK_DIM) as u8;
        let f_b = rng.range_usize(BRICK_DIM) as u8;
        let t_a = rng.unit_f64();
        let t_b = rng.unit_f64();

        let (c_lo, fine_lo, frac_lo, c_hi, fine_hi, frac_hi) = match axis {
            0 => (
                [0, 0, 0],
                [7, f_a, f_b],
                [1.0, t_a, t_b],
                [1, 0, 0],
                [0, f_a, f_b],
                [0.0, t_a, t_b],
            ),
            1 => (
                [0, 0, 0],
                [f_a, 7, f_b],
                [t_a, 1.0, t_b],
                [0, 1, 0],
                [f_a, 0, f_b],
                [t_a, 0.0, t_b],
            ),
            _ => (
                [0, 0, 0],
                [f_a, f_b, 7],
                [t_a, t_b, 1.0],
                [0, 0, 1],
                [f_a, f_b, 0],
                [t_a, t_b, 0.0],
            ),
        };
        let s_lo = sampler
            .sample_in_cell_f64(c_lo, fine_lo, frac_lo)
            .expect("face lo");
        let s_hi = sampler
            .sample_in_cell_f64(c_hi, fine_hi, frac_hi)
            .expect("face hi");
        assert_eq!(
            s_lo.value.to_bits(),
            s_hi.value.to_bits(),
            "face mismatch idx={idx} axis={axis}: lo={} hi={}",
            s_lo.value,
            s_hi.value
        );
        assert_eq!(s_lo.bound.to_bits(), s_hi.bound.to_bits());
        assert_eq!(s_lo.region, s_hi.region);
        assert_eq!(s_lo.saturated, s_hi.saturated);
    }

    // 2. 2,000 points on shared brick EDGES (4 adjacent coarse cells).
    for idx in 0..2_000usize {
        let f_z = rng.range_usize(BRICK_DIM) as u8;
        let t_z = rng.unit_f64();
        let mut ref_sample = None;
        for dy in 0..2i32 {
            for dx in 0..2i32 {
                let c = [dx, dy, 0];
                let fine = [
                    if dx == 0 { 7 } else { 0 },
                    if dy == 0 { 7 } else { 0 },
                    f_z,
                ];
                let frac = [
                    if dx == 0 { 1.0 } else { 0.0 },
                    if dy == 0 { 1.0 } else { 0.0 },
                    t_z,
                ];
                let s = sampler.sample_in_cell_f64(c, fine, frac).expect("edge");
                if let Some(r) = ref_sample {
                    let r: frob_scene::brick::FieldSample<f64> = r;
                    assert_eq!(
                        s.value.to_bits(),
                        r.value.to_bits(),
                        "edge mismatch idx={idx} dx={dx} dy={dy}"
                    );
                    assert_eq!(s.region, r.region);
                    assert_eq!(s.bound.to_bits(), r.bound.to_bits());
                } else {
                    ref_sample = Some(s);
                }
            }
        }
    }

    // 3. 1,000 evaluations at the shared central brick CORNER (all 8 adjacent coarse cells).
    for rep in 0..1_000usize {
        let mut ref_sample = None;
        for dz in 0..2i32 {
            for dy in 0..2i32 {
                for dx in 0..2i32 {
                    let c = [dx, dy, dz];
                    let fine = [
                        if dx == 0 { 7 } else { 0 },
                        if dy == 0 { 7 } else { 0 },
                        if dz == 0 { 7 } else { 0 },
                    ];
                    let frac = [
                        if dx == 0 { 1.0 } else { 0.0 },
                        if dy == 0 { 1.0 } else { 0.0 },
                        if dz == 0 { 1.0 } else { 0.0 },
                    ];
                    let s = sampler.sample_in_cell_f64(c, fine, frac).expect("corner");
                    if let Some(r) = ref_sample {
                        let r: frob_scene::brick::FieldSample<f64> = r;
                        assert_eq!(
                            s.value.to_bits(),
                            r.value.to_bits(),
                            "corner mismatch rep={rep} c={c:?}"
                        );
                        assert_eq!(s.region, r.region);
                        assert_eq!(s.bound.to_bits(), r.bound.to_bits());
                    } else {
                        ref_sample = Some(s);
                    }
                }
            }
        }
    }
}

#[test]
fn lipschitz_worst_case() {
    // Sphere of radius 1 mm centred in fine cell (0,0,0) at (0.01, 0.01, 0.01), s = 0.02 m.
    let params = FieldParams::DEFAULT_M2;
    let origin = [0.0, 0.0, 0.0];
    let center = [0.01_f64, 0.01_f64, 0.01_f64];
    let radius = 0.001_f64;

    let sphere_sdf = |p: [f64; 3]| {
        let dx = p[0] - center[0];
        let dy = p[1] - center[1];
        let dz = p[2] - center[2];
        (dx * dx + dy * dy + dz * dz).sqrt() - radius
    };

    let bound_comps =
        BrickBoundComponents::a_priori_fallback(0.0, params.fine_spacing_m, params.truncation_m)
            .expect("a-priori bound");
    let expected_wc = lipschitz_worst_case_m(params.fine_spacing_m);
    assert!(
        (expected_wc * 1_000.0 - 17.320_508).abs() < 1e-4,
        "expected (sqrt(3)/2)*0.02 = 17.3205 mm, got {}",
        expected_wc * 1_000.0
    );

    let (rec, meta) = synthesize_brick(
        origin,
        params,
        [0, 0, 0],
        bound_comps.total_m(),
        sphere_sdf,
        |_| 1,
    );
    let records = [rec];
    let metas = [meta];
    let pool = SliceBrickPool::new(&records, &metas).expect("pool");
    let mut dir = MapDirectory::new(Slot::FarOutside);
    dir.insert([0, 0, 0], Slot::Brick(0));
    let sampler = CpuReferenceSampler::new(origin, params, &dir, &pool).expect("sampler");

    let sample = sampler.sample_f64(center).expect("sample cell centre");
    let true_val = sphere_sdf(center); // -0.001 m
    let err = (sample.value - true_val).abs();

    // Centre error must reproduce (sqrt(3)/2)*0.02 = 17.32 mm +/- 0.01 mm.
    assert!(
        (err - expected_wc).abs() <= 0.000_01,
        "centre error {} mm differed from (sqrt(3)/2)*s = {} mm by more than 0.01 mm",
        err * 1_000.0,
        expected_wc * 1_000.0
    );

    // Must lie strictly inside the recorded per-brick bound (fails under --features halve-bound).
    assert!(
        err <= sample.bound,
        "point-obstacle centre error ({err} m) exceeded recorded brick bound ({} m)",
        sample.bound
    );
}

#[test]
fn sentinel_saturation() {
    let params = FieldParams::DEFAULT_M2;
    let origin = [0.0, 0.0, 0.0];

    let (rec, meta) = synthesize_brick(
        origin,
        params,
        [0, 0, 0],
        0.001,
        |p| p[0] - 0.08, // near 0 inside brick, positive towards x=0.16
        |_| 3,
    );
    let records = [rec];
    let metas = [meta];
    let pool = SliceBrickPool::new(&records, &metas).expect("pool");

    let mut dir = MapDirectory::new(Slot::FarOutside);
    dir.insert([0, 0, 0], Slot::Brick(0));
    dir.insert([-1, 0, 0], Slot::DeepInside);

    let sampler = CpuReferenceSampler::new(origin, params, &dir, &pool).expect("sampler");

    // Query in boundary fine cell i=7 touching FarOutside neighbour at coarse [1,0,0].
    let s_far = sampler
        .sample_f64([0.15, 0.05, 0.05])
        .expect("sample near far-outside neighbour");
    assert_eq!(s_far.saturated, Saturation::FarOutside);

    // Query directly in DeepInside sentinel cell [-1, 0, 0].
    let s_deep = sampler
        .sample_f64([-0.08, 0.05, 0.05])
        .expect("sample deep-inside sentinel");
    assert_eq!(s_deep.saturated, Saturation::DeepInside);
    assert_eq!(s_deep.value, -params.truncation_m);

    // Interior cell strictly inside brick [0,0,0] away from ±(T - bound) is NOT saturated.
    let s_int = sampler
        .sample_f64([0.08, 0.05, 0.05])
        .expect("sample interior");
    assert_eq!(s_int.saturated, Saturation::None);
    assert_eq!(s_int.region, 3);
}

#[test]
fn palette_overflow_flag() {
    let params = FieldParams::DEFAULT_M2;
    let mut dists = [0.01_f64; BRICK_SAMPLES];
    let mut regions = [0u16; BRICK_SAMPLES];
    // Five distinct regions: 100, 200, 300, 400, 500 (500 is the minority fifth region).
    for (idx, r) in regions.iter_mut().enumerate() {
        *r = match idx {
            0..=149 => 100,
            150..=299 => 200,
            300..=399 => 300,
            400..=499 => 400,
            _ => 500,
        };
        dists[idx] = -0.01 + 0.02 * ((idx as f64) / (BRICK_SAMPLES as f64));
    }

    let (rec, overflow) =
        BrickRecord::encode_from_fields(&dists, &regions, params.truncation_m).expect("encode");
    assert!(overflow, "five regions must trigger palette_overflow");

    let meta = BrickMeta::from_bound_m(0.002, overflow).expect("meta");
    assert!(meta.palette_overflow());
    assert_eq!(meta.flags, FLAG_PALETTE_OVERFLOW);

    // Round-trip record and metadata through wire bytes.
    let decoded_rec = BrickRecord::from_le_bytes(&rec.to_le_bytes()).expect("decode rec");
    let decoded_meta = BrickMeta::from_le_bytes(&meta.to_le_bytes()).expect("decode meta");
    assert!(decoded_meta.palette_overflow());

    // Every single one of the 512 decoded samples must return one of the 4 palette entries.
    let pal = decoded_rec.palette.entries;
    assert_eq!(pal, [100, 200, 300, 400]);
    for k in 0..BRICK_DIM {
        for j in 0..BRICK_DIM {
            for i in 0..BRICK_DIM {
                let r = decoded_rec.region_id(i, j, k);
                assert!(
                    pal.contains(&r),
                    "decoded region {r} at ({i},{j},{k}) is not in palette {pal:?}"
                );
                assert_ne!(r, PALETTE_UNUSED);
            }
        }
    }
}

/// Pinned BLAKE3 digest of 10^4 deterministic queries in x-then-y-then-z order
/// on pure D0 SplitMix64-synthesized 2x2x2 bricks (zero libm calls in fixture
/// generation; bit-identical across debug/release and Linux/macOS; fails under
/// `reverse-interp-order`).
const PINNED_EVAL_DIGEST_HEX: &str =
    "fb2279036073c91f37d2b61d42947066c5d1c31885b86a3efcfdae36951a6bdf";

fn compute_eval_order_digest() -> String {
    let params = FieldParams::DEFAULT_M2;
    let origin = [0.0, 0.0, 0.0];

    // Pure D0 SplitMix64-generated asymmetric u16 samples in [10_000..=55_000]
    // (strictly non-saturated, zero libm calls so fixture bits are identical on every OS/ISA).
    let mut fixture_rng = SplitMix64(0x19B0_1000_0000_00F0);
    let mut records = Vec::new();
    let mut metas = Vec::new();
    let mut dir = MapDirectory::new(Slot::FarOutside);
    for cz in 0..2i32 {
        for cy in 0..2i32 {
            for cx in 0..2i32 {
                let mut samples = [0u16; BRICK_SAMPLES];
                let mut regions = [0u16; BRICK_SAMPLES];
                for idx in 0..BRICK_SAMPLES {
                    samples[idx] = 10_000 + (fixture_rng.next_u64() % 45_001) as u16;
                    regions[idx] = 10 + (fixture_rng.next_u64() % 4) as u16;
                }
                let (palette, selectors, overflow) = frob_scene::brick::pack_regions(&regions);
                let rec = BrickRecord::new(samples, selectors, palette);
                let meta = BrickMeta::from_bound_m(0.003, overflow).expect("meta");
                let slot = records.len() as u32;
                records.push(rec);
                metas.push(meta);
                dir.insert([cx, cy, cz], Slot::Brick(slot));
            }
        }
    }
    let pool = SliceBrickPool::new(&records, &metas).expect("pool");
    let sampler = CpuReferenceSampler::new(origin, params, &dir, &pool).expect("sampler");

    let mut rng = SplitMix64(0x19B0_1000_0000_0004);
    let mut buf = Vec::with_capacity(10_000 * 43);
    for _ in 0..10_000usize {
        // Strictly inside [0.0, 0.30] across the 2x2x2 bricks (2*0.16 = 0.32 m).
        let x = 0.005 + 0.29 * rng.unit_f64();
        let y = 0.005 + 0.29 * rng.unit_f64();
        let z = 0.005 + 0.29 * rng.unit_f64();
        let s = sampler.sample_f64([x, y, z]).expect("eval query");
        buf.extend_from_slice(&s.value.to_bits().to_le_bytes());
        buf.extend_from_slice(&s.bound.to_bits().to_le_bytes());
        buf.extend_from_slice(&s.region.to_le_bytes());
        let sat_byte = match s.saturated {
            Saturation::None => 0u8,
            Saturation::FarOutside => 1u8,
            Saturation::DeepInside => 2u8,
        };
        buf.push(sat_byte);
        for g in s.gradient {
            buf.extend_from_slice(&g.to_bits().to_le_bytes());
        }
    }
    hash_blob(&buf).to_hex()
}

#[test]
fn eval_order_stability() {
    let d1 = compute_eval_order_digest();
    let d2 = compute_eval_order_digest();
    assert_eq!(d1, d2, "repeated evaluations must be bit-identical");

    if std::env::var("FROB_PRINT_EVAL_DIGEST").as_deref() == Ok("1") {
        #[allow(clippy::print_stdout)] // opt-in digest dump for eval-order pinning
        {
            println!("EVAL_ORDER_DIGEST={d1}");
        }
    }

    assert_eq!(
        d1, PINNED_EVAL_DIGEST_HEX,
        "10^4 query digest differed from pinned x-then-y-then-z digest (observed={d1})"
    );
}

#[test]
fn metamorphic_coarse_cell_translation_and_f32_reference() {
    let params = FieldParams::DEFAULT_M2;
    let origin_a = [0.0, 0.0, 0.0];
    let shift_cells = [17i32, -9i32, 23i32];
    let shift_m = [
        f64::from(shift_cells[0]) * params.coarse_spacing_m,
        f64::from(shift_cells[1]) * params.coarse_spacing_m,
        f64::from(shift_cells[2]) * params.coarse_spacing_m,
    ];
    let origin_b = [
        origin_a[0] - shift_m[0],
        origin_a[1] - shift_m[1],
        origin_a[2] - shift_m[2],
    ];

    let phi_fn = |p: [f64; 3]| {
        0.025 * (p[0] * 11.0).sin() + 0.02 * (p[1] * 9.0).cos() + 0.015 * (p[2] * 7.0).sin()
    };

    let mut recs_a = Vec::new();
    let mut metas_a = Vec::new();
    let mut dir_a = MapDirectory::new(Slot::FarOutside);
    let mut dir_b = MapDirectory::new(Slot::FarOutside);

    for cz in 0..2i32 {
        for cy in 0..2i32 {
            for cx in 0..2i32 {
                let (rec, meta) =
                    synthesize_brick(origin_a, params, [cx, cy, cz], 0.002, phi_fn, |_| 42);
                let slot = recs_a.len() as u32;
                recs_a.push(rec);
                metas_a.push(meta);
                dir_a.insert([cx, cy, cz], Slot::Brick(slot));
                // Permuted slot coordinates under integer coarse-cell translation.
                dir_b.insert(
                    [
                        cx + shift_cells[0],
                        cy + shift_cells[1],
                        cz + shift_cells[2],
                    ],
                    Slot::Brick(slot),
                );
            }
        }
    }
    let pool_a = SliceBrickPool::new(&recs_a, &metas_a).expect("pool_a");
    let samp_a = CpuReferenceSampler::new(origin_a, params, &dir_a, &pool_a).expect("samp_a");
    let samp_b = CpuReferenceSampler::new(origin_b, params, &dir_b, &pool_a).expect("samp_b");

    let mut rng = SplitMix64(0x19B0_1000_0000_0005);
    for idx in 0..1_000usize {
        let p = [
            0.01 + 0.28 * rng.unit_f64(),
            0.01 + 0.28 * rng.unit_f64(),
            0.01 + 0.28 * rng.unit_f64(),
        ];
        let a = samp_a.sample_f64(p).expect("sample a");
        let b = samp_b.sample_f64(p).expect("sample b");
        // Translating origin by -shift_cells*S and brick coordinates by +shift_cells leaves
        // world queries identical up to float coordinate subtraction; verify exact cell-level
        // bit-identity and tight world-level agreement.
        assert!(
            (a.value - b.value).abs() <= 1e-12,
            "translation world drift idx={idx}: a={} b={}",
            a.value,
            b.value
        );
        assert_eq!(a.region, b.region);
        assert_eq!(a.saturated, b.saturated);

        // Exact cell-index bit identity under permuted brick coordinates.
        let fx = (idx % 8) as u8;
        let fy = ((idx / 8) % 8) as u8;
        let fz = ((idx / 64) % 8) as u8;
        let frac = [rng.unit_f64(), rng.unit_f64(), rng.unit_f64()];
        let ca = samp_a
            .sample_in_cell_f64([0, 0, 0], [fx, fy, fz], frac)
            .expect("cell a");
        let cb = samp_b
            .sample_in_cell_f64(shift_cells, [fx, fy, fz], frac)
            .expect("cell b");
        assert_eq!(ca.value.to_bits(), cb.value.to_bits());
        assert_eq!(ca.bound.to_bits(), cb.bound.to_bits());
        assert_eq!(ca.region, cb.region);
        assert_eq!(ca.saturated, cb.saturated);

        // f32 CPU reference agrees with host f64 within f32 precision.
        let f32_s = samp_a
            .sample_f32([p[0] as f32, p[1] as f32, p[2] as f32])
            .expect("sample f32");
        assert!(
            (f64::from(f32_s.value) - a.value).abs() < 1e-5,
            "f32 ref mismatch idx={idx}: f32={} f64={}",
            f32_s.value,
            a.value
        );
    }
}

#[test]
fn saturation_sign_when_bound_exceeds_truncation_and_f32_narrowing_guards() {
    // Regression test: when a brick's conservative error bound exceeds truncation_m
    // (threshold = T - bound < 0), negative signed distances must classify as
    // Saturation::DeepInside (never inverted to Saturation::FarOutside).
    let params = FieldParams {
        fine_spacing_m: 0.01,
        coarse_spacing_m: 0.08,
        truncation_m: 0.02,
    };
    let origin = [0.0, 0.0, 0.0];
    let bound_m = 0.03; // legal (30,000 um <= 65,535 um), larger than T = 0.02 m

    let (rec_neg, meta_neg) =
        synthesize_brick(origin, params, [0, 0, 0], bound_m, |_| -0.005, |_| 1);
    let (rec_pos, meta_pos) =
        synthesize_brick(origin, params, [1, 0, 0], bound_m, |_| 0.005, |_| 2);
    let recs = [rec_neg, rec_pos];
    let metas = [meta_neg, meta_pos];
    let pool = SliceBrickPool::new(&recs, &metas).expect("pool");
    let mut dir = MapDirectory::new(Slot::FarOutside);
    dir.insert([0, 0, 0], Slot::Brick(0));
    dir.insert([1, 0, 0], Slot::Brick(1));
    let sampler = CpuReferenceSampler::new(origin, params, &dir, &pool).expect("sampler");

    let s_neg_f64 = sampler.sample_f64([0.025, 0.025, 0.025]).expect("neg f64");
    assert!(s_neg_f64.value < 0.0);
    assert_eq!(s_neg_f64.saturated, Saturation::DeepInside);

    let s_neg_f32 = sampler.sample_f32([0.025, 0.025, 0.025]).expect("neg f32");
    assert!(s_neg_f32.value < 0.0);
    assert_eq!(s_neg_f32.saturated, Saturation::DeepInside);

    let s_pos_f64 = sampler.sample_f64([0.105, 0.025, 0.025]).expect("pos f64");
    assert!(s_pos_f64.value > 0.0);
    assert_eq!(s_pos_f64.saturated, Saturation::FarOutside);

    let s_pos_f32 = sampler.sample_f32([0.105, 0.025, 0.025]).expect("pos f32");
    assert!(s_pos_f32.value > 0.0);
    assert_eq!(s_pos_f32.saturated, Saturation::FarOutside);

    // f64 coordinate subtraction overflow must be refused cleanly, not produce NaN.
    let overflow_sampler = CpuReferenceSampler::new([-1.0e308, 0.0, 0.0], params, &dir, &pool)
        .expect("overflow origin");
    assert!(matches!(
        overflow_sampler.sample_f64([1.0e308, 0.0, 0.0]),
        Err(BrickError::InvalidCellCoord { .. })
    ));

    // f64 -> f32 narrowing underflow (0.0) and subnormal collapse on fine_spacing_m,
    // plus overflow on origin, must all be refused cleanly.
    for tiny_fine in [1.0e-50, 1.0e-45] {
        let tiny_params = FieldParams {
            fine_spacing_m: tiny_fine,
            coarse_spacing_m: 8.0 * tiny_fine,
            truncation_m: 10.0 * tiny_fine,
        };
        let tiny_sampler =
            CpuReferenceSampler::new(origin, tiny_params, &dir, &pool).expect("tiny f64");
        assert!(matches!(
            tiny_sampler.sample_f32([0.0, 0.0, 0.0]),
            Err(BrickError::InvalidParams { .. })
        ));
    }

    let huge_origin_sampler =
        CpuReferenceSampler::new([1.0e40, 0.0, 0.0], params, &dir, &pool).expect("huge origin");
    assert!(matches!(
        huge_origin_sampler.sample_f32([0.0, 0.0, 0.0]),
        Err(BrickError::NonFiniteInput { .. })
    ));
}

#[test]
fn extreme_field_params_and_subnormal_trilinear_weights_are_handled_safely() {
    // 2*T overflow and subnormal quant_step underflow must be refused cleanly.
    assert!(matches!(
        FieldParams::new(0.02, f64::MAX),
        Err(BrickError::InvalidParams { .. })
    ));
    assert!(matches!(
        FieldParams::new(0.02, f64::from_bits(1)),
        Err(BrickError::InvalidParams { .. })
    ));
    assert!(matches!(
        encode(0.0, f64::MAX),
        Err(BrickError::InvalidParams { .. })
    ));
    assert!(matches!(
        encode(0.0, f64::from_bits(1)),
        Err(BrickError::InvalidParams { .. })
    ));

    // Overflowing expected_coarse = 8 * fine_spacing_m must never silently pass validate().
    let overflowing_coarse = FieldParams {
        fine_spacing_m: f64::MAX / 4.0,
        coarse_spacing_m: f64::MAX,
        truncation_m: 1.0,
    };
    assert!(matches!(
        overflowing_coarse.validate(),
        Err(BrickError::InvalidParams { .. })
    ));

    // f32 truncation > f32::MAX / 2 overflows 2 * t_f32 -> sample_f32 must refuse cleanly.
    let params_huge_t = FieldParams::new(1.0, f64::from(f32::MAX) * 0.75).expect("valid in f64");
    let dir_empty = MapDirectory::new(Slot::FarOutside);
    let pool_empty = SliceBrickPool::new(&[], &[]).expect("empty pool");
    let sampler_huge_t =
        CpuReferenceSampler::new([0.0, 0.0, 0.0], params_huge_t, &dir_empty, &pool_empty)
            .expect("sampler");
    assert!(matches!(
        sampler_huge_t.sample_f32([0.0, 0.0, 0.0]),
        Err(BrickError::InvalidParams { .. })
    ));

    // Tiny positive fractional coordinates (tx = ty = tz = 1e-110 in f64) have (tx*ty)*tz == 0.0
    // due to floating-point underflow, yet corner (1,1,1) still lies strictly inside the cell and
    // must contribute both its error bound and its saturation sentinel.
    let unit_params = FieldParams::new(1.0, 2.0).expect("unit params");
    let origin = [0.0, 0.0, 0.0];
    let (rec_small, meta_small) =
        synthesize_brick(origin, unit_params, [0, 0, 0], 0.001, |_| 0.0, |_| 1);
    let (rec_large, meta_large) =
        synthesize_brick(origin, unit_params, [1, 1, 1], 0.05, |_| 0.0, |_| 2);
    let recs = [rec_small, rec_large];
    let metas = [meta_small, meta_large];
    let pool = SliceBrickPool::new(&recs, &metas).expect("pool");

    let mut dir_bound = MapDirectory::new(Slot::FarOutside);
    for cz in 0..=1 {
        for cy in 0..=1 {
            for cx in 0..=1 {
                let slot = if (cx, cy, cz) == (1, 1, 1) {
                    Slot::Brick(1)
                } else {
                    Slot::Brick(0)
                };
                dir_bound.insert([cx, cy, cz], slot);
            }
        }
    }
    let sampler_bound =
        CpuReferenceSampler::new(origin, unit_params, &dir_bound, &pool).expect("sampler_bound");
    let s_bound = sampler_bound
        .sample_in_cell_f64([0, 0, 0], [7, 7, 7], [1.0e-110, 1.0e-110, 1.0e-110])
        .expect("tiny fractional bound sample");
    assert!(
        s_bound.bound >= 0.05 - 1e-6,
        "corner (1,1,1) bound 0.05 m must not be dropped when (tx*ty)*tz underflows f64, got {}",
        s_bound.bound
    );

    // Same cell with corner (1,1,1) as FarOutside sentinel must propagate Saturation::FarOutside.
    let mut dir_sent = MapDirectory::new(Slot::FarOutside);
    for cz in 0..=1 {
        for cy in 0..=1 {
            for cx in 0..=1 {
                if (cx, cy, cz) != (1, 1, 1) {
                    dir_sent.insert([cx, cy, cz], Slot::Brick(0));
                }
            }
        }
    }
    let sampler_sent =
        CpuReferenceSampler::new(origin, unit_params, &dir_sent, &pool).expect("sampler_sent");
    let s_sent = sampler_sent
        .sample_in_cell_f64([0, 0, 0], [7, 7, 7], [1.0e-110, 1.0e-110, 1.0e-110])
        .expect("tiny fractional sentinel sample");
    assert_eq!(
        s_sent.saturated,
        Saturation::FarOutside,
        "corner (1,1,1) FarOutside sentinel must not be dropped when (tx*ty)*tz underflows f64"
    );
}
