//! Host computations for the construction registry. These synthetic observations
//! leave device comparisons and registered negative controls to the owning suites.
use std::f64::consts::{FRAC_2_PI, PI, TAU};

use frob_conformance::{
    compendium::{
        d1, d3,
        d5::MatQ,
        rat::{
            Mat3, Rat, Vec3, cross3, dot3, hat3, mat3_det, mat3_eye, mat3_scale, mat3_transpose,
            mat6_eye, mat6_from_blocks, r, ri, vec3_add, vec3_scale, vec3_sub, vec3_zero,
        },
    },
    tiers::{Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::{evidence::DetClass, testkit::CmpOp};
use frob_lie::{LieError, So3, So3Ops, So3Tangent};

#[path = "construction_holonomy.rs"]
mod holonomy;
#[path = "construction_inverse.rs"]
mod inverse;
#[path = "construction_symmetry.rs"]
mod symmetry;

fn exact(name: &str, observed: String, expected: &str) -> Outcome {
    if observed != expected {
        return Outcome::fail(format!("{name} observed {observed}, expected {expected}"));
    }
    Outcome::Pass {
        measured: Some(Measured::exact(name, observed, "exact", expected)),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

fn residual(name: &str, error: f64, unit: &str, tolerance: f64) -> Outcome {
    if !error.is_finite() || error < 0. || error > tolerance {
        return Outcome::fail(format!(
            "{name} error {error:e} {unit}, limit {tolerance:e}"
        ));
    }
    Outcome::Pass {
        measured: Some(Measured::bounded(
            name,
            format!("{error:e}"),
            unit,
            CmpOp::Le,
            format!("{tolerance:e}"),
            true,
        )),
        determinism: Some(DetClass::D3Tolerance),
        synthetic: true,
    }
}

fn inertia_round_trip(_: &mut Ctx) -> Outcome {
    // Nonzero products of inertia and first moments expose block/sign mistakes.
    let mass = ri(2);
    let com = [r(1, 3), r(-1, 4), r(1, 5)];
    let inertia = [
        [ri(5), r(1, 3), ri(0)],
        [r(1, 3), ri(4), r(-1, 7)],
        [ri(0), r(-1, 7), ri(3)],
    ];
    let p = d1::pseudo_inertia_from_rotational(&mass, &com, &inertia);
    let bad = d1::pseudo_inertia_from_rotational(&mass, &vec3_zero(), &d1::mat3_diag_int(1, 1, 3));
    let sigma: Mat3 = std::array::from_fn(|i| std::array::from_fn(|j| p[i][j].clone()));
    let hat = hat3(&std::array::from_fn(|i| p[i][3].clone()));
    let spatial = mat6_from_blocks(
        &d1::rotational_inertia_from_sigma(&sigma),
        &hat,
        &mat3_transpose(&hat),
        &mat3_scale(&p[3][3], &mat3_eye()),
    );
    let m = &spatial[3][3];
    let center = [&spatial[2][4] / m, &spatial[0][5] / m, &spatial[1][3] / m];
    let recovered: Mat3 = std::array::from_fn(|i| std::array::from_fn(|j| spatial[i][j].clone()));
    if recovered != inertia
        || center != com
        || m != &mass
        || d1::pseudo_inertia_from_rotational(m, &center, &recovered) != p
        || !d1::pseudo_inertia_is_consistent(&p)
        || d1::pseudo_inertia_is_consistent(&bad)
    {
        return Outcome::fail("pseudo-inertia round trip or triangle violation");
    }
    let trace = (0..3).map(|i| sigma[i][i].to_f64()).sum::<f64>();
    let mut delta = 0.;
    let mut norm = 0.;
    for (i, row) in inertia.iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            let ij = if i == j { trace } else { 0. } - sigma[i][j].to_f64();
            delta += (ij - x.to_f64()).powi(2);
            norm += x.to_f64().powi(2);
        }
    }
    residual(
        "inertia round trip",
        (delta / norm).sqrt(),
        "relative",
        1e-12,
    )
}

fn support(moment: Rat, expected: &str) -> Outcome {
    let i = mat3_scale(&moment, &mat3_eye());
    let o = vec3_zero();
    let m = ri(1);
    let positive =
        d1::pseudo_inertia_is_consistent(&d1::pseudo_inertia_from_rotational(&m, &o, &i));
    let lhs = d1::mass_support_lhs(&o, &o, &m, &i);
    let fits = d1::mass_support_holds(&o, &o, &m, &i, &r(1, 10));
    exact(
        "positive, support lhs (m²), fits",
        format!("{positive},{lhs},{fits}"),
        expected,
    )
}

fn enclosure(_: &mut Ctx) -> Outcome {
    let (x, y, z, rho) = (r(2, 5), r(3, 10), r(1, 5), ri(2700));
    let solid = d1::solid_box_pseudo_inertia(&x, &y, &z, &rho);
    let shell = d1::box_shell_pseudo_inertia(&x, &y, &z, &r(1, 400), &rho);
    if !d1::pseudo_inertia_is_consistent(&shell) {
        return Outcome::fail("nonphysical box shell");
    }
    let (full, thin) = (&solid[3][3], &shell[3][3]);
    let ratio = full / thin;
    if !(r(375, 20)..r(377, 20)).contains(&ratio) {
        return Outcome::fail(format!("mass ratio {ratio} does not round to 18.8"));
    }
    exact(
        "solid and shell kg",
        format!("{full},{thin}"),
        "324/5,275967/80000",
    )
}

fn kinetic_energy(_: &mut Ctx) -> Outcome {
    // Unit links with unit point masses at elbow and tool, q1 = 0.
    // Compare the Cartesian energy with the closed-form joint mass matrix.
    let (c, s) = (r(3, 5), r(4, 5));
    let (u, v) = (r(2, 3), r(-1, 4));
    let tool = [-&s * (&u + &v), &u + &(&c * &(&u + &v)), ri(0)];
    let twice_energy = &u * &u + dot3(&tool, &tool);
    let mass = MatQ::from_rows(vec![
        vec![ri(3) + ri(2) * c.clone(), &ri(1) + &c],
        vec![&ri(1) + &c, ri(1)],
    ]);
    let momentum = mass.mul_vec(&[u.clone(), v.clone()]);
    let mdot = MatQ::from_ints(&[&[2, 1], &[1, 0]]).scale(&(-(&s * &v)));
    let coriolis = MatQ::from_rows(vec![
        vec![-(&s * &v), -&s * (&u + &v)],
        vec![&s * &u, ri(0)],
    ]);
    let skew = mdot.sub(&coriolis.scale(&ri(2)));
    if &u * &momentum[0] + &v * &momentum[1] != twice_energy
        || !skew.add(&skew.transpose()).is_zero()
        || mdot.is_zero()
    {
        return Outcome::fail(format!("energy or skew identity failed at {skew:?}"));
    }
    let (u, v, c, s) = (u.to_f64(), v.to_f64(), c.to_f64(), s.to_f64());
    let cart = u * u + (s * (u + v)).powi(2) + (u + c * (u + v)).powi(2);
    let joint = (3. + 2. * c) * u * u + 2. * (1. + c) * u * v + v * v;
    let cross = -2. * s * v - 2. * (-s * (u + v) + s * u);
    residual(
        "energy and symmetric part of Mdot-2C",
        ((joint - cart) / cart).hypot(cross / (s * v)),
        "relative",
        1e-10,
    )
}

fn arm(_: &mut Ctx) -> Outcome {
    let z = [ri(0), ri(0), ri(1)];
    let screws = [
        d1::RevoluteScrew::from_axis_point(z.clone(), &vec3_zero()),
        d1::RevoluteScrew::from_axis_point(z, &[r(2, 5), ri(0), ri(0)]),
    ];
    let angles = [(ri(1), ri(0)), (ri(0), ri(1))];
    let home = d1::Pose::new(mat3_eye(), [r(7, 10), ri(0), ri(0)]);
    let point = d1::poe_forward_kinematics(&screws, &angles, &home).p;
    let space = d1::poe_space_jacobian(&screws, &angles);
    let j = d1::space_jacobian_to_point_velocity(&space, &point);
    let force = [ri(10), ri(0), ri(0)];
    let rates = [r(1, 5), r(-1, 10)];
    let tau = j.iter().map(|col| dot3(col, &force)).collect::<Vec<_>>();
    let velocity = vec3_add(&vec3_scale(&rates[0], &j[0]), &vec3_scale(&rates[1], &j[1]));
    let joint_power = &tau[0] * &rates[0] + &tau[1] * &rates[1];
    let point_power = dot3(&force, &velocity);
    if point != [r(2, 5), r(3, 10), ri(0)]
        || j != [[r(-3, 10), r(2, 5), ri(0)], [r(-3, 10), ri(0), ri(0)]]
        || tau != [ri(-3), ri(-3)]
        || velocity != [r(-3, 100), r(2, 25), ri(0)]
    {
        return Outcome::fail(format!(
            "p={point:?} J columns={j:?} torques={tau:?} velocity={velocity:?}"
        ));
    }
    exact(
        "joint and point power (W)",
        format!("{joint_power},{point_power}"),
        "-3/10,-3/10",
    )
}

fn virtual_work(_: &mut Ctx) -> Outcome {
    let p = [ri(2), ri(-1), ri(3)];
    let force = [ri(3), ri(4), ri(-2)];
    let screw = d1::Twist::new([ri(1), ri(2), ri(-1)], [ri(2), ri(-3), ri(4)]);
    let wrench = d1::Wrench::new(cross3(&p, &force), force);
    let velocity = d1::space_jacobian_to_point_velocity(std::slice::from_ref(&screw), &p);
    let point_power = dot3(&velocity[0], &wrench.f);
    let screw_power = d1::power_pairing(&wrench, &screw);
    if dot3(&screw.v, &wrench.f) == point_power {
        return Outcome::fail("omitting angular velocity left power unchanged");
    }
    exact(
        "point and screw power",
        format!("{point_power},{screw_power}"),
        "-9,-9",
    )
}

fn eliminate_axis(_: &mut Ctx) -> Outcome {
    let identity = MatQ::eye(6);
    let axis = MatQ::from_rows(vec![identity.data[0].clone()]).transpose();
    let reduced = identity.sub(&axis.mul(&axis.transpose()));
    if reduced != reduced.transpose()
        || reduced.mul(&reduced) != reduced
        || !reduced.mul(&axis).is_zero()
    {
        return Outcome::fail(
            "attachment reduction is not an orthogonal projector onto the free-axis complement",
        );
    }
    exact("reduced inertia rank", reduced.rank().to_string(), "5")
}

fn contact(_: &mut Ctx) -> Outcome {
    let mu = r(1, 2);
    let mut worst = 0;
    for n in [-6, -4, 1, 5, 10, 12] {
        let x = d3::Cone3::new(ri(n), ri(3), ri(4));
        // On the unit cone, clipping the two eigenvalues must give the
        // Euclidean projection. Scaling the normal would change this metric
        // for the non-unit coefficient checked separately below.
        let spin = d3::SpinFactor::new(x.n.clone(), x.t.clone());
        let Some((lo, hi)) = d3::jordan_eigenvalues_exact(&spin) else {
            return Outcome::fail("missing rational spectrum for a 3-4-5 tangent");
        };
        let square = d3::jordan_square(&spin);
        if !d3::jordan_in_cone_exact(&square)
            || square.x0 != x.norm_sq()
            || square.xbar != [ri(6 * n), ri(8 * n)]
        {
            return Outcome::fail(format!("spin square {spin:?} -> {square:?}"));
        }
        let (a, b) = (lo.max(ri(0)), hi.max(ri(0)));
        let delta = &b - &a;
        let spectral = d3::Cone3::new((&a + &b) * r(1, 2), &delta * &r(3, 10), &delta * &r(2, 5));
        if d3::project_friction_cone_rational(&x, &ri(1)).as_ref() != Some(&spectral) {
            return Outcome::fail(format!(
                "unit cone spectral projection {x:?} -> {spectral:?}"
            ));
        }
        let Some(p) = d3::project_friction_cone_rational(&x, &mu) else {
            return Outcome::fail("projection failed on a rational-norm input");
        };
        let dual = p.sub(&x);
        if !d3::in_friction_cone_exact(&p, &mu)
            || !d3::in_dual_friction_cone_exact(&dual, &mu)
            || !p.dot(&dual).is_zero()
            || d3::project_friction_cone_rational(&p, &mu).as_ref() != Some(&p)
        {
            return Outcome::fail(format!("Moreau decomposition {x:?} -> {p:?}"));
        }
        let (normal, t) = d3::project_friction_cone_f64(x.n.to_f64(), [3., 4.], mu.to_f64());
        for (value, truth) in [(normal, &p.n), (t[0], &p.t[0]), (t[1], &p.t[1])] {
            if !value.is_finite() {
                return Outcome::fail("nonfinite cone projection");
            }
            worst = worst.max(value.to_bits().abs_diff(truth.to_f64().to_bits()));
        }
    }
    // Recover the contact Hessian by applying the linear gradient to basis
    // vectors. Check all principal minors, including the rank-one limit.
    let j = [ri(2), ri(-1), ri(3)];
    let psd = |k: Rat| {
        let h: Mat3 = mat3_eye().map(|e| {
            d3::fast_tier_quadratic_gradient(
                &frob_conformance::compendium::rat::mat3_zero(),
                &vec3_zero(),
                &j,
                &k,
                &e,
            )
        });
        h == mat3_transpose(&h)
            && !mat3_det(&h).is_neg()
            && (0..3).all(|a| {
                !h[a][a].is_neg() && (0..a).all(|b| &h[a][a] * &h[b][b] >= &h[a][b] * &h[b][a])
            })
    };
    if !psd(ri(0)) || !psd(ri(3)) || psd(ri(-1)) {
        return Outcome::fail("contact curvature sign");
    }
    residual("friction cone projection", worst as f64, "ulp", 64.)
}

fn diagonal_traction(_: &mut Ctx) -> Outcome {
    let corner = d3::Cone3::new(ri(1), ri(1), ri(1));
    let limit = ri(1);
    let diagonal = corner.tangent_norm_sq();
    let axial = r(6, 5).powu(2);
    let flips = limit < axial && axial < diagonal;
    let observed = (
        d3::in_friction_box_exact(&corner, &limit),
        d3::in_friction_cone_exact(&corner, &limit),
        flips,
    );
    exact(
        "diagonal squared, box, cone, conditional",
        format!("{diagonal},{observed:?}"),
        "2,(true, false, true)",
    )
}

fn fixed_contact(_: &mut Ctx) -> Outcome {
    // A=3I. Round the computed solution and the explicit residual to
    // binary32, then account for their exact values independently in Q.
    let x = 1_f32 / 3.;
    let residual = 1_f32 - 3. * x;
    // 1/3 lies in [2^-2, 2^-1), so the significand has weight 2^-25.
    let significand = (x.to_bits() & 0x7f_ffff) | (1 << 23);
    let rounded = r(i64::from(significand), 1 << 25);
    let error = (&rounded - &r(1, 3)).abs();
    let gamma = r(2, (1 << 24) - 2);
    let bound = gamma * (ri(3) * rounded + ri(1)) / ri(3);
    if residual != 0. || !error.is_pos() || error > bound {
        return Outcome::fail(format!(
            "binary32 residual {residual}, error {error}, bound {bound}"
        ));
    }
    // The base solution is strictly inside the cone. A boundary tie
    // needs the full solve as much as a change to sliding or open.
    let mut rerouted = 0;
    for (b, t, expected) in [(2, 1, false), (1, 1, true), (1, 2, true), (-2, 1, true)] {
        let trial = d3::Cone3::new(r(b, 3), r(t, 3), ri(0));
        let guard = !d3::in_friction_cone_exact(&trial, &ri(1))
            || trial.tangent_norm_sq() == trial.n.powu(2);
        if guard != expected {
            return Outcome::fail(format!("wrong reuse route for {trial:?}"));
        }
        rerouted += usize::from(guard);
    }
    exact(
        "error and rerouted columns",
        format!("{error},{rerouted}"),
        "1/100663296,3",
    )
}

// At the origin of chained coordinates, X=e1+x2 e3+x3 e4+... and
// Y=e2. Each successive bracket [X,V] with constant V is -DX V.
fn growth(dimension: usize) -> Vec<usize> {
    let axes = MatQ::eye(dimension);
    let mut dx = MatQ::zero(dimension, dimension);
    for i in 2..dimension {
        dx.data[i][i - 1] = ri(-1);
    }
    let mut fields = axes.data[..2].to_vec();
    let mut ranks = Vec::new();
    loop {
        let rank = MatQ::from_rows(fields.clone()).rank();
        if ranks.last() == Some(&rank) {
            break;
        }
        ranks.push(rank);
        if rank == dimension {
            break;
        }
        fields.push(dx.mul_vec(&fields[fields.len() - 1]));
    }
    ranks
}

fn rolling(_: &mut Ctx) -> Outcome {
    use d3::VehicleKinematics::{CarLike, CarWithTrailer, DifferentialDrive, Omnidirectional};
    let vectors = [growth(3), growth(4), growth(5), vec![MatQ::eye(3).rank()]];
    for (kind, computed) in [DifferentialDrive, CarLike, CarWithTrailer, Omnidirectional]
        .into_iter()
        .zip(&vectors)
    {
        if d3::growth_vector(kind) != computed.as_slice() {
            return Outcome::fail(format!("{kind:?} bracket ranks {computed:?}"));
        }
    }
    exact(
        "bracket ranks",
        format!("{vectors:?}"),
        "[[2, 3], [2, 3, 4], [2, 3, 4, 5], [3]]",
    )
}

fn chord(_: &mut Ctx) -> Outcome {
    let (x, y) = d1::constant_twist_chord(1., PI, 1., 0.);
    residual(
        "half-turn chord",
        x.hypot(y - FRAC_2_PI),
        "m",
        4.440_892_098_500_626e-16,
    )
}

fn subdivide(_: &mut Ctx) -> Outcome {
    let mut worst: f64 = 0.;
    let right = 1. + 6e-13;
    for (heading, speed, omega) in [
        (0., 1., 0.),
        (32., (1. + right) / 2., (right - 1.) / 0.5),
        (PI - 0.1, 1., 1.),
        (-PI + 0.1, 1., -1.),
        (32., 1., PI),
    ] {
        let (x, y) = d1::constant_twist_chord(speed, omega, 1., heading);
        let mut sum = (0., 0.);
        for i in 0..400 {
            let angle = (heading + omega * f64::from(i) / 400. + PI).rem_euclid(TAU) - PI;
            let (dx, dy) = d1::constant_twist_chord(speed, omega, 1. / 400., angle);
            sum.0 += dx;
            sum.1 += dy;
        }
        let error = (sum.0 - x).hypot(sum.1 - y);
        if !error.is_finite() || x.hypot(y) < 0.6 {
            return Outcome::fail(format!("chord ({x},{y}) vs {sum:?} at {heading} rad"));
        }
        worst = worst.max(error);
    }
    residual("400 steps vs one chord", worst, "m", 1e-12)
}

fn one_sided(_: &mut Ctx) -> Outcome {
    // Integrating the two endpoints bounds every admissible measurable input.
    let rank = MatQ::from_ints(&[&[1]]).rank();
    let endpoints = [ri(0), ri(1)].map(|u| (0..8).fold(ri(0), |x, _| x + &u * &r(1, 8)));
    exact(
        "rank and unit-time reachable interval",
        format!("{rank},{endpoints:?}"),
        "1,[0, 1]",
    )
}

fn axles(_: &mut Ctx) -> Outcome {
    let a = r(3, 7);
    let constraints = MatQ::from_rows(vec![vec![ri(0), ri(1), -&a], vec![ri(0), ri(1), a]]);
    exact(
        "no-slip basis (x,y,yaw)",
        format!("{:?}", constraints.nullspace_basis()),
        "[[1, 0, 0]]",
    )
}

fn integrate_spin(rate: f64) -> Result<f64, LieError> {
    let step = So3::exp(So3Tangent::new(frob_lie::Vec3::new(
        0.,
        0.,
        rate * TAU / 64.,
    )))?;
    let mut rotation = So3::identity();
    for _ in 0..64 {
        rotation = rotation.compose(step)?;
    }
    let tip = rotation.rotate_vec(frob_lie::Vec3::new(1., 0., 0.))?;
    Ok(tip.y.atan2(tip.x))
}

fn coaxial(_: &mut Ctx) -> Outcome {
    let mut locked = mat6_eye();
    locked[2][2] = ri(3) + ri(1);
    let coupling = [ri(0), ri(0), ri(1), ri(0), ri(0), ri(0)];
    let zero = d1::Momentum::new(vec3_zero(), vec3_zero());
    let Some(body) = d1::mechanical_connection_col(&locked, &coupling)
        .and_then(|a| d1::reconstruct_body_velocity(&locked, &a, &ri(1), &zero))
    else {
        return Outcome::fail("singular locked inertia");
    };
    if body.omega != [ri(0), ri(0), r(-1, 4)] || body.v != vec3_zero() {
        return Outcome::fail(format!("incorrect zero-momentum twist {body:?}"));
    }
    match integrate_spin(body.omega[2].to_f64()) {
        Ok(angle) => residual(
            "coaxial full turn",
            (angle / (PI / 2.) + 1.).abs(),
            "relative",
            1e-12,
        ),
        Err(e) => Outcome::fail(format!("spin integration {e:?}")),
    }
}

fn mass_spiral(_: &mut Ctx) -> Outcome {
    let gain = |length: Rat| ri(12) * r(1, 4) * r(981, 100) * length / ri(15);
    let fixed = |k: &Rat| (k < &ri(1)).then(|| ri(1) / (&ri(1) - k));
    let k = gain(r(3, 10));
    let Some(m) = fixed(&k) else {
        return Outcome::fail("finite mass spiral rejected");
    };
    if k != r(2943, 5000) || m != r(5000, 2057) || fixed(&gain(r(13, 25))).is_some() {
        return Outcome::fail(format!("invalid mass fixed point k={k}, m={m}"));
    }
    let estimate = (0..40).fold(0., |m, _| 1. + k.to_f64() * m);
    residual(
        "40 mass iterations vs exact fixed point",
        (estimate / m.to_f64() - 1.).abs(),
        "relative",
        1e-9,
    )
}

fn bus(_: &mut Ctx) -> Outcome {
    let feasible = [1, 2].map(|ticks| {
        (0..ticks)
            .flat_map(|i| (0..ticks).map(move |j| (i, j)))
            .filter(|&(i, j)| (0..ticks).all(|t| u8::from(i == t) + u8::from(j == t) <= 1))
            .count()
    });
    exact(
        "one and two tick schedules",
        format!("{feasible:?}"),
        "[0, 2]",
    )
}

fn control_program(_: &mut Ctx) -> Outcome {
    // min ||x||²/2 - x1 over the cone K. The optimum projects e1 onto K.
    // G=-I and s=x, so stationarity is x-e1-z=0 with z in K*.
    let (n, t) = d3::project_friction_cone_f64(1., [0., 0.], 0.5);
    let violations = |x: [f64; 3], z: [f64; 3]| {
        let [a, b, c] = x;
        let [u, v, w] = z;
        let primal = (b.hypot(c) - 0.5 * a).max(0.) / (1. + a.hypot(b).hypot(c));
        let dual = (0.5 * v.hypot(w) - u).max(0.) / (1. + u.hypot(v).hypot(w));
        let stationarity = (a - 1. - u).hypot(b - v).hypot(c - w) / 2.;
        let complementarity =
            (a * u + b * v + c * w).abs() / (1. + a.hypot(b).hypot(c) * u.hypot(v).hypot(w));
        [primal, dual, stationarity, complementarity]
    };
    let good = violations([n, t[0], t[1]], [0.; 3]);
    // A feasible suboptimal point with a dual-feasible stationary multiplier
    // isolates the fourth check. Also reject it with the zero multiplier.
    let bad = violations([2., 0., 0.], [1., 0., 0.]);
    if good.iter().any(|v| !v.is_finite())
        || bad[..3] != [0.; 3]
        || bad[3] <= 1e-8
        || violations([2., 0., 0.], [0.; 3])[2] <= 1e-8
    {
        return Outcome::fail(format!(
            "KKT residuals {good:?}, complementarity control {bad:?}"
        ));
    }
    // Infeasible variant x1 <= -1. The cone dual z must cancel the
    // inequality normal exactly, leaving the strict contradiction -y < 0.
    let separates = |z: d3::Cone3, y: Rat| {
        y.is_pos()
            && z.n == y
            && z.tangent_norm_sq().is_zero()
            && d3::in_dual_friction_cone_exact(&z, &r(1, 2))
    };
    let axis = d3::Cone3::new(ri(1), ri(0), ri(0));
    if !separates(axis.clone(), ri(1)) || separates(axis, r(99, 100)) {
        return Outcome::fail("infeasible cone certificate did not distinguish multiplier drift");
    }
    residual(
        "maximum scaled cone KKT residual",
        good.into_iter().fold(0., f64::max),
        "scaled",
        1e-8,
    )
}

fn metric_gauge(_: &mut Ctx) -> Outcome {
    // SPEC-C-13 fixes the transform at the first pose. The estimate's
    // initial heading is +y, the truth's is +x. Do not fit the endpoint.
    let estimate = [[ri(2), ri(3), ri(7)], [ri(2), ri(5), ri(7)]];
    let truth = [vec3_zero(), [ri(1), ri(0), ri(0)]];
    let yaw = d1::exp_revolute_screw(
        &d1::RevoluteScrew::from_axis_point([ri(0), ri(0), ri(1)], &vec3_zero()),
        &ri(0),
        &ri(-1),
    );
    let squared = |scale: Rat| {
        let predicted = yaw.act_point(&vec3_scale(&scale, &vec3_sub(&estimate[1], &estimate[0])));
        let diff = vec3_sub(&predicted, &vec3_sub(&truth[1], &truth[0]));
        dot3(&diff, &diff)
    };
    exact(
        "unit-scale and fitted-scale squared residuals",
        format!("{},{}", squared(ri(1)), squared(r(1, 2))),
        "1,0",
    )
}

fn edits(_: &mut Ctx) -> Outcome {
    use frob_core::{
        id::hash_blob,
        proof::{CellRef, ProofRef},
    };
    use frob_mission::revalidate::{
        Amendment, FieldRef, Provenance, RevalidationIndex, RevalidationScope,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let leaves = ["left", "right"].map(|name| FieldRef::new(name).unwrap());
    let bus = FieldRef::new("bus").unwrap();
    let local = ["left", "right"].map(|name| CellRef::new(name).unwrap());
    let global = ["current", "timing"].map(|name| CellRef::new(name).unwrap());
    let mut inputs = BTreeMap::from([
        (leaves[0].clone(), false),
        (leaves[1].clone(), false),
        (bus.clone(), false),
    ]);
    let mut obligations = BTreeMap::new();
    for (i, name) in ["left", "right"].into_iter().enumerate() {
        obligations.insert(
            ProofRef::new(name).unwrap(),
            (local[i].clone(), Provenance::product([leaves[i].clone()])),
        );
    }
    for (i, name) in ["current", "timing"].into_iter().enumerate() {
        obligations.insert(
            ProofRef::new(name).unwrap(),
            (
                global[i].clone(),
                Provenance::product(inputs.keys().cloned()),
            ),
        );
    }
    let id = |map: &BTreeMap<FieldRef, bool>| {
        hash_blob(&[
            u8::from(map[&leaves[0]]),
            u8::from(map[&leaves[1]]),
            u8::from(map[&bus]),
        ])
    };
    let mut inherited = 0;
    for i in 0..64 {
        let (field, expected) = if i % 2 == 0 {
            let side = (i / 2) % 2;
            (&leaves[side], BTreeSet::from([local[1 - side].clone()]))
        } else {
            (&bus, BTreeSet::from(local.clone()))
        };
        let mut next = inputs.clone();
        next.insert(field.clone(), !inputs[field]);
        let edit = Amendment::between(id(&inputs), id(&next), &inputs, &next);
        let index = RevalidationIndex::new(edit.from_id, obligations.clone());
        let Ok(mask) = index.revalidate(&edit, RevalidationScope::TouchedObligationsOnly) else {
            return Outcome::fail(format!("rejected edit {i}"));
        };
        if !mask.verifies(&index, &edit)
            || mask.inherited != expected
            || !global.iter().all(|cell| mask.invalidated.contains(cell))
        {
            return Outcome::fail(format!("stale result or lost reuse at edit {i}"));
        }
        inherited += mask.inherited.len();
        inputs = next;
    }
    exact(
        "local results inherited over 64 edits",
        inherited.to_string(),
        "96",
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add = |id: &'static str,
                   gates: &'static [&'static str],
                   milestone,
                   run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier,
            site: if id.ends_with("@lockstep") {
                Site::Lockstep
            } else {
                Site::Host
            },
            gates,
            controls: &[],
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    const INERTIA: &[&str] = &["GATE-MARROW-01"];
    const SKEL: &[&str] = &["GATE-SKEL-07"];
    const KIN: &[&str] = &["GATE-KIN-01"];
    const ATEL: &[&str] = &["GATE-ATEL-02"];
    const MIRROR: &[&str] = &["GATE-MARROW-03"];
    const BUDGET: &[&str] = &["GATE-AUGUR-17"];
    use Milestone::{M1, M4};
    match tier {
        Tier::G0Laws => {
            add("ka:KA-043@host", INERTIA, M1, inertia_round_trip);
            add("ka:KA-048@host", KIN, M1, kinetic_energy);
            add("ka:KA-050@host", KIN, M1, virtual_work);
            add("ka:KA-056@host", INERTIA, M1, contact);
            add(
                "ka:KA-067@host",
                &["GATE-MARROW-02"],
                M1,
                symmetry::representations,
            );
        }
        Tier::G1KnownAnswers => {
            add("ka:KA-044@host", SKEL, M1, |_| {
                support(r(1, 125), "true,3/250,false")
            });
            add("ka:KA-045@host", SKEL, M1, |_| {
                support(r(2, 3) * r(1, 10).powu(2), "true,1/100,true")
            });
            add("ka:KA-046@host", SKEL, M1, enclosure);
            add("ka:KA-049@host", KIN, M1, arm);
            add("ka:KA-051@host", KIN, M1, eliminate_axis);
            add(
                "ka:KA-055@lockstep",
                &["GATE-TRAC-01"],
                M1,
                diagonal_traction,
            );
            add("ka:KA-057@lockstep", &["GATE-TRAC-09"], M1, fixed_contact);
            add("ka:KA-058@host", ATEL, M1, rolling);
            add("ka:KA-059@host", ATEL, M1, chord);
            add("ka:KA-062@host", ATEL, M1, one_sided);
            add("ka:KA-063@host", ATEL, M1, axles);
            add("ka:KA-064@host", INERTIA, M1, coaxial);
            add("ka:KA-065@host", ATEL, M1, holonomy::holonomy);
            add("ka:KA-068@host", &["GATE-MARROW-04"], M1, symmetry::axes);
            add("ka:KA-069@host", &["GATE-REFLEX-07"], M1, symmetry::latch);
            add("ka:KA-070@host", MIRROR, M1, symmetry::lidar);
            add("ka:KA-071@host", MIRROR, M1, symmetry::payload);
            add("ka:KA-072@host", ATEL, M4, symmetry::gaits);
            add("ka:KA-073@host", ATEL, M4, symmetry::trot);
            add("ka:KA-074@host", ATEL, M1, inverse::positioning);
            add("ka:KA-077@host", BUDGET, M1, mass_spiral);
            add("ka:KA-080@host", BUDGET, M1, bus);
            add("ka:KA-083@host", &["GATE-REFLEX-05"], M1, control_program);
            add("ka:KA-084@host", &["GATE-REFLEX-03"], M1, metric_gauge);
        }
        Tier::G3Metamorphic => {
            add("ka:KA-060@host", ATEL, M1, subdivide);
            add("ka:KA-066@host", MIRROR, M1, symmetry::dynamics);
            add("ka:KA-079@host", &["GATE-SKEL-06"], M1, edits);
        }
        _ => return Ok(base),
    }
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
