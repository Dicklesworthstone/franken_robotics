//! Right-Invariant Extended Kalman Filter on $SE_2(3)$ with $\chi^2$ NIS foot-slip rejection (`RCB-07C`, Lever M6).

pub mod contact;
pub mod landmarks;

/// Rigid-body extended pose state `(R, v, p) in SE_2(3)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Se23State {
    /// Body-to-world rotation matrix `R in SO(3)`.
    pub r: [[f64; 3]; 3],
    /// World-frame linear velocity `v` (`m/s`).
    pub v: [f64; 3],
    /// World-frame position `p` (`m`).
    pub p: [f64; 3],
}

impl Default for Se23State {
    fn default() -> Self {
        Self {
            r: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            v: [0.0; 3],
            p: [0.0; 3],
        }
    }
}

/// Outcome of a foot-contact velocity innovation update gated by $\chi^2$ NIS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NisGateOutcome {
    Accepted { nis: f64, threshold: f64 },
    SlipRejected { nis: f64, threshold: f64 },
}

fn mat3_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for k in 0..3 {
            for j in 0..3 {
                out[i][j] += a[i][k] * b[k][j];
            }
        }
    }
    out
}

fn mat3_vec(a: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}

/// Rodrigues exponential map `exp([phi]_x) in SO(3)`.
///
/// Normalizes the rotation axis `u = phi / ||phi||` for non-tiny angles so `so3_exp` remains
/// overflow-free and orthogonal across the entire finite `f64` domain.
#[must_use]
pub fn so3_exp(phi: [f64; 3]) -> [[f64; 3]; 3] {
    if phi.iter().any(|x| !x.is_finite()) {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let scale = phi[0].abs().max(phi[1].abs()).max(phi[2].abs());
    if scale == 0.0 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let s0 = phi[0] / scale;
    let s1 = phi[1] / scale;
    let s2 = phi[2] / scale;
    let s_norm = s0.hypot(s1).hypot(s2);
    let theta = scale * s_norm;
    if !theta.is_finite() {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let (a, b, axis) = if theta < 1e-8 {
        (1.0 - theta * theta / 6.0, 0.5 - theta * theta / 24.0, phi)
    } else {
        let u = [s0 / s_norm, s1 / s_norm, s2 / s_norm];
        (theta.sin(), 1.0 - theta.cos(), u)
    };
    let k = [
        [0.0, -axis[2], axis[1]],
        [axis[2], 0.0, -axis[0]],
        [-axis[1], axis[0], 0.0],
    ];
    let k2 = mat3_mul(k, k);
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let id = if i == j { 1.0 } else { 0.0 };
            out[i][j] = id + a * k[i][j] + b * k2[i][j];
        }
    }
    out
}

/// Right-Invariant EKF on $SE_2(3)$ with isotropic velocity innovation covariance and $\chi^2$ NIS gating.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RightInvariantEkf {
    pub state: Se23State,
    /// Velocity uncertainty variance `sigma_v^2` (`(m/s)^2`).
    pub vel_var: f64,
    /// Measurement noise variance `sigma_meas^2` (`(m/s)^2`).
    pub meas_var: f64,
    /// Process velocity diffusion rate `q_v` (`(m/s)^2 / s`).
    pub process_var_rate: f64,
    /// $\chi^2_3$ NIS rejection threshold (e.g., `11.345` for `99%` confidence in 3-DoF).
    pub nis_chi2_threshold: f64,
}

impl RightInvariantEkf {
    #[must_use]
    pub fn new(initial: Se23State, nis_chi2_threshold: f64) -> Self {
        Self {
            state: initial,
            vel_var: 0.05,
            meas_var: 0.01,
            process_var_rate: 0.02,
            nis_chi2_threshold,
        }
    }

