#![deny(unsafe_code)]

//! Lever M9: 64-byte cache-line-aligned Structure-of-Arrays (SoA) batch layout and
//! strict-arithmetic `K-cay-step` batch-CPU reference kernel (`BD-020`, `RCB-05B`).
//!
//! Uses strictly `+`, `-`, `*`, `/` in `f32` (zero trig, zero `mul_add`, zero `sqrt`),
//! matching `crates/frob-kir/src/cay_step.rs` and `FROB-REF-251` determinism bans.
//! Determinism class D0/D1-exact on `batch-cpu`; zero `unsafe`; zero stdout/stderr (L-7).

/// 64-byte cache-line-aligned scalar lane block for SIMD / warp-coalesced SoA storage.
#[repr(C, align(64))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignedBlock16(pub [f32; 16]);

impl Default for AlignedBlock16 {
    fn default() -> Self {
        Self([0.0; 16])
    }
}

/// 64-byte aligned SoA batch inputs for `K-cay-step` (`N` trajectories, padded to multiples of 16).
#[derive(Debug, Clone, PartialEq)]
pub struct KCayStepSoaBatch {
    pub count: usize,
    pub qw: Vec<AlignedBlock16>,
    pub qx: Vec<AlignedBlock16>,
    pub qy: Vec<AlignedBlock16>,
    pub qz: Vec<AlignedBlock16>,
    pub px: Vec<AlignedBlock16>,
    pub py: Vec<AlignedBlock16>,
    pub pz: Vec<AlignedBlock16>,
    pub wx: Vec<AlignedBlock16>,
    pub wy: Vec<AlignedBlock16>,
    pub wz: Vec<AlignedBlock16>,
    pub vx: Vec<AlignedBlock16>,
    pub vy: Vec<AlignedBlock16>,
    pub vz: Vec<AlignedBlock16>,
    pub h: Vec<AlignedBlock16>,
}

/// 64-byte aligned SoA batch outputs of `K-cay-step`: unnormalized `q'`, denominator `d`, and `p'`.
#[derive(Debug, Clone, PartialEq)]
pub struct KCayStepSoaOutput {
    pub count: usize,
    pub qw_out: Vec<AlignedBlock16>,
    pub qx_out: Vec<AlignedBlock16>,
    pub qy_out: Vec<AlignedBlock16>,
    pub qz_out: Vec<AlignedBlock16>,
    pub d_out: Vec<AlignedBlock16>,
    pub px_out: Vec<AlignedBlock16>,
    pub py_out: Vec<AlignedBlock16>,
    pub pz_out: Vec<AlignedBlock16>,
}

/// Single-lane input tuple for ergonomic SoA construction and parity comparison.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KCayLaneInput {
    pub q: [f32; 4],
    pub p: [f32; 3],
    pub w: [f32; 3],
    pub v: [f32; 3],
    pub h: f32,
}

/// Single-lane output tuple matching `cay_step.rs` outputs verbatim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KCayLaneOutput {
    pub q_out: [f32; 4],
    pub d: f32,
    pub p_out: [f32; 3],
}

