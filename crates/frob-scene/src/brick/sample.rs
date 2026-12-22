//! `BrickDirectory` trait and deterministic fixed-order manual trilinear CPU
//! reference sampler (bead `N19b-01`, §19.4, ADR-HAB-01, OPEN-HAB-2).
//!
//! Zero per-call heap allocation, zero `unsafe`, zero FMA contraction:
//! every interpolation step uses `lerp(a, b, t) = (1 - t) * a + t * b` in
//! strictly fixed order (`x`, then `y`, then `z`), guaranteeing exact `a` at
//! `t = 0` and exact `b` at `t = 1` for bit-identical continuity across brick
//! faces, edges, and corners.

use crate::brick::bound::BrickMeta;
use crate::brick::codec::{BRICK_DIM, BrickError, BrickRecord, FieldParams, decode, decode_f32};
use crate::brick::palette::PALETTE_UNUSED;

/// Directory entry for one coarse lattice cell (`N19b-01` §3, implemented by `BD-164`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Index into the parallel brick-record and metadata-word pool.
    Brick(u32),
    /// Every sample behaves as `+T` (far outside solids).
    FarOutside,
    /// Every sample behaves as `-T` (deep inside solids).
    DeepInside,
}

/// Mapping from integer coarse cell coordinate `[cx, cy, cz]` to its [`Slot`] (`N19b-01` §3).
pub trait BrickDirectory {
    fn slot(&self, coarse: [i32; 3]) -> Slot;
}

/// Read-only access to the parallel brick-record and metadata-word tables.
pub trait BrickPool {
    fn get(&self, slot: u32) -> Option<(&BrickRecord, BrickMeta)>;
}

/// Parallel slice-backed brick pool (`records[slot]` paired with `metas[slot]`).
#[derive(Debug, Clone, Copy)]
pub struct SliceBrickPool<'a> {
    pub records: &'a [BrickRecord],
    pub metas: &'a [BrickMeta],
}

impl<'a> SliceBrickPool<'a> {
    pub fn new(records: &'a [BrickRecord], metas: &'a [BrickMeta]) -> Result<Self, BrickError> {
        if records.len() != metas.len() {
            return Err(BrickError::InvalidParams {
                detail: "records and metas tables must have equal length",
            });
        }
        Ok(Self { records, metas })
    }
}

impl BrickPool for SliceBrickPool<'_> {
    #[inline]
    fn get(&self, slot: u32) -> Option<(&BrickRecord, BrickMeta)> {
        let idx = slot as usize;
        let rec = self.records.get(idx)?;
        let meta = *self.metas.get(idx)?;
        Some((rec, meta))
    }
}

/// Typed saturation status on a sampled signed distance (`N19b-01` §4 step 5).
///
/// Consumers must treat any non-`None` saturation as "at least `T` away" or
/// "at least `T` deep", never as a bare distance `±T`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Saturation {
    None,
    FarOutside,
    DeepInside,
}

/// Result of one CPU reference field query (`N19b-01` §4 step 5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldSample<F = f64> {
    /// Trilinearly interpolated signed distance (metres).
    pub value: F,
    /// Saturation status (`FarOutside`/`DeepInside` when `|value| >= T - bound`
    /// or any contributing corner came from a sentinel slot).
    pub saturated: Saturation,
    /// Conservative error bound applicable to this query (metres).
    pub bound: F,
    /// Palette region identifier at the nearest sample node (`0xFFFF` if sentinel).
    pub region: u16,
    /// Analytic gradient of the trilinear interpolant (`dφ/dx, dφ/dy, dφ/dz`).
    pub gradient: [F; 3],
}

/// Fixed-order IEEE basic-op linear interpolation without fused multiply-add (`ADR-HAB-01`).
///
/// Guarantees exact `a` at `t = 0` and exact `b` at `t = 1`.
#[inline]
fn lerp_f64(a: f64, b: f64, t: f64) -> f64 {
    let one_minus_t = 1.0 - t;
    let lhs = one_minus_t * a;
    let rhs = t * b;
    lhs + rhs
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    let one_minus_t = 1.0_f32 - t;
    let lhs = one_minus_t * a;
    let rhs = t * b;
    lhs + rhs
}

