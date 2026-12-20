//! Exact $O(n)$ planar spatial-vector Featherstone Articulated-Body Algorithm (`RCB-07B`, §16).
//!
//! Planar 3D spatial vectors follow Featherstone (2008) `[omega_z, v_x, v_y]` for motion
//! and `[tau_z, f_x, f_y]` for force. Joint `i` rotates about the z-axis at the base of link `i`
//! (joint axis `S = [1, 0, 0]^T`).

use std::fmt;

/// Planar rigid link in a serial revolute chain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanarLink {
    /// Link mass in `kg` (`> 0`).
    pub mass_kg: f64,
    /// Rotational inertia about the link's center of mass in `kg*m^2` (`> 0`).
    pub inertia_com: f64,
    /// Link length from proximal joint to distal joint in `m` (`>= 0`).
    pub length_m: f64,
    /// Distance from proximal joint along local `+x` to center of mass in `m`.
    pub com_x_m: f64,
    /// Linear viscous joint damping in `N*m*s/rad` (`>= 0`).
    pub damping_nms: f64,
}

/// Serial `n`-link planar revolute chain under uniform gravity.
#[derive(Debug, Clone, PartialEq)]
pub struct SerialRevoluteChain {
    pub links: Vec<PlanarLink>,
    /// Gravity acceleration along world `-y` (e.g. `9.80665 m/s^2`).
    pub gravity_mps2: f64,
}

/// Deterministic dynamics validation errors.
#[derive(Debug, Clone, PartialEq)]
pub enum DynError {
    EmptyChain,
    DimensionMismatch {
        expected: usize,
        observed: usize,
    },
    InvalidLinkParam {
        link_idx: usize,
        detail: &'static str,
    },
    SingularArticulatedInertia {
        link_idx: usize,
        d: f64,
    },
    InvalidStep(f64),
}

impl fmt::Display for DynError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyChain => f.write_str("articulated chain must have at least one link"),
            Self::DimensionMismatch { expected, observed } => {
                write!(f, "dimension mismatch: expected {expected}, got {observed}")
            }
            Self::InvalidLinkParam { link_idx, detail } => {
                write!(f, "link {link_idx} invalid parameter: {detail}")
            }
            Self::SingularArticulatedInertia { link_idx, d } => {
                write!(f, "singular articulated inertia D[{link_idx}] = {d:e}")
            }
            Self::InvalidStep(dt) => write!(f, "time step dt must be finite > 0 (got {dt})"),
        }
    }
}

impl std::error::Error for DynError {}

type Vec3 = [f64; 3];
type Mat3 = [[f64; 3]; 3];

fn add3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mat3_vec(m: Mat3, v: Vec3) -> Vec3 {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn mat3_add(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][j] + b[i][j];
        }
    }
    out
}

fn mat3_sub(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][j] - b[i][j];
        }
    }
    out
}