impl KCayStepSoaBatch {
    /// Pack AoS lane records into 64-byte aligned SoA blocks.
    #[must_use]
    pub fn from_lanes(lanes: &[KCayLaneInput]) -> Self {
        let count = lanes.len();
        let blocks = count.div_ceil(16);
        let mut batch = Self {
            count,
            qw: vec![AlignedBlock16::default(); blocks],
            qx: vec![AlignedBlock16::default(); blocks],
            qy: vec![AlignedBlock16::default(); blocks],
            qz: vec![AlignedBlock16::default(); blocks],
            px: vec![AlignedBlock16::default(); blocks],
            py: vec![AlignedBlock16::default(); blocks],
            pz: vec![AlignedBlock16::default(); blocks],
            wx: vec![AlignedBlock16::default(); blocks],
            wy: vec![AlignedBlock16::default(); blocks],
            wz: vec![AlignedBlock16::default(); blocks],
            vx: vec![AlignedBlock16::default(); blocks],
            vy: vec![AlignedBlock16::default(); blocks],
            vz: vec![AlignedBlock16::default(); blocks],
            h: vec![AlignedBlock16::default(); blocks],
        };
        for (i, lane) in lanes.iter().enumerate() {
            let b = i / 16;
            let k = i % 16;
            if let (
                Some(qw),
                Some(qx),
                Some(qy),
                Some(qz),
                Some(px),
                Some(py),
                Some(pz),
                Some(wx),
                Some(wy),
                Some(wz),
                Some(vx),
                Some(vy),
                Some(vz),
                Some(hb),
            ) = (
                batch.qw.get_mut(b),
                batch.qx.get_mut(b),
                batch.qy.get_mut(b),
                batch.qz.get_mut(b),
                batch.px.get_mut(b),
                batch.py.get_mut(b),
                batch.pz.get_mut(b),
                batch.wx.get_mut(b),
                batch.wy.get_mut(b),
                batch.wz.get_mut(b),
                batch.vx.get_mut(b),
                batch.vy.get_mut(b),
                batch.vz.get_mut(b),
                batch.h.get_mut(b),
            ) {
                qw.0[k] = lane.q[0];
                qx.0[k] = lane.q[1];
                qy.0[k] = lane.q[2];
                qz.0[k] = lane.q[3];
                px.0[k] = lane.p[0];
                py.0[k] = lane.p[1];
                pz.0[k] = lane.p[2];
                wx.0[k] = lane.w[0];
                wy.0[k] = lane.w[1];
                wz.0[k] = lane.w[2];
                vx.0[k] = lane.v[0];
                vy.0[k] = lane.v[1];
                vz.0[k] = lane.v[2];
                hb.0[k] = lane.h;
            }
        }
        batch
    }

    /// Evaluate the exact `K-cay-step` algebraic kernel (`+,-,*,/` only, zero FMA) across all lanes.
    #[must_use]
    pub fn eval_batch_cpu(&self) -> KCayStepSoaOutput {
        let blocks = self.qw.len();
        let mut out = KCayStepSoaOutput {
            count: self.count,
            qw_out: vec![AlignedBlock16::default(); blocks],
            qx_out: vec![AlignedBlock16::default(); blocks],
            qy_out: vec![AlignedBlock16::default(); blocks],
            qz_out: vec![AlignedBlock16::default(); blocks],
            d_out: vec![AlignedBlock16::default(); blocks],
            px_out: vec![AlignedBlock16::default(); blocks],
            py_out: vec![AlignedBlock16::default(); blocks],
            pz_out: vec![AlignedBlock16::default(); blocks],
        };
        for b in 0..blocks {
            let limit = if (b + 1) * 16 <= self.count {
                16
            } else {
                self.count.saturating_sub(b * 16)
            };
            for k in 0..limit {
                let lane = KCayLaneInput {
                    q: [
                        self.qw[b].0[k],
                        self.qx[b].0[k],
                        self.qy[b].0[k],
                        self.qz[b].0[k],
                    ],
                    p: [self.px[b].0[k], self.py[b].0[k], self.pz[b].0[k]],
                    w: [self.wx[b].0[k], self.wy[b].0[k], self.wz[b].0[k]],
                    v: [self.vx[b].0[k], self.vy[b].0[k], self.vz[b].0[k]],
                    h: self.h[b].0[k],
                };
                let res = eval_k_cay_lane_strict(lane);
                out.qw_out[b].0[k] = res.q_out[0];
                out.qx_out[b].0[k] = res.q_out[1];
                out.qy_out[b].0[k] = res.q_out[2];
                out.qz_out[b].0[k] = res.q_out[3];
                out.d_out[b].0[k] = res.d;
                out.px_out[b].0[k] = res.p_out[0];
                out.py_out[b].0[k] = res.p_out[1];
                out.pz_out[b].0[k] = res.p_out[2];
            }
        }
        out
    }
}