#[derive(Debug, Clone, Copy)]
struct CornerRead {
    value: f64,
    bound: f64,
    region: u16,
    sentinel: Saturation,
}

#[derive(Debug, Clone, Copy)]
struct CornerReadF32 {
    value: f32,
    bound: f32,
    region: u16,
    sentinel: Saturation,
}

/// Host CPU reference sampler over a [`BrickDirectory`] and [`BrickPool`].
#[derive(Debug, Clone, Copy)]
pub struct CpuReferenceSampler<'a, D: BrickDirectory, P: BrickPool> {
    pub origin: [f64; 3],
    pub params: FieldParams,
    pub directory: &'a D,
    pub pool: &'a P,
}

impl<'a, D: BrickDirectory, P: BrickPool> CpuReferenceSampler<'a, D, P> {
    pub fn new(
        origin: [f64; 3],
        params: FieldParams,
        directory: &'a D,
        pool: &'a P,
    ) -> Result<Self, BrickError> {
        for &c in &origin {
            if !c.is_finite() {
                return Err(BrickError::NonFiniteInput {
                    context: "sampler origin",
                    value: c,
                });
            }
        }
        params.validate()?;
        Ok(Self {
            origin,
            params,
            directory,
            pool,
        })
    }

    /// Sample the field at world coordinate `x` in host `f64` (`N19b-01` §4).
    ///
    /// Bit-identical across debug/release and across Linux/macOS (`D1`).
    /// Zero heap allocation.
    pub fn sample_f64(&self, x: [f64; 3]) -> Result<FieldSample<f64>, BrickError> {
        self.params.validate()?;
        for &coord in &self.origin {
            if !coord.is_finite() {
                return Err(BrickError::NonFiniteInput {
                    context: "sampler origin",
                    value: coord,
                });
            }
        }
        for &coord in &x {
            if !coord.is_finite() {
                return Err(BrickError::NonFiniteInput {
                    context: "sample_f64 world coordinate",
                    value: coord,
                });
            }
        }
        let s_coarse = self.params.coarse_spacing_m;
        let s_fine = self.params.fine_spacing_m;

        let mut coarse = [0i32; 3];
        let mut fine = [0u8; 3];
        let mut frac = [0.0f64; 3];

        for axis in 0..3 {
            let rel = x[axis] - self.origin[axis];
            let c_f = (rel / s_coarse).floor();
            if !c_f.is_finite() || c_f < f64::from(i32::MIN) || c_f > f64::from(i32::MAX) {
                return Err(BrickError::InvalidCellCoord {
                    detail: "coarse cell coordinate overflows i32",
                });
            }
            let c = c_f as i32;
            let u = (rel - f64::from(c) * s_coarse) / s_fine;
            if !u.is_finite() {
                return Err(BrickError::InvalidCellCoord {
                    detail: "fine cell coordinate overflowed f64",
                });
            }
            // Guard against float edge rounding at upper boundary u == 8.0.
            let i_raw = u.floor();
            if i_raw >= (BRICK_DIM as f64) {
                coarse[axis] = c.checked_add(1).ok_or(BrickError::InvalidCellCoord {
                    detail: "coarse cell overflow at upper face",
                })?;
                fine[axis] = 0;
                frac[axis] = 0.0;
            } else if i_raw < 0.0 {
                coarse[axis] = c;
                fine[axis] = 0;
                frac[axis] = 0.0;
            } else {
                let i = i_raw as u8;
                coarse[axis] = c;
                fine[axis] = i;
                frac[axis] = (u - f64::from(i)).clamp(0.0, 1.0);
            }
        }

        self.sample_in_cell_f64(coarse, fine, frac)
    }

