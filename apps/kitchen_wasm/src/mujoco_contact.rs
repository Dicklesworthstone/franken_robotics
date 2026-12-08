//! MuJoCo-inspired coupled Delassus multi-contact constraint solver & OBB clipping manifolds.
//!
//! Replaces heuristic circle repulsion with real rigid-body multi-point contact:
//! - Oriented Bounding Box (OBB) vs OBB Separating Axis Theorem + Sutherland-Hodgman
//!   2-point edge clipping so flat faces transmit stabilizing rotational moments;
//! - OBB vs AABB obstacle / wall 2-point clipping manifolds;
//! - Complete Delassus mobility matrix assembly `W = J M^-1 J^T + R` across all simultaneous
//!   active contacts with MuJoCo 5th-order `solimp` position impedance and `solref` (`tc`, `dr`)
//!   Baumgarte/damping reference velocity bias;
//! - Persistent warmstarted Projected Gauss-Seidel (PGS) solver projecting tangential impulses
//!   onto the non-associated Coulomb disk `|lambda_t| <= mu * lambda_n`.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub struct ObbBody {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub yaw: f64,
    pub vx: f64,
    pub vy: f64,
    pub omega: f64,
    pub inv_mass: f64,
    pub inv_inertia: f64,
    pub half_len: f64,
    pub half_wid: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct StaticAabb {
    pub id: u32,
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub mu: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContactKey {
    pub a_id: u32,
    pub b_kind_id: u64,
    pub slot: u8,
    feature: Option<[u32; 2]>,
}

#[derive(Clone, Copy, Debug)]
struct PeerPoint {
    features: [u32; 2],
    xy: [f64; 2],
    normal_xy: [f64; 2],
    fraction: f64,
    penetration: f64,
    normal_speed: f64,
    tangent_speed: f64,
}

/// One substep's checked pairs. An entry with no points certifies that the
/// entire relative articulated sweep was clear.
#[derive(Default)]
pub struct PeerManifolds(BTreeMap<(u32, u32), Vec<PeerPoint>>);

impl PeerManifolds {
    /// Rows are [a,b,count], followed by [shape_a,shape_b,x,y,nx,ny,nz,
    /// fraction,initial_depth,relative_normal_speed,relative_horizontal_tangent_speed].
    pub fn parse(mut data: &[f64], bodies: &[ObbBody]) -> Result<Self, String> {
        fn id(x: f64) -> Result<u32, String> {
            if x >= 0.0 && x <= f64::from(u32::MAX) && x == x.trunc() {
                Ok(x as u32)
            } else {
                Err("Invalid peer or CAD shape id".into())
            }
        }
        let mut pairs = BTreeMap::new();
        while !data.is_empty() {
            let [a, b, n, rest @ ..] = data else {
                return Err("Truncated peer header".into());
            };
            let (a, b, n) = (id(*a)?, id(*b)?, id(*n)? as usize);
            if a >= b
                || !bodies.iter().any(|x| x.id == a)
                || !bodies.iter().any(|x| x.id == b)
                || pairs.contains_key(&(a, b))
                || n > 256
                || rest.len() < 11 * n
            {
                return Err("Invalid or duplicate peer manifold".into());
            }
            let (points, tail) = rest.split_at(11 * n);
            let mut contacts = Vec::with_capacity(n);
            for p in points.chunks_exact(11) {
                let length = p[4].hypot(p[5]).hypot(p[6]);
                if !p.iter().all(|x| x.is_finite())
                    || (length - 1.0).abs() > 1e-5
                    || !(0.0..=1.0).contains(&p[7])
                    || p[8] < 0.0
                {
                    return Err("Invalid CAD contact point, normal, time or depth".into());
                }
                let features = [id(p[0])?, id(p[1])?];
                let horizontal = p[4].hypot(p[5]);
                // Pure vertical reactions belong to the 3-D contact solver. They
                // have no translational or yaw Jacobian on this planar chassis.
                if horizontal <= 1e-9 {
                    continue;
                }
                contacts.push(PeerPoint {
                    features,
                    xy: [p[2], p[3]],
                    normal_xy: [p[4] / horizontal, p[5] / horizontal],
                    fraction: p[7],
                    penetration: p[8] / horizontal,
                    normal_speed: p[9] / horizontal,
                    tangent_speed: p[10],
                });
            }
            pairs.insert((a, b), contacts);
            data = tail;
        }
        Ok(Self(pairs))
    }
}

#[derive(Clone, Copy, Debug)]
struct ContactPoint {
    key: ContactKey,
    idx_a: usize,
    idx_b: usize, // usize::MAX for static
    cx: f64,
    cy: f64,
    nx: f64, // points from B toward A (pushes A along +n)
    ny: f64,
    penetration: f64,
    mu: f64,
    arm_ax: f64,
    arm_ay: f64,
    arm_bx: f64,
    arm_by: f64,
    w_nn: f64,
    w_tt: f64,
    w_nt: f64,
    reg_n: f64,
    reg_t: f64,
    bias_vn: f64,
    lambda_n: f64,
    lambda_t: f64,
    /// Articulation velocity in addition to free root motion at this witness.
    surface_velocity: [f64; 2],
    impact_fraction: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct TimedImpulse {
    pub fraction: f64,
    pub dv: [f64; 2],
    pub dw: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BodyContactReport {
    pub contact_count: u32,
    pub max_force_n: f64,
    pub has_contact_point: bool,
    pub contact_x_m: f64,
    pub contact_y_m: f64,
    pub slip_impulse_ns: f64,
    pub timed_impulses: Vec<TimedImpulse>,
}

#[derive(Clone)]
pub struct DelassusContactSolver {
    warmstart: BTreeMap<ContactKey, (f64, f64)>,
    contacts: Vec<ContactPoint>,
    contact_origins: Vec<[f64; 2]>,
    body_heights_m: Vec<f64>,
    obstacle_min_z_m: Vec<f64>,
    peer_footprints: BTreeMap<u32, Vec<[f64; 2]>>,
}

impl Default for DelassusContactSolver {
    fn default() -> Self {
        Self::new()
    }
}

impl DelassusContactSolver {
    #[must_use]
    pub fn new() -> Self {
        Self {
            warmstart: BTreeMap::new(),
            contacts: Vec::with_capacity(64),
            contact_origins: Vec::new(),
            body_heights_m: Vec::new(),
            obstacle_min_z_m: Vec::new(),
            peer_footprints: BTreeMap::new(),
        }
    }

    pub fn clear_warmstart(&mut self) {
        self.warmstart.clear();
    }

    /// Per-body convex outlines in counterclockwise local forward/left order. An absent
    /// outline uses the original OBB; fixture and room contacts retain their broad hull.
    pub fn set_peer_footprints(&mut self, mut packed: &[f64]) {
        self.peer_footprints.clear();
        while let [id, count, coordinates @ ..] = packed {
            let n = *count as usize;
            if !(3..=64).contains(&n) || coordinates.len() < 2 * n {
                break;
            }
            let (row, tail) = coordinates.split_at(2 * n);
            if id.is_finite() && row.iter().all(|v| v.is_finite()) {
                self.peer_footprints
                    .insert(*id as u32, row.as_chunks::<2>().0.to_vec());
            }
            packed = tail;
        }
    }

    /// Heights follow the ordering of the packed body and obstacle rows. Empty
    /// arrays keep the planar API's conservative, full-height fixtures.
    pub fn set_contact_heights(&mut self, body_heights_m: &[f64], obstacle_min_z_m: &[f64]) {
        self.body_heights_m.clear();
        self.body_heights_m.extend_from_slice(body_heights_m);
        self.obstacle_min_z_m.clear();
        self.obstacle_min_z_m.extend_from_slice(obstacle_min_z_m);
        self.clear_warmstart();
    }

    /// Solve coupled simultaneous normal complementarity & Coulomb friction across all
    /// OBB-OBB, OBB-AABB, and OBB-Wall manifolds over interval `dt_s`.
    pub fn solve(
        &mut self,
        bodies: &mut [ObbBody],
        obstacles: &[StaticAabb],
        room_w: f64,
        room_d: f64,
        dt_s: f64,
    ) -> Vec<BodyContactReport> {
        self.solve_with_peers(bodies, obstacles, room_w, room_d, dt_s, None)
    }

    pub fn solve_with_peers(
        &mut self,
        bodies: &mut [ObbBody],
        obstacles: &[StaticAabb],
        room_w: f64,
        room_d: f64,
        dt_s: f64,
        peers: Option<&PeerManifolds>,
    ) -> Vec<BodyContactReport> {
        let dt = dt_s.max(1e-4);
        self.contacts.clear();

        // 1. Narrowphase: OBB <-> OBB 2-point SAT/clip manifolds
        let n_b = bodies.len();
        for i in 0..n_b {
            for j in (i + 1)..n_b {
                let a = bodies[i].id;
                let b = bodies[j].id;
                if let Some(points) = peers.and_then(|m| m.0.get(&(a.min(b), a.max(b)))) {
                    for (slot, &point) in points.iter().enumerate() {
                        self.push_peer_point(bodies, i, j, slot as u8, point, dt);
                    }
                } else {
                    self.collide_obb_obb(bodies, i, j, 0.42);
                }
            }
        }

        // 2. Narrowphase: OBB <-> room perimeter walls & static/dynamic AABB obstacles
        for i in 0..n_b {
            self.collide_obb_walls(bodies, i, room_w, room_d, 0.36);
            let body_height = self.body_heights_m.get(i).copied();
            for (j, obs) in obstacles.iter().enumerate() {
                // Allow the same 4 cm chassis/articulation margin as the kitchen controller.
                if let (Some(height), Some(&base)) = (body_height, self.obstacle_min_z_m.get(j))
                    && height.is_finite()
                    && height >= 0.0
                    && base.is_finite()
                    && base > height + 0.04
                {
                    continue;
                }
                self.collide_obb_aabb(bodies, i, *obs);
            }
        }

        // 3. Apply MuJoCo solimp / solref regularization and restore warmstarted impulses
        // solref: tc = 0.024s, dr = 0.92 (critically damped settlement with mild elastic rebound on sharp impacts)
        let tc = (0.024_f64).max(dt * 1.4);
        let dr = 0.92_f64;
        let d_min = 0.82_f64;
        let d_max = 0.985_f64;
        let width = 0.045_f64;

        for c in &mut self.contacts {
            let a = &bodies[c.idx_a];
            let b = if c.idx_b < n_b {
                Some(&bodies[c.idx_b])
            } else {
                None
            };
            if c.key.feature.is_none() {
                c.arm_ax = c.cx - a.x;
                c.arm_ay = c.cy - a.y;
                c.arm_bx = b.map_or(0.0, |bb| c.cx - bb.x);
                c.arm_by = b.map_or(0.0, |bb| c.cy - bb.y);
            }

            let tx = -c.ny;
            let ty = c.nx;

            let rn_a = c.arm_ax * c.ny - c.arm_ay * c.nx;
            let rt_a = c.arm_ax * ty - c.arm_ay * tx;
            let (inv_mb, inv_ib, rn_b, rt_b) = if let Some(bb) = b {
                (
                    bb.inv_mass,
                    bb.inv_inertia,
                    c.arm_bx * c.ny - c.arm_by * c.nx,
                    c.arm_bx * ty - c.arm_by * tx,
                )
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };

            c.w_nn = (a.inv_mass + rn_a * rn_a * a.inv_inertia + inv_mb + rn_b * rn_b * inv_ib)
                .max(1e-9);
            c.w_tt = (a.inv_mass + rt_a * rt_a * a.inv_inertia + inv_mb + rt_b * rt_b * inv_ib)
                .max(1e-9);
            c.w_nt = rn_a * rt_a * a.inv_inertia + rn_b * rt_b * inv_ib;

            // MuJoCo 5th-order polynomial solimp impedance curve d(r) in [d_min, d_max]
            let r_norm = (c.penetration / width).clamp(0.0, 1.0);
            let s = if r_norm <= 0.5 {
                let u = r_norm * 2.0;
                0.5 * u * u
            } else {
                let u = (1.0 - r_norm) * 2.0;
                1.0 - 0.5 * u * u
            };
            let imp = (d_min + (d_max - d_min) * s).clamp(0.05, 0.999);

            // Regularization R = (1 - d) / d * diag(W)
            let reg_scale = (1.0 - imp) / imp;
            c.reg_n = reg_scale * c.w_nn;
            c.reg_t = reg_scale * c.w_tt * 0.5;

            // Pre-impact relative normal speed
            let vax0 = a.vx - a.omega * c.arm_ay;
            let vay0 = a.vy + a.omega * c.arm_ax;
            let (vbx0, vby0) = b.map_or((0.0, 0.0), |bb| {
                (bb.vx - bb.omega * c.arm_by, bb.vy + bb.omega * c.arm_bx)
            });
            let vn0 = (vax0 - vbx0) * c.nx + (vay0 - vby0) * c.ny + c.surface_velocity[0];

            // MuJoCo solref spring-damper reference bias + slight crisp impact restitution for vn0 < -0.22 m/s
            let k_ref = 1.0 / (d_max * d_max * tc * tc * dr * dr);
            let b_ref = 2.0 / (d_max * tc);
            let gap = (c.penetration - 0.0006).max(0.0);
            let bounce = if vn0 < -0.22 {
                -0.24 * (vn0 + 0.22)
            } else {
                0.0
            };
            let target_vn = ((k_ref * gap * dt) / (1.0 + b_ref * dt)).max(bounce);
            c.bias_vn = target_vn.min(3.5);

            // Restore cached warmstart impulse scaled safely down by 0.65
            if let Some(&(wn, wt)) = self.warmstart.get(&c.key) {
                c.lambda_n = (wn * 0.65).max(0.0);
                let max_t = c.mu * c.lambda_n;
                c.lambda_t = (wt * 0.65).clamp(-max_t, max_t);
            }
        }

        // Apply initial warmstarted impulses to body velocities before PGS sweeps
        for c in &self.contacts {
            if c.lambda_n != 0.0 || c.lambda_t != 0.0 {
                apply_impulse(bodies, c, c.lambda_n, c.lambda_t);
            }
        }

        // 4. 16 Coupled PGS sweeps over Delassus mobility W + regularization R
        // Because all simultaneous contact impulses accumulate directly on `bodies[..].{vx,vy,omega}`,
        // each contact sees exact coupled cross-terms `W_ij * lambda_j = J_i * Delta v` automatically in O(M)!
        for _ in 0..16 {
            for k in 0..self.contacts.len() {
                let c = self.contacts[k];
                let _tx = -c.ny;
                let _ty = c.nx;

                let (vn, _) = rel_vel(bodies, &c);
                let eff_wn = c.w_nn + c.reg_n;
                let d_ln = -(vn - c.bias_vn) / eff_wn;
                let next_ln = (c.lambda_n + d_ln).max(0.0);
                let act_n = next_ln - c.lambda_n;
                if act_n.abs() > 1e-12 {
                    self.contacts[k].lambda_n = next_ln;
                    apply_impulse(bodies, &self.contacts[k], act_n, 0.0);
                }

                // Non-associated Coulomb disk projection |lambda_t| <= mu * lambda_n
                let (_, vt) = rel_vel(bodies, &self.contacts[k]);
                let eff_wt = c.w_tt + c.reg_t;
                let max_t = self.contacts[k].mu * self.contacts[k].lambda_n;
                let next_lt = (self.contacts[k].lambda_t - vt / eff_wt).clamp(-max_t, max_t);
                let act_t = next_lt - self.contacts[k].lambda_t;
                if act_t.abs() > 1e-12 {
                    self.contacts[k].lambda_t = next_lt;
                    apply_impulse(bodies, &self.contacts[k], 0.0, act_t);
                }
            }
        }

        // Refresh warmstart cache for persistent next-step convergence
        self.warmstart.clear();
        for c in &self.contacts {
            if c.lambda_n > 1e-5 {
                self.warmstart.insert(c.key, (c.lambda_n, c.lambda_t));
            }
        }

        // The penetration belongs to the pose at detection. Each projection on either
        // body changes the remaining gap for every point of every touching manifold.
        self.contact_origins.clear();
        self.contact_origins
            .extend(bodies.iter().map(|b| [b.x, b.y]));
        for _ in 0..4 {
            for c in &self.contacts {
                if c.penetration <= 0.0005 {
                    continue;
                }
                let idx_a = c.idx_a;
                let idx_b = c.idx_b;
                let moved = |i: usize| {
                    (bodies[i].x - self.contact_origins[i][0]) * c.nx
                        + (bodies[i].y - self.contact_origins[i][1]) * c.ny
                };
                let (moved_b, inv_mb) = if idx_b < n_b {
                    (moved(idx_b), bodies[idx_b].inv_mass)
                } else {
                    (0.0, 0.0)
                };
                let remaining = c.penetration - (moved(idx_a) - moved_b);
                let tot = bodies[idx_a].inv_mass + inv_mb;
                if remaining <= 0.0005 || tot <= 1e-12 {
                    continue;
                }
                let corr = (remaining * 0.42).min(0.025);
                bodies[idx_a].x += c.nx * corr * (bodies[idx_a].inv_mass / tot);
                bodies[idx_a].y += c.ny * corr * (bodies[idx_a].inv_mass / tot);
                if idx_b < n_b {
                    bodies[idx_b].x -= c.nx * corr * (inv_mb / tot);
                    bodies[idx_b].y -= c.ny * corr * (inv_mb / tot);
                }
            }
        }
        // Final strict room/AABB hard clamp backup
        for b in bodies.iter_mut() {
            let r_min = b.half_wid.min(b.half_len).max(0.18);
            b.x = b.x.clamp(r_min + 0.04, room_w - r_min - 0.04);
            b.y = b.y.clamp(r_min + 0.04, room_d - r_min - 0.04);
        }

        let mut reports = vec![BodyContactReport::default(); n_b];
        for c in &self.contacts {
            let f_n = c.lambda_n / dt;
            let slip = c.lambda_t.abs();
            if c.impact_fraction > 0.0 && c.lambda_n > 0.0 {
                let jx = c.nx * c.lambda_n - c.ny * c.lambda_t;
                let jy = c.ny * c.lambda_n + c.nx * c.lambda_t;
                for (i, sign, ax, ay) in [
                    (c.idx_a, 1.0, c.arm_ax, c.arm_ay),
                    (c.idx_b, -1.0, c.arm_bx, c.arm_by),
                ] {
                    if let Some(body) = bodies.get(i) {
                        reports[i].timed_impulses.push(TimedImpulse {
                            fraction: c.impact_fraction,
                            dv: [sign * jx * body.inv_mass, sign * jy * body.inv_mass],
                            dw: sign * (ax * jy - ay * jx) * body.inv_inertia,
                        });
                    }
                }
            }
            let ra = &mut reports[c.idx_a];
            ra.contact_count += 1;
            ra.slip_impulse_ns += slip;
            if f_n >= ra.max_force_n {
                ra.max_force_n = f_n;
                ra.has_contact_point = true;
                ra.contact_x_m = c.cx;
                ra.contact_y_m = c.cy;
            }
            if c.idx_b < n_b {
                let rb = &mut reports[c.idx_b];
                rb.contact_count += 1;
                rb.slip_impulse_ns += slip;
                if f_n >= rb.max_force_n {
                    rb.max_force_n = f_n;
                    rb.has_contact_point = true;
                    rb.contact_x_m = c.cx;
                    rb.contact_y_m = c.cy;
                }
            }
        }
        reports
    }

    fn push_peer_point(
        &mut self,
        bodies: &[ObbBody],
        ia: usize,
        ib: usize,
        slot: u8,
        p: PeerPoint,
        dt: f64,
    ) {
        let a = &bodies[ia];
        let b = &bodies[ib];
        let sign = if a.id < b.id { 1.0 } else { -1.0 };
        let nx = sign * p.normal_xy[0];
        let ny = sign * p.normal_xy[1];
        let [cx, cy] = p.xy;
        // The external link sweep locates the witness between the two free root
        // poses. Use that same centre at impact for the moment and the Jacobian.
        let arm = |body: &ObbBody| {
            if p.fraction == 0.0 {
                return (cx - body.x, cy - body.y);
            }
            let pose =
                crate::vehicle_dyn::se3_from_xyz_rpy(body.x, body.y, 0.0, 0.0, 0.0, body.yaw);
            let (free, _) = crate::advance_world_twist(pose, [body.vx, body.vy, body.omega], dt);
            let end = free.translation();
            (
                cx - body.x - p.fraction * (end.x - body.x),
                cy - body.y - p.fraction * (end.y - body.y),
            )
        };
        let (arm_ax, arm_ay) = arm(a);
        let (arm_bx, arm_by) = arm(b);
        let vx = a.vx - a.omega * arm_ay - b.vx + b.omega * arm_by;
        let vy = a.vy + a.omega * arm_ax - b.vy - b.omega * arm_bx;
        self.contacts.push(ContactPoint {
            key: ContactKey {
                a_id: a.id,
                b_kind_id: u64::from(b.id),
                slot,
                feature: Some(p.features),
            },
            idx_a: ia,
            idx_b: ib,
            cx,
            cy,
            nx,
            ny,
            penetration: p.penetration,
            mu: 0.42,
            arm_ax,
            arm_ay,
            arm_bx,
            arm_by,
            w_nn: 1.0,
            w_tt: 1.0,
            w_nt: 0.0,
            reg_n: 0.0,
            reg_t: 0.0,
            bias_vn: 0.0,
            lambda_n: 0.0,
            lambda_t: 0.0,
            impact_fraction: p.fraction,
            surface_velocity: [
                p.normal_speed - (vx * nx + vy * ny),
                p.tangent_speed - (-vx * ny + vy * nx),
            ],
        });
    }

    fn push_contact(&mut self, c: ContactPoint) {
        if c.penetration > 0.0 && c.penetration.is_finite() {
            self.contacts.push(c);
        }
    }

    fn collide_obb_walls(
        &mut self,
        bodies: &[ObbBody],
        idx: usize,
        room_w: f64,
        room_d: f64,
        mu: f64,
    ) {
        let b = &bodies[idx];
        let corners = obb_corners(b.x, b.y, b.yaw, b.half_len, b.half_wid);
        let mut slot_x0 = 0u8;
        let mut slot_x1 = 0u8;
        let mut slot_y0 = 0u8;
        let mut slot_y1 = 0u8;
        let margin = 0.04;
        for &[cx, cy] in &corners {
            if cx < margin && slot_x0 < 2 {
                self.push_contact(ContactPoint {
                    key: ContactKey {
                        a_id: b.id,
                        b_kind_id: 1_000_001,
                        slot: slot_x0,
                        feature: None,
                    },
                    idx_a: idx,
                    idx_b: usize::MAX,
                    cx,
                    cy,
                    nx: 1.0,
                    ny: 0.0,
                    penetration: margin - cx,
                    mu,
                    arm_ax: 0.0,
                    arm_ay: 0.0,
                    arm_bx: 0.0,
                    arm_by: 0.0,
                    w_nn: 1.0,
                    w_tt: 1.0,
                    w_nt: 0.0,
                    reg_n: 0.0,
                    reg_t: 0.0,
                    bias_vn: 0.0,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    surface_velocity: [0.0; 2],
                    impact_fraction: 0.0,
                });
                slot_x0 += 1;
            }
            if cx > room_w - margin && slot_x1 < 2 {
                self.push_contact(ContactPoint {
                    key: ContactKey {
                        a_id: b.id,
                        b_kind_id: 1_000_002,
                        slot: slot_x1,
                        feature: None,
                    },
                    idx_a: idx,
                    idx_b: usize::MAX,
                    cx,
                    cy,
                    nx: -1.0,
                    ny: 0.0,
                    penetration: cx - (room_w - margin),
                    mu,
                    arm_ax: 0.0,
                    arm_ay: 0.0,
                    arm_bx: 0.0,
                    arm_by: 0.0,
                    w_nn: 1.0,
                    w_tt: 1.0,
                    w_nt: 0.0,
                    reg_n: 0.0,
                    reg_t: 0.0,
                    bias_vn: 0.0,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    surface_velocity: [0.0; 2],
                    impact_fraction: 0.0,
                });
                slot_x1 += 1;
            }
            if cy < margin && slot_y0 < 2 {
                self.push_contact(ContactPoint {
                    key: ContactKey {
                        a_id: b.id,
                        b_kind_id: 1_000_003,
                        slot: slot_y0,
                        feature: None,
                    },
                    idx_a: idx,
                    idx_b: usize::MAX,
                    cx,
                    cy,
                    nx: 0.0,
                    ny: 1.0,
                    penetration: margin - cy,
                    mu,
                    arm_ax: 0.0,
                    arm_ay: 0.0,
                    arm_bx: 0.0,
                    arm_by: 0.0,
                    w_nn: 1.0,
                    w_tt: 1.0,
                    w_nt: 0.0,
                    reg_n: 0.0,
                    reg_t: 0.0,
                    bias_vn: 0.0,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    surface_velocity: [0.0; 2],
                    impact_fraction: 0.0,
                });
                slot_y0 += 1;
            }
            if cy > room_d - margin && slot_y1 < 2 {
                self.push_contact(ContactPoint {
                    key: ContactKey {
                        a_id: b.id,
                        b_kind_id: 1_000_004,
                        slot: slot_y1,
                        feature: None,
                    },
                    idx_a: idx,
                    idx_b: usize::MAX,
                    cx,
                    cy,
                    nx: 0.0,
                    ny: -1.0,
                    penetration: cy - (room_d - margin),
                    mu,
                    arm_ax: 0.0,
                    arm_ay: 0.0,
                    arm_bx: 0.0,
                    arm_by: 0.0,
                    w_nn: 1.0,
                    w_tt: 1.0,
                    w_nt: 0.0,
                    reg_n: 0.0,
                    reg_t: 0.0,
                    bias_vn: 0.0,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    surface_velocity: [0.0; 2],
                    impact_fraction: 0.0,
                });
                slot_y1 += 1;
            }
        }
    }

    fn collide_obb_aabb(&mut self, bodies: &[ObbBody], idx: usize, obs: StaticAabb) {
        let a = &bodies[idx];
        let b_cx = 0.5 * (obs.min_x + obs.max_x);
        let b_cy = 0.5 * (obs.min_y + obs.max_y);
        let b_hl = 0.5 * (obs.max_x - obs.min_x);
        let b_hw = 0.5 * (obs.max_y - obs.min_y);
        // Quick broadphase AABB reject before full 2-point SAT clipping
        let ra = a.half_len + a.half_wid;
        if (a.x - b_cx).abs() > ra + b_hl || (a.y - b_cy).abs() > ra + b_hw {
            return;
        }
        let dummy_b = ObbBody {
            id: obs.id,
            x: b_cx,
            y: b_cy,
            yaw: 0.0,
            vx: 0.0,
            vy: 0.0,
            omega: 0.0,
            inv_mass: 0.0,
            inv_inertia: 0.0,
            half_len: b_hl,
            half_wid: b_hw,
        };
        if let Some(ContactManifold {
            normal: [nx, ny],
            points: pts,
        }) = sat_clip_obbs(a, &dummy_b)
        {
            for (slot, &(cx, cy, pen)) in pts.iter().enumerate() {
                self.push_contact(ContactPoint {
                    key: ContactKey {
                        a_id: a.id,
                        b_kind_id: 2_000_000 + u64::from(obs.id),
                        slot: slot as u8,
                        feature: None,
                    },
                    idx_a: idx,
                    idx_b: usize::MAX,
                    cx,
                    cy,
                    nx,
                    ny,
                    penetration: pen,
                    mu: obs.mu,
                    arm_ax: 0.0,
                    arm_ay: 0.0,
                    arm_bx: 0.0,
                    arm_by: 0.0,
                    w_nn: 1.0,
                    w_tt: 1.0,
                    w_nt: 0.0,
                    reg_n: 0.0,
                    reg_t: 0.0,
                    bias_vn: 0.0,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    surface_velocity: [0.0; 2],
                    impact_fraction: 0.0,
                });
            }
        }
    }

    fn collide_obb_obb(&mut self, bodies: &[ObbBody], idx_a: usize, idx_b: usize, mu: f64) {
        let a = &bodies[idx_a];
        let b = &bodies[idx_b];
        let max_d = (a.half_len.hypot(a.half_wid)) + (b.half_len.hypot(b.half_wid));
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        if dx * dx + dy * dy > max_d * max_d {
            return;
        }
        let outline_a = self.peer_footprints.get(&a.id);
        let outline_b = self.peer_footprints.get(&b.id);
        let manifold = if outline_a.is_some() || outline_b.is_some() {
            let pa = world_footprint(a, outline_a.map(Vec::as_slice));
            let pb = world_footprint(b, outline_b.map(Vec::as_slice));
            convex_footprint_contact(&pa, &pb)
        } else {
            sat_clip_obbs(a, b)
        };
        if let Some(ContactManifold {
            normal: [nx, ny],
            points: pts,
        }) = manifold
        {
            for (slot, &(cx, cy, pen)) in pts.iter().enumerate() {
                self.push_contact(ContactPoint {
                    key: ContactKey {
                        a_id: a.id,
                        b_kind_id: u64::from(b.id),
                        slot: slot as u8,
                        feature: None,
                    },
                    idx_a,
                    idx_b,
                    cx,
                    cy,
                    nx,
                    ny,
                    penetration: pen,
                    mu,
                    arm_ax: 0.0,
                    arm_ay: 0.0,
                    arm_bx: 0.0,
                    arm_by: 0.0,
                    w_nn: 1.0,
                    w_tt: 1.0,
                    w_nt: 0.0,
                    reg_n: 0.0,
                    reg_t: 0.0,
                    bias_vn: 0.0,
                    lambda_n: 0.0,
                    lambda_t: 0.0,
                    surface_velocity: [0.0; 2],
                    impact_fraction: 0.0,
                });
            }
        }
    }
}

fn rel_vel(bodies: &[ObbBody], c: &ContactPoint) -> (f64, f64) {
    let a = &bodies[c.idx_a];
    let vax = a.vx - a.omega * c.arm_ay;
    let vay = a.vy + a.omega * c.arm_ax;
    let (vbx, vby) = if c.idx_b < bodies.len() {
        let b = &bodies[c.idx_b];
        (b.vx - b.omega * c.arm_by, b.vy + b.omega * c.arm_bx)
    } else {
        (0.0, 0.0)
    };
    let rvx = vax - vbx;
    let rvy = vay - vby;
    let tx = -c.ny;
    let ty = c.nx;
    (
        rvx * c.nx + rvy * c.ny + c.surface_velocity[0],
        rvx * tx + rvy * ty + c.surface_velocity[1],
    )
}

fn apply_impulse(bodies: &mut [ObbBody], c: &ContactPoint, d_ln: f64, d_lt: f64) {
    let tx = -c.ny;
    let ty = c.nx;
    let jx = c.nx * d_ln + tx * d_lt;
    let jy = c.ny * d_ln + ty * d_lt;
    {
        let a = &mut bodies[c.idx_a];
        a.vx += jx * a.inv_mass;
        a.vy += jy * a.inv_mass;
        a.omega += (c.arm_ax * jy - c.arm_ay * jx) * a.inv_inertia;
    }
    if c.idx_b < bodies.len() {
        let b = &mut bodies[c.idx_b];
        b.vx -= jx * b.inv_mass;
        b.vy -= jy * b.inv_mass;
        b.omega -= (c.arm_bx * jy - c.arm_by * jx) * b.inv_inertia;
    }
}

#[must_use]
pub fn obb_corners(x: f64, y: f64, yaw: f64, hl: f64, hw: f64) -> [[f64; 2]; 4] {
    let c = yaw.cos();
    let s = yaw.sin();
    let ux = c * hl;
    let uy = s * hl;
    let vx = -s * hw;
    let vy = c * hw;
    [
        [x + ux + vx, y + uy + vy],
        [x - ux + vx, y - uy + vy],
        [x - ux - vx, y - uy - vy],
        [x + ux - vx, y + uy - vy],
    ]
}

struct ContactManifold {
    normal: [f64; 2],
    points: Vec<(f64, f64, f64)>,
}

fn world_footprint(body: &ObbBody, outline: Option<&[[f64; 2]]>) -> Vec<[f64; 2]> {
    let l = body.half_len;
    let w = body.half_wid;
    let corners = [[l, w], [-l, w], [-l, -w], [l, -w]];
    let (s, c) = body.yaw.sin_cos();
    outline
        .unwrap_or(&corners)
        .iter()
        .map(|&[x, y]| [body.x + c * x - s * y, body.y + s * x + c * y])
        .collect()
}

#[derive(Clone, Copy)]
struct PolygonFace {
    index: usize,
    normal: [f64; 2],
    separation: f64,
}

fn outward_normal(a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    (len > 1e-9).then(|| [dy / len, -dx / len])
}

fn separating_face(a: &[[f64; 2]], b: &[[f64; 2]]) -> Option<PolygonFace> {
    let mut best: Option<PolygonFace> = None;
    for (i, &p) in a.iter().enumerate() {
        let Some(normal) = outward_normal(p, a[(i + 1) % a.len()]) else {
            continue;
        };
        let separation = b
            .iter()
            .map(|q| (q[0] - p[0]) * normal[0] + (q[1] - p[1]) * normal[1])
            .fold(f64::INFINITY, f64::min);
        if separation >= 0.0 {
            return None;
        }
        if best.is_none_or(|f| separation > f.separation) {
            best = Some(PolygonFace {
                index: i,
                normal,
                separation,
            });
        }
    }
    best
}

/// Polytope SAT and incident-edge clipping. The PGS consumes the same contact wrench
/// and lever arms as for an OBB after the actual articulated outline reaches its peer.
fn convex_footprint_contact(a: &[[f64; 2]], b: &[[f64; 2]]) -> Option<ContactManifold> {
    let fa = separating_face(a, b)?;
    let fb = separating_face(b, a)?;
    let (reference, incident, face, sign) = if fa.separation >= fb.separation {
        (a, b, fa, -1.0)
    } else {
        (b, a, fb, 1.0)
    };
    let [nx, ny] = face.normal;
    let p = reference[face.index];
    let q = reference[(face.index + 1) % reference.len()];
    let length = (q[0] - p[0]).hypot(q[1] - p[1]);
    let tangent_projection = |v: [f64; 2]| (v[0] - p[0]) * -ny + (v[1] - p[1]) * nx;
    let incident_edge = incident
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| {
            let next = incident[(i + 1) % incident.len()];
            outward_normal(v, next).map(|n| (i, n[0] * nx + n[1] * ny))
        })
        .min_by(|u, v| u.1.total_cmp(&v.1))?
        .0;
    let e = incident[incident_edge];
    let f = incident[(incident_edge + 1) % incident.len()];
    let clipped = clip_segment_interval(
        e,
        tangent_projection(e),
        f,
        tangent_projection(f),
        0.0,
        length,
    );
    let points: Vec<_> = clipped
        .into_iter()
        .filter_map(|v| {
            let depth = -(v[0] - p[0]) * nx - (v[1] - p[1]) * ny;
            (depth >= -1e-9).then_some((v[0], v[1], depth.max(1e-6)))
        })
        .collect();
    (!points.is_empty()).then_some(ContactManifold {
        normal: [sign * nx, sign * ny],
        points,
    })
}

/// 2D Separating Axis Theorem + Sutherland-Hodgman incident-edge clipping returning up to 2 contacts.
/// Returned normal `(nx, ny)` pushes `a` away from `b` (`B -> A`).
fn sat_clip_obbs(a: &ObbBody, b: &ObbBody) -> Option<ContactManifold> {
    let ca = a.yaw.cos();
    let sa = a.yaw.sin();
    let cb = b.yaw.cos();
    let sb = b.yaw.sin();

    let axes_a = [[ca, sa], [-sa, ca]];
    let axes_b = [[cb, sb], [-sb, cb]];
    let candidates = [
        (axes_a[0], 0usize),
        (axes_a[1], 1usize),
        (axes_b[0], 2usize),
        (axes_b[1], 3usize),
    ];

    let dx = a.x - b.x;
    let dy = a.y - b.y;

    let mut min_pen = f64::INFINITY;
    let mut best_axis = [1.0, 0.0];
    let mut best_id = 0usize;

    for (axis, id) in candidates {
        let proj_a = (axis[0] * axes_a[0][0] + axis[1] * axes_a[0][1]).abs() * a.half_len
            + (axis[0] * axes_a[1][0] + axis[1] * axes_a[1][1]).abs() * a.half_wid;
        let proj_b = (axis[0] * axes_b[0][0] + axis[1] * axes_b[0][1]).abs() * b.half_len
            + (axis[0] * axes_b[1][0] + axis[1] * axes_b[1][1]).abs() * b.half_wid;
        let center_dist = dx * axis[0] + dy * axis[1];
        let pen = proj_a + proj_b - center_dist.abs();
        if pen <= 0.0 {
            return None;
        }
        if pen < min_pen {
            min_pen = pen;
            let sign = if center_dist >= 0.0 { 1.0 } else { -1.0 };
            best_axis = [axis[0] * sign, axis[1] * sign];
            best_id = id;
        }
    }

    // Identify reference box vs incident box; ref_normal points out of reference box toward incident box
    let (ref_body, inc_body, ref_out_nx, ref_out_ny, flip_to_b_to_a) = if best_id < 2 {
        // Best axis is an axis of A; best_axis points from B -> A, so from A -> B is -best_axis
        (a, b, -best_axis[0], -best_axis[1], -1.0)
    } else {
        // Best axis is an axis of B; best_axis points from B -> A cleanly
        (b, a, best_axis[0], best_axis[1], 1.0)
    };

    let (ref_c, ref_s) = (ref_body.yaw.cos(), ref_body.yaw.sin());
    let ref_u = [ref_c, ref_s];
    let ref_v = [-ref_s, ref_c];
    // Determine which face of reference OBB faces `(ref_out_nx, ref_out_ny)`
    let dot_u = ref_out_nx * ref_u[0] + ref_out_ny * ref_u[1];
    let dot_v = ref_out_nx * ref_v[0] + ref_out_ny * ref_v[1];

    let (face_n, face_t, face_half_t, face_depth_half) = if dot_u.abs() >= dot_v.abs() {
        let sg = if dot_u >= 0.0 { 1.0 } else { -1.0 };
        (
            [ref_u[0] * sg, ref_u[1] * sg],
            [-ref_u[1] * sg, ref_u[0] * sg],
            ref_body.half_wid,
            ref_body.half_len,
        )
    } else {
        let sg = if dot_v >= 0.0 { 1.0 } else { -1.0 };
        (
            [ref_v[0] * sg, ref_v[1] * sg],
            [-ref_v[1] * sg, ref_v[0] * sg],
            ref_body.half_len,
            ref_body.half_wid,
        )
    };

    let ref_face_cx = ref_body.x + face_n[0] * face_depth_half;
    let ref_face_cy = ref_body.y + face_n[1] * face_depth_half;

    // Incident edge is the edge of `inc_body` whose outward normal is most anti-parallel to `face_n`
    let (inc_c, inc_s) = (inc_body.yaw.cos(), inc_body.yaw.sin());
    let inc_u = [inc_c, inc_s];
    let inc_v = [-inc_s, inc_c];
    let du = face_n[0] * inc_u[0] + face_n[1] * inc_u[1];
    let dv = face_n[0] * inc_v[0] + face_n[1] * inc_v[1];

    let (inc_p1, inc_p2) = if du.abs() >= dv.abs() {
        let sg = if du > 0.0 { -1.0 } else { 1.0 };
        let ex = inc_body.x + inc_u[0] * sg * inc_body.half_len;
        let ey = inc_body.y + inc_u[1] * sg * inc_body.half_len;
        (
            [
                ex + inc_v[0] * inc_body.half_wid,
                ey + inc_v[1] * inc_body.half_wid,
            ],
            [
                ex - inc_v[0] * inc_body.half_wid,
                ey - inc_v[1] * inc_body.half_wid,
            ],
        )
    } else {
        let sg = if dv > 0.0 { -1.0 } else { 1.0 };
        let ex = inc_body.x + inc_v[0] * sg * inc_body.half_wid;
        let ey = inc_body.y + inc_v[1] * sg * inc_body.half_wid;
        (
            [
                ex + inc_u[0] * inc_body.half_len,
                ey + inc_u[1] * inc_body.half_len,
            ],
            [
                ex - inc_u[0] * inc_body.half_len,
                ey - inc_u[1] * inc_body.half_len,
            ],
        )
    };

    // Clip incident segment [inc_p1, inc_p2] against the two side planes along `face_t` in [-face_half_t, +face_half_t]
    let t1 = (inc_p1[0] - ref_face_cx) * face_t[0] + (inc_p1[1] - ref_face_cy) * face_t[1];
    let t2 = (inc_p2[0] - ref_face_cx) * face_t[0] + (inc_p2[1] - ref_face_cy) * face_t[1];
    let mut clipped = clip_segment_interval(inc_p1, t1, inc_p2, t2, -face_half_t, face_half_t);
    if clipped.is_empty() {
        clipped.push(inc_p1);
    }

    let mut out = Vec::with_capacity(2);
    for [px, py] in clipped {
        // Depth behind reference face along -face_n
        let sep = (px - ref_face_cx) * face_n[0] + (py - ref_face_cy) * face_n[1];
        if sep <= 1e-6 {
            let pen = (-sep).max(1e-5);
            out.push((px, py, pen));
        }
    }
    if out.is_empty() {
        // Fallback single deepest witness point
        out.push((0.5 * (a.x + b.x), 0.5 * (a.y + b.y), min_pen));
    }
    Some(ContactManifold {
        normal: [face_n[0] * flip_to_b_to_a, face_n[1] * flip_to_b_to_a],
        points: out,
    })
}

fn clip_segment_interval(
    p1: [f64; 2],
    t1: f64,
    p2: [f64; 2],
    t2: f64,
    t_min: f64,
    t_max: f64,
) -> Vec<[f64; 2]> {
    let mut out = Vec::with_capacity(2);
    if (t1 < t_min && t2 < t_min) || (t1 > t_max && t2 > t_max) {
        return out;
    }
    let dt = t2 - t1;
    let mut s0 = 0.0_f64;
    let mut s1 = 1.0_f64;
    if dt.abs() > 1e-12 {
        let u_min = (t_min - t1) / dt;
        let u_max = (t_max - t1) / dt;
        let lo = u_min.min(u_max);
        let hi = u_min.max(u_max);
        s0 = s0.max(lo);
        s1 = s1.min(hi);
    }
    if s0 <= s1 {
        out.push([p1[0] + s0 * (p2[0] - p1[0]), p1[1] + s0 * (p2[1] - p1[1])]);
        if (s1 - s0).abs() > 1e-6 {
            out.push([p1[0] + s1 * (p2[0] - p1[0]), p1[1] + s1 * (p2[1] - p1[1])]);
        }
    }
    out
}