    /// Propagate $(R, v, p)$ forward on $SE_2(3)$ using body angular rate `omega_rad_s` and
    /// specific force `accel_body_mps2` under gravity `g = [0, 0, -9.80665]`.
    pub fn propagate_imu(&mut self, omega_rad_s: [f64; 3], accel_body_mps2: [f64; 3], dt_s: f64) {
        if !dt_s.is_finite()
            || dt_s < 0.0
            || !self.process_var_rate.is_finite()
            || self.process_var_rate < 0.0
            || omega_rad_s.iter().any(|x| !x.is_finite())
            || accel_body_mps2.iter().any(|x| !x.is_finite())
        {
            return;
        }
        let dphi = [
            omega_rad_s[0] * dt_s,
            omega_rad_s[1] * dt_s,
            omega_rad_s[2] * dt_s,
        ];
        let a_world_no_g = mat3_vec(self.state.r, accel_body_mps2);
        let a_world = [a_world_no_g[0], a_world_no_g[1], a_world_no_g[2] - 9.80665];
        let mut next_p = self.state.p;
        let mut next_v = self.state.v;
        for i in 0..3 {
            next_p[i] += self.state.v[i] * dt_s + 0.5 * a_world[i] * dt_s * dt_s;
            next_v[i] += a_world[i] * dt_s;
        }
        let next_r = mat3_mul(self.state.r, so3_exp(dphi));
        let next_vel_var = self.vel_var + self.process_var_rate * dt_s;
        if next_p.iter().any(|x| !x.is_finite())
            || next_v.iter().any(|x| !x.is_finite())
            || next_r
                .iter()
                .flat_map(|row| row.iter())
                .any(|x| !x.is_finite())
            || !next_vel_var.is_finite()
        {
            return;
        }
        self.state.p = next_p;
        self.state.v = next_v;
        self.state.r = next_r;
        self.vel_var = next_vel_var;
    }

    fn gate_contact(&self, v_meas_world: [f64; 3]) -> NisGateOutcome {
        if !self.nis_chi2_threshold.is_finite()
            || self.nis_chi2_threshold < 0.0
            || !self.vel_var.is_finite()
            || self.vel_var < 0.0
            || !self.meas_var.is_finite()
            || self.meas_var < 0.0
            || v_meas_world.iter().any(|x| !x.is_finite())
        {
            return NisGateOutcome::SlipRejected {
                nis: f64::INFINITY,
                threshold: self.nis_chi2_threshold,
            };
        }
        let innov = [
            v_meas_world[0] - self.state.v[0],
            v_meas_world[1] - self.state.v[1],
            v_meas_world[2] - self.state.v[2],
        ];
        let s = (self.vel_var + self.meas_var).max(1e-12);
        let nis = (innov[0] * innov[0] + innov[1] * innov[1] + innov[2] * innov[2]) / s;
        if !nis.is_finite() || nis > self.nis_chi2_threshold {
            return NisGateOutcome::SlipRejected {
                nis,
                threshold: self.nis_chi2_threshold,
            };
        }
        NisGateOutcome::Accepted {
            nis,
            threshold: self.nis_chi2_threshold,
        }
    }

    /// Equal independent velocity observations have sufficient statistic
    /// (mean, R / count). Use the scalar Joseph form for the covariance.
    fn fuse_velocity(&mut self, mean: [f64; 3], count: f64) {
        let noise = self.meas_var / count;
        let gain = self.vel_var / (self.vel_var + noise).max(1e-12);
        for (v, measured) in self.state.v.iter_mut().zip(mean) {
            *v += gain * (measured - *v);
        }
        self.vel_var = ((1. - gain).powi(2) * self.vel_var + gain * gain * noise).max(1e-6);
    }

    /// Update linear velocity from a stance-foot kinematic velocity measurement `v_meas_world`,
    /// rejecting foot-slip outliers whenever `NIS > nis_chi2_threshold` or parameters are non-finite.
    pub fn update_contact_velocity(&mut self, v_meas_world: [f64; 3]) -> NisGateOutcome {
        let outcome = self.gate_contact(v_meas_world);
        if matches!(outcome, NisGateOutcome::Accepted { .. }) {
            self.fuse_velocity(v_meas_world, 1.);
        }
        outcome
    }

    /// Rotation orthogonality defect `||R^T R - I||_F`.
    #[must_use]
    pub fn rotation_orthogonality_error(&self) -> f64 {
        let r = self.state.r;
        let mut sum_sq = 0.0;
        for i in 0..3 {
            for j in 0..3 {
                let mut dot = 0.0;
                for row in &r {
                    dot += row[i] * row[j];
                }
                let target = if i == j { 1.0 } else { 0.0 };
                let diff = dot - target;
                sum_sq += diff * diff;
            }
        }
        sum_sq.sqrt()
    }
}