    /// Sample inside explicit cell `(coarse, fine, frac)` with `fine[a] ∈ 0..=7`
    /// and `frac[a] ∈ [0.0, 1.0]` (allowing exact `frac = 1.0` on upper faces
    /// for direct two-sided face/edge/corner continuity checks).
    pub fn sample_in_cell_f64(
        &self,
        coarse: [i32; 3],
        fine: [u8; 3],
        frac: [f64; 3],
    ) -> Result<FieldSample<f64>, BrickError> {
        self.params.validate()?;
        for axis in 0..3 {
            if usize::from(fine[axis]) >= BRICK_DIM {
                return Err(BrickError::InvalidCellCoord {
                    detail: "fine coordinate must lie in 0..=7",
                });
            }
            if !frac[axis].is_finite() || frac[axis] < 0.0 || frac[axis] > 1.0 {
                return Err(BrickError::InvalidCellCoord {
                    detail: "fractional coordinate must lie in [0.0, 1.0]",
                });
            }
        }

        // Fetch all 8 corners (a, b, c) ∈ {0, 1}^3.
        let mut corners = [CornerRead {
            value: 0.0,
            bound: 0.0,
            region: PALETTE_UNUSED,
            sentinel: Saturation::None,
        }; 8];

        for dz in 0..2usize {
            for dy in 0..2usize {
                for dx in 0..2usize {
                    let c_idx = dx + 2 * dy + 4 * dz;
                    corners[c_idx] = self.fetch_corner_f64(
                        coarse,
                        [
                            usize::from(fine[0]) + dx,
                            usize::from(fine[1]) + dy,
                            usize::from(fine[2]) + dz,
                        ],
                    )?;
                }
            }
        }

        let tx = frac[0];
        let ty = frac[1];
        let tz = frac[2];

        let v000 = corners[0].value;
        let v100 = corners[1].value;
        let v010 = corners[2].value;
        let v110 = corners[3].value;
        let v001 = corners[4].value;
        let v101 = corners[5].value;
        let v011 = corners[6].value;
        let v111 = corners[7].value;

        // Fixed interpolation order: x then y then z (ADR-HAB-01).
        // Under dev-only planted defect `reverse-interp-order`,
        // interpolate z then y then x so `eval_order_stability` catches it.
        let (value, gradient) =
            if frob_core::planted!(crate::planted::CATALOG, "reverse-interp-order") {
                let cz00 = lerp_f64(v000, v001, tz);
                let cz10 = lerp_f64(v100, v101, tz);
                let cz01 = lerp_f64(v010, v011, tz);
                let cz11 = lerp_f64(v110, v111, tz);

                let cy0 = lerp_f64(cz00, cz01, ty);
                let cy1 = lerp_f64(cz10, cz11, ty);

                let val = lerp_f64(cy0, cy1, tx);

                let s = self.params.fine_spacing_m;
                let gx = (cy1 - cy0) / s;
                let gy = lerp_f64(cz01 - cz00, cz11 - cz10, tx) / s;
                let dz0 = lerp_f64(v001 - v000, v011 - v010, ty);
                let dz1 = lerp_f64(v101 - v100, v111 - v110, ty);
                let gz = lerp_f64(dz0, dz1, tx) / s;
                (val, [gx, gy, gz])
            } else {
                let c00 = lerp_f64(v000, v100, tx);
                let c10 = lerp_f64(v010, v110, tx);
                let c01 = lerp_f64(v001, v101, tx);
                let c11 = lerp_f64(v011, v111, tx);

                let c0 = lerp_f64(c00, c10, ty);
                let c1 = lerp_f64(c01, c11, ty);

                let val = lerp_f64(c0, c1, tz);

                let s = self.params.fine_spacing_m;
                let dx00 = v100 - v000;
                let dx10 = v110 - v010;
                let dx01 = v101 - v001;
                let dx11 = v111 - v011;
                let dx0 = lerp_f64(dx00, dx10, ty);
                let dx1 = lerp_f64(dx01, dx11, ty);
                let gx = lerp_f64(dx0, dx1, tz) / s;

                let dy0 = c10 - c00;
                let dy1 = c11 - c01;
                let gy = lerp_f64(dy0, dy1, tz) / s;

                let gz = (c1 - c0) / s;
                (val, [gx, gy, gz])
            };

        // Bound & sentinel aggregation over corners with non-zero trilinear weight
        // (equals all 8 corners strictly inside a cell, and stays continuous on faces).
        let mut bound = 0.0_f64;
        let mut any_far_outside = false;
        let mut any_deep_inside = false;

        for dz in 0..2usize {
            let wz = if dz == 0 { 1.0 - tz } else { tz };
            for dy in 0..2usize {
                let wy = if dy == 0 { 1.0 - ty } else { ty };
                for dx in 0..2usize {
                    let wx = if dx == 0 { 1.0 - tx } else { tx };
                    if wx > 0.0 && wy > 0.0 && wz > 0.0 {
                        let c = corners[dx + 2 * dy + 4 * dz];
                        if c.bound > bound {
                            bound = c.bound;
                        }
                        match c.sentinel {
                            Saturation::FarOutside => any_far_outside = true,
                            Saturation::DeepInside => any_deep_inside = true,
                            Saturation::None => {}
                        }
                    }
                }
            }
        }

        // Nearest-sample region selection (`t < 0.5 -> 0`, `t >= 0.5 -> 1`).
        let nx = usize::from(tx >= 0.5);
        let ny = usize::from(ty >= 0.5);
        let nz = usize::from(tz >= 0.5);
        let region = corners[nx + 2 * ny + 4 * nz].region;

        let threshold = self.params.truncation_m - bound;
        let saturated = if any_far_outside || any_deep_inside {
            if any_far_outside && !any_deep_inside {
                Saturation::FarOutside
            } else if any_deep_inside && !any_far_outside {
                Saturation::DeepInside
            } else if value >= 0.0 {
                Saturation::FarOutside
            } else {
                Saturation::DeepInside
            }
        } else if value.abs() >= threshold {
            if value >= 0.0 {
                Saturation::FarOutside
            } else {
                Saturation::DeepInside
            }
        } else {
            Saturation::None
        };

        Ok(FieldSample {
            value,
            saturated,
            bound,
            region,
            gradient,
        })
    }