fn mat3_mul(a: Mat3, b: Mat3) -> Mat3 {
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

fn mat3_transpose(a: Mat3) -> Mat3 {
    [
        [a[0][0], a[1][0], a[2][0]],
        [a[0][1], a[1][1], a[2][1]],
        [a[0][2], a[1][2], a[2][2]],
    ]
}

/// Planar spatial motion transform `X_j` from parent joint frame (shifted by `(dx, 0)` along parent `+x`)
/// rotated by angle `theta` into child joint frame:
/// `v_child = X * v_parent`.
fn planar_xform_motion(dx: f64, theta: f64) -> Mat3 {
    let c = theta.cos();
    let s = theta.sin();
    // Point at (dx, 0) in parent frame has linear velocity (v_x, v_y + omega * dx).
    // Rotating parent axes by +theta gives child linear components:
    // v_x' =  c * v_x + s * (v_y + omega * dx)
    // v_y' = -s * v_x + c * (v_y + omega * dx)
    [[1.0, 0.0, 0.0], [s * dx, c, s], [c * dx, -s, c]]
}

/// Planar spatial motion cross product `v x m` for `[w, vx, vy]`.
fn cross_motion(v: Vec3, m: Vec3) -> Vec3 {
    [0.0, v[2] * m[0] - v[0] * m[2], v[0] * m[1] - v[1] * m[0]]
}

/// Planar spatial force cross product `v x* f = -(v x)^T f` for motion `v = [w, vx, vy]`
/// and wrench `f = [tau, fx, fy]`.
fn cross_force(v: Vec3, f: Vec3) -> Vec3 {
    [v[1] * f[2] - v[2] * f[1], -v[0] * f[2], v[0] * f[1]]
}

/// Planar rigid-body spatial inertia matrix about the link's proximal joint origin.
fn link_spatial_inertia(link: PlanarLink) -> Mat3 {
    let m = link.mass_kg;
    let c = link.com_x_m;
    let i_o = link.inertia_com + m * c * c;
    // Spatial momentum h = [I_o * w + m*c*vy, m*vx, m*c*w + m*vy]
    [[i_o, 0.0, m * c], [0.0, m, 0.0], [m * c, 0.0, m]]
}

impl SerialRevoluteChain {
    /// Validate chain parameters.
    pub fn validate(&self) -> Result<(), DynError> {
        if self.links.is_empty() {
            return Err(DynError::EmptyChain);
        }
        if !self.gravity_mps2.is_finite() {
            return Err(DynError::InvalidLinkParam {
                link_idx: 0,
                detail: "gravity_mps2 must be finite",
            });
        }
        for (i, l) in self.links.iter().enumerate() {
            if !l.mass_kg.is_finite() || l.mass_kg <= 0.0 {
                return Err(DynError::InvalidLinkParam {
                    link_idx: i,
                    detail: "mass_kg must be > 0",
                });
            }
            if !l.inertia_com.is_finite() || l.inertia_com <= 0.0 {
                return Err(DynError::InvalidLinkParam {
                    link_idx: i,
                    detail: "inertia_com must be > 0",
                });
            }
            if !l.com_x_m.is_finite() {
                return Err(DynError::InvalidLinkParam {
                    link_idx: i,
                    detail: "com_x_m must be finite",
                });
            }
            if !l.length_m.is_finite()
                || l.length_m < 0.0
                || !l.damping_nms.is_finite()
                || l.damping_nms < 0.0
            {
                return Err(DynError::InvalidLinkParam {
                    link_idx: i,
                    detail: "length_m and damping_nms must be >= 0",
                });
            }
        }
        Ok(())
    }

    /// Compute exact mechanical kinetic energy `T(q, qdot)` and gravitational potential energy `V(q)` in Joules.
    /// Zero-angle `q = 0` points along `+x` (horizontal); `-pi/2` hangs straight down (`-y`).
    pub fn mechanical_energy(&self, q: &[f64], qd: &[f64]) -> Result<(f64, f64), DynError> {
        self.validate()?;
        let n = self.links.len();
        if q.len() != n || qd.len() != n {
            return Err(DynError::DimensionMismatch {
                expected: n,
                observed: if q.len() != n { q.len() } else { qd.len() },
            });
        }
        for (i, (&qi, &qdi)) in q.iter().zip(qd.iter()).enumerate() {
            if !qi.is_finite() || !qdi.is_finite() {
                return Err(DynError::InvalidLinkParam {
                    link_idx: i,
                    detail: "q and qd must be finite",
                });
            }
        }
        let mut t_total = 0.0;
        let mut v_total = 0.0;
        let mut x_joint = 0.0;
        let mut y_joint = 0.0;
        let mut vx_joint = 0.0;
        let mut vy_joint = 0.0;
        let mut theta = 0.0;
        let mut omega = 0.0;

        for i in 0..n {
            let l = self.links[i];
            theta += q[i];
            omega += qd[i];
            let c = theta.cos();
            let s = theta.sin();

            let y_com = y_joint + l.com_x_m * s;
            let vx_com = vx_joint - l.com_x_m * s * omega;
            let vy_com = vy_joint + l.com_x_m * c * omega;

            t_total += 0.5 * l.mass_kg * (vx_com * vx_com + vy_com * vy_com)
                + 0.5 * l.inertia_com * omega * omega;
            v_total += l.mass_kg * self.gravity_mps2 * y_com;

            x_joint += l.length_m * c;
            y_joint += l.length_m * s;
            vx_joint -= l.length_m * s * omega;
            vy_joint += l.length_m * c * omega;
        }
        let _ = x_joint;
        if !t_total.is_finite() || !v_total.is_finite() {
            return Err(DynError::InvalidLinkParam {
                link_idx: 0,
                detail: "mechanical energy overflowed finite range",
            });
        }
        Ok((t_total, v_total))
    }
}

/// Exact $O(n)$ Featherstone Articulated-Body Algorithm (ABA) forward dynamics returning `qdd`.
///
/// Accounts for link viscous joint damping `tau_eff_i = tau_i - damping_i * qd_i`.
pub fn aba_forward_dynamics(
    chain: &SerialRevoluteChain,
    q: &[f64],
    qd: &[f64],
    tau: &[f64],
) -> Result<Vec<f64>, DynError> {
    chain.validate()?;
    let n = chain.links.len();
    if q.len() != n || qd.len() != n || tau.len() != n {
        let observed = if q.len() != n {
            q.len()
        } else if qd.len() != n {
            qd.len()
        } else {
            tau.len()
        };
        return Err(DynError::DimensionMismatch {
            expected: n,
            observed,
        });
    }
    for i in 0..n {
        if !q[i].is_finite() || !qd[i].is_finite() || !tau[i].is_finite() {
            return Err(DynError::InvalidLinkParam {
                link_idx: i,
                detail: "q, qd, and tau must be finite",
            });
        }
    }

    let mut x_parent = vec![[[0.0; 3]; 3]; n];
    let mut v = vec![[0.0; 3]; n];
    let mut c_bias = vec![[0.0; 3]; n];
    let mut i_a = vec![[[0.0; 3]; 3]; n];
    let mut p_a = vec![[0.0; 3]; n];

    // Pass 1: forward kinematics, spatial velocities, velocity-product bias, and rigid-body bias forces
    for i in 0..n {
        let dx = if i == 0 {
            0.0
        } else {
            chain.links[i - 1].length_m
        };
        x_parent[i] = planar_xform_motion(dx, q[i]);
        let v_j = [qd[i], 0.0, 0.0];
        if i == 0 {
            v[i] = v_j;
            c_bias[i] = [0.0; 3];
        } else {
            let v_p = mat3_vec(x_parent[i], v[i - 1]);
            v[i] = add3(v_p, v_j);
            c_bias[i] = cross_motion(v[i], v_j);
        }
        let i_rig = link_spatial_inertia(chain.links[i]);
        i_a[i] = i_rig;
        p_a[i] = cross_force(v[i], mat3_vec(i_rig, v[i]));
    }

    // Pass 2: backward articulated-body inertia and bias-force recursion
    let mut u_vec = vec![[0.0; 3]; n];
    let mut d_scalar = vec![0.0; n];
    let mut u_tau = vec![0.0; n];

    for i in (0..n).rev() {
        // S = [1, 0, 0]^T so U = I_a * S = column 0 of I_a, D = S^T U = I_a[0][0]
        let u_col = [i_a[i][0][0], i_a[i][1][0], i_a[i][2][0]];
        let d = u_col[0];
        if !d.is_finite() || d <= 1e-14 {
            return Err(DynError::SingularArticulatedInertia { link_idx: i, d });
        }
        let tau_net = tau[i] - chain.links[i].damping_nms * qd[i];
        let u_t = tau_net - p_a[i][0];
        u_vec[i] = u_col;
        d_scalar[i] = d;
        u_tau[i] = u_t;

        if i > 0 {
            // I_a' = I_a - (U U^T) / D
            let mut uut_over_d = [[0.0; 3]; 3];
            for r in 0..3 {
                for c in 0..3 {
                    uut_over_d[r][c] = (u_col[r] * u_col[c]) / d;
                }
            }
            let i_prime = mat3_sub(i_a[i], uut_over_d);
            // p_a' = p_a + I_a' * c_i + U * (u_t / D)
            let ic = mat3_vec(i_prime, c_bias[i]);
            let factor = u_t / d;
            let p_prime = [
                p_a[i][0] + ic[0] + u_col[0] * factor,
                p_a[i][1] + ic[1] + u_col[1] * factor,
                p_a[i][2] + ic[2] + u_col[2] * factor,
            ];
            let xt = mat3_transpose(x_parent[i]);
            let i_parent_contrib = mat3_mul(mat3_mul(xt, i_prime), x_parent[i]);
            let p_parent_contrib = mat3_vec(xt, p_prime);
            i_a[i - 1] = mat3_add(i_a[i - 1], i_parent_contrib);
            p_a[i - 1] = add3(p_a[i - 1], p_parent_contrib);
        }
    }

    // Pass 3: forward spatial and joint acceleration recursion (fictitious base acceleration +g along +y)
    let a_base = [0.0, 0.0, chain.gravity_mps2];
    let mut a = vec![[0.0; 3]; n];
    let mut qdd = vec![0.0; n];

    for i in 0..n {
        let a_parent = if i == 0 { a_base } else { a[i - 1] };
        let a_prime = add3(mat3_vec(x_parent[i], a_parent), c_bias[i]);
        let u_dot_ap =
            u_vec[i][0] * a_prime[0] + u_vec[i][1] * a_prime[1] + u_vec[i][2] * a_prime[2];
        qdd[i] = (u_tau[i] - u_dot_ap) / d_scalar[i];
        if !qdd[i].is_finite() {
            return Err(DynError::SingularArticulatedInertia {
                link_idx: i,
                d: d_scalar[i],
            });
        }
        a[i] = add3(a_prime, [qdd[i], 0.0, 0.0]);
    }

    let _ = sub3;
    Ok(qdd)
}