impl KCayStepSoaOutput {
    /// Extract lane `index` as a structured tuple.
    #[must_use]
    pub fn lane(&self, index: usize) -> Option<KCayLaneOutput> {
        if index >= self.count {
            return None;
        }
        let b = index / 16;
        let k = index % 16;
        Some(KCayLaneOutput {
            q_out: [
                self.qw_out.get(b)?.0[k],
                self.qx_out.get(b)?.0[k],
                self.qy_out.get(b)?.0[k],
                self.qz_out.get(b)?.0[k],
            ],
            d: self.d_out.get(b)?.0[k],
            p_out: [
                self.px_out.get(b)?.0[k],
                self.py_out.get(b)?.0[k],
                self.pz_out.get(b)?.0[k],
            ],
        })
    }
}

/// Exact scalar `K-cay-step` evaluation strictly matching `crates/frob-kir/src/cay_step.rs`
/// expression tree order (zero FMA contraction, zero trig, zero `sqrt`).
#[must_use]
pub fn eval_k_cay_lane_strict(lane: KCayLaneInput) -> KCayLaneOutput {
    let [qw, qx, qy, qz] = lane.q;
    let [px, py, pz] = lane.p;
    let [wx, wy, wz] = lane.w;
    let [vx, vy, vz] = lane.v;
    let h = lane.h;

    let ax = h * wx;
    let ay = h * wy;
    let az = h * wz;

    let cx = ax * 0.5;
    let cy = ay * 0.5;
    let cz = az * 0.5;

    let qw_out = ((qw - qx * cx) - qy * cy) - qz * cz;
    let qx_out = ((qw * cx + qx) + qy * cz) - qz * cy;
    let qy_out = ((qw * cy - qx * cz) + qy) + qz * cx;
    let qz_out = ((qw * cz + qx * cy) - qy * cx) + qz;

    let aa = (ax * ax + ay * ay) + az * az;
    let d = 1.0 + aa * 0.25;

    let hvx = h * vx;
    let hvy = h * vy;
    let hvz = h * vz;

    let cr_x = ay * hvz - az * hvy;
    let cr_y = az * hvx - ax * hvz;
    let cr_z = ax * hvy - ay * hvx;

    let dot = (ax * hvx + ay * hvy) + az * hvz;
    let q_dot = 0.25 * dot;

    let ux = ((hvx + 0.5 * cr_x) + ax * q_dot) / d;
    let uy = ((hvy + 0.5 * cr_y) + ay * q_dot) / d;
    let uz = ((hvz + 0.5 * cr_z) + az * q_dot) / d;

    let xx2 = 2.0 * (qx * qx);
    let yy2 = 2.0 * (qy * qy);
    let zz2 = 2.0 * (qz * qz);
    let xy2 = 2.0 * (qx * qy);
    let xz2 = 2.0 * (qx * qz);
    let yz2 = 2.0 * (qy * qz);
    let wx2 = 2.0 * (qw * qx);
    let wy2 = 2.0 * (qw * qy);
    let wz2 = 2.0 * (qw * qz);

    let r00 = (1.0 - yy2) - zz2;
    let r01 = xy2 - wz2;
    let r02 = xz2 + wy2;

    let r10 = xy2 + wz2;
    let r11 = (1.0 - xx2) - zz2;
    let r12 = yz2 - wx2;

    let r20 = xz2 - wy2;
    let r21 = yz2 + wx2;
    let r22 = (1.0 - xx2) - yy2;

    let dx = (r00 * ux + r01 * uy) + r02 * uz;
    let dy = (r10 * ux + r11 * uy) + r12 * uz;
    let dz = (r20 * ux + r21 * uy) + r22 * uz;

    KCayLaneOutput {
        q_out: [qw_out, qx_out, qy_out, qz_out],
        d,
        p_out: [px + dx, py + dy, pz + dz],
    }
}