    /// `f32` reference sampler for verifying the GPU `K-np-sdf` kernel (`N19b-01` §6).
    pub fn sample_f32(&self, x: [f32; 3]) -> Result<FieldSample<f32>, BrickError> {
        self.params.validate()?;
        for &coord in &x {
            if !coord.is_finite() {
                return Err(BrickError::NonFiniteInput {
                    context: "sample_f32 world coordinate",
                    value: f64::from(coord),
                });
            }
        }
        let s_coarse = self.params.coarse_spacing_m as f32;
        let s_fine = self.params.fine_spacing_m as f32;
        let t_f32 = self.params.truncation_m as f32;
        if !s_coarse.is_normal()
            || s_coarse <= 0.0
            || !s_fine.is_normal()
            || s_fine <= 0.0
            || !t_f32.is_normal()
            || t_f32 <= 0.0
            || !(2.0_f32 * t_f32).is_finite()
        {
            return Err(BrickError::InvalidParams {
                detail: "field parameters do not remain normal and positive in f32",
            });
        }
        let mut origin_f32 = [0.0f32; 3];
        for axis in 0..3 {
            let o = self.origin[axis] as f32;
            if !o.is_finite() {
                return Err(BrickError::NonFiniteInput {
                    context: "sample_f32 sampler origin",
                    value: self.origin[axis],
                });
            }
            origin_f32[axis] = o;
        }

        let mut coarse = [0i32; 3];
        let mut fine = [0u8; 3];
        let mut frac = [0.0f32; 3];

        for axis in 0..3 {
            let rel = x[axis] - origin_f32[axis];
            let c_f = (rel / s_coarse).floor();
            if !c_f.is_finite()
                || f64::from(c_f) < f64::from(i32::MIN)
                || f64::from(c_f) > f64::from(i32::MAX)
            {
                return Err(BrickError::InvalidCellCoord {
                    detail: "coarse cell coordinate overflows i32",
                });
            }
            let c = c_f as i32;
            let u = (rel - (c as f32) * s_coarse) / s_fine;
            if !u.is_finite() {
                return Err(BrickError::InvalidCellCoord {
                    detail: "fine cell coordinate overflowed f32",
                });
            }
            let i_raw = u.floor();
            if i_raw >= (BRICK_DIM as f32) {
                coarse[axis] = c.checked_add(1).ok_or(BrickError::InvalidCellCoord {
                    detail: "coarse cell overflow at upper face",
                })?;
                fine[axis] = 0;
                frac[axis] = 0.0;
            } else if i_raw < 0.0 {
                coarse[axis] = c;
                fine[axis] = 0;
                frac[axis] = 0.0;
            } else {
                let i = i_raw as u8;
                coarse[axis] = c;
                fine[axis] = i;
                frac[axis] = (u - f32::from(i)).clamp(0.0, 1.0);
            }
        }

        let mut corners = [CornerReadF32 {
            value: 0.0,
            bound: 0.0,
            region: PALETTE_UNUSED,
            sentinel: Saturation::None,
        }; 8];

        for dz in 0..2usize {
            for dy in 0..2usize {
                for dx in 0..2usize {
                    let c_idx = dx + 2 * dy + 4 * dz;
                    corners[c_idx] = self.fetch_corner_f32(
                        coarse,
                        [
                            usize::from(fine[0]) + dx,
                            usize::from(fine[1]) + dy,
                            usize::from(fine[2]) + dz,
                        ],
                    )?;
                }
            }
        }

        let tx = frac[0];
        let ty = frac[1];
        let tz = frac[2];

        let c00 = lerp_f32(corners[0].value, corners[1].value, tx);
        let c10 = lerp_f32(corners[2].value, corners[3].value, tx);
        let c01 = lerp_f32(corners[4].value, corners[5].value, tx);
        let c11 = lerp_f32(corners[6].value, corners[7].value, tx);
        let c0 = lerp_f32(c00, c10, ty);
        let c1 = lerp_f32(c01, c11, ty);
        let value = lerp_f32(c0, c1, tz);

        let dx0 = lerp_f32(
            corners[1].value - corners[0].value,
            corners[3].value - corners[2].value,
            ty,
        );
        let dx1 = lerp_f32(
            corners[5].value - corners[4].value,
            corners[7].value - corners[6].value,
            ty,
        );
        let gx = lerp_f32(dx0, dx1, tz) / s_fine;
        let gy = lerp_f32(c10 - c00, c11 - c01, tz) / s_fine;
        let gz = (c1 - c0) / s_fine;

        let mut bound = 0.0_f32;
        let mut any_far_outside = false;
        let mut any_deep_inside = false;
        for dz in 0..2usize {
            let wz = if dz == 0 { 1.0 - tz } else { tz };
            for dy in 0..2usize {
                let wy = if dy == 0 { 1.0 - ty } else { ty };
                for dx in 0..2usize {
                    let wx = if dx == 0 { 1.0 - tx } else { tx };
                    if wx > 0.0 && wy > 0.0 && wz > 0.0 {
                        let c = corners[dx + 2 * dy + 4 * dz];
                        if c.bound > bound {
                            bound = c.bound;
                        }
                        match c.sentinel {
                            Saturation::FarOutside => any_far_outside = true,
                            Saturation::DeepInside => any_deep_inside = true,
                            Saturation::None => {}
                        }
                    }
                }
            }
        }

        let nx = usize::from(tx >= 0.5);
        let ny = usize::from(ty >= 0.5);
        let nz = usize::from(tz >= 0.5);
        let region = corners[nx + 2 * ny + 4 * nz].region;

        let threshold = t_f32 - bound;
        let saturated = if any_far_outside || any_deep_inside {
            if any_far_outside && !any_deep_inside {
                Saturation::FarOutside
            } else if any_deep_inside && !any_far_outside {
                Saturation::DeepInside
            } else if value >= 0.0 {
                Saturation::FarOutside
            } else {
                Saturation::DeepInside
            }
        } else if value.abs() >= threshold {
            if value >= 0.0 {
                Saturation::FarOutside
            } else {
                Saturation::DeepInside
            }
        } else {
            Saturation::None
        };

        Ok(FieldSample {
            value,
            saturated,
            bound,
            region,
            gradient: [gx, gy, gz],
        })
    }

    fn resolve_corner_coords(
        coarse: [i32; 3],
        fine: [usize; 3],
    ) -> Result<([i32; 3], [usize; 3]), BrickError> {
        let mut out_c = coarse;
        let mut out_f = fine;
        for axis in 0..3 {
            if out_f[axis] >= BRICK_DIM {
                if frob_core::planted!(crate::planted::CATALOG, "ignore-neighbour-brick") {
                    out_f[axis] = BRICK_DIM - 1;
                } else {
                    out_c[axis] =
                        out_c[axis]
                            .checked_add(1)
                            .ok_or(BrickError::InvalidCellCoord {
                                detail: "neighbour coarse cell overflow",
                            })?;
                    out_f[axis] -= BRICK_DIM;
                }
            }
        }
        Ok((out_c, out_f))
    }

    fn fetch_corner_f64(
        &self,
        coarse: [i32; 3],
        fine: [usize; 3],
    ) -> Result<CornerRead, BrickError> {
        let (c, f) = Self::resolve_corner_coords(coarse, fine)?;
        match self.directory.slot(c) {
            Slot::Brick(slot) => {
                let (rec, meta) = self
                    .pool
                    .get(slot)
                    .ok_or(BrickError::MissingBrickSlot { slot })?;
                let q = rec.sample_u16(f[0], f[1], f[2]);
                let region = rec.region_id(f[0], f[1], f[2]);
                Ok(CornerRead {
                    value: decode(q, self.params.truncation_m),
                    bound: meta.bound_m(),
                    region,
                    sentinel: Saturation::None,
                })
            }
            Slot::FarOutside => Ok(CornerRead {
                value: self.params.truncation_m,
                bound: 0.0,
                region: PALETTE_UNUSED,
                sentinel: Saturation::FarOutside,
            }),
            Slot::DeepInside => Ok(CornerRead {
                value: -self.params.truncation_m,
                bound: 0.0,
                region: PALETTE_UNUSED,
                sentinel: Saturation::DeepInside,
            }),
        }
    }

    fn fetch_corner_f32(
        &self,
        coarse: [i32; 3],
        fine: [usize; 3],
    ) -> Result<CornerReadF32, BrickError> {
        let (c, f) = Self::resolve_corner_coords(coarse, fine)?;
        let t_f32 = self.params.truncation_m as f32;
        match self.directory.slot(c) {
            Slot::Brick(slot) => {
                let (rec, meta) = self
                    .pool
                    .get(slot)
                    .ok_or(BrickError::MissingBrickSlot { slot })?;
                let q = rec.sample_u16(f[0], f[1], f[2]);
                let region = rec.region_id(f[0], f[1], f[2]);
                Ok(CornerReadF32 {
                    value: decode_f32(q, t_f32),
                    bound: meta.bound_m() as f32,
                    region,
                    sentinel: Saturation::None,
                })
            }
            Slot::FarOutside => Ok(CornerReadF32 {
                value: t_f32,
                bound: 0.0,
                region: PALETTE_UNUSED,
                sentinel: Saturation::FarOutside,
            }),
            Slot::DeepInside => Ok(CornerReadF32 {
                value: -t_f32,
                bound: 0.0,
                region: PALETTE_UNUSED,
                sentinel: Saturation::DeepInside,
            }),
        }
    }
}
