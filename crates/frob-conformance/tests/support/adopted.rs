//! The G1 executable has access to the real frob-lie dev dependency.
//! Keep the exact registry answers separate from the numerical derivative test.
use frob_conformance::compendium::d8::SplitMix64;
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable, adopted,
};
use frob_lie::{LieGroup, Se3, Se3Ops, So3, Twist, Vec3};

fn twist([a, b, c, d, e, f]: [f64; 6]) -> Twist {
    Twist::new(Vec3::new(a, b, c), Vec3::new(d, e, f))
}

// For body differential (w,u) the world derivative of g·p is R(w × p + u).
// The origin and three independent moment arms distinguish all six outputs.
fn check_differential(x: [f64; 6]) -> Result<(), String> {
    const H: f64 = 1e-6;
    let pose = |xi| <Se3 as LieGroup>::cay(twist(xi)).map_err(|e| format!("{e:?}"));
    let g = pose(x)?;
    let jac = <Se3 as LieGroup>::dcay(twist(x)).map_err(|e| format!("{e:?}"))?;
    let points = [
        Vec3::default(),
        Vec3::new(1., 0., 0.),
        Vec3::new(0., 1., 0.),
        Vec3::new(0., 0., 1.),
    ];
    for j in 0..6 {
        let mut above = x;
        let mut below = x;
        above[j] += H;
        below[j] -= H;
        let (plus, minus) = (pose(above)?, pose(below)?);
        let body = twist(std::array::from_fn(|i| jac.m[6 * i + j]));
        for p in points {
            let at = |g: Se3| g.transform_point_lie(p).map_err(|e| format!("{e:?}"));
            let fd = (at(plus)? - at(minus)?).scale(0.5 / H);
            let tangent = g
                .transform_vector_lie(body.angular.cross(p) + body.linear)
                .map_err(|e| format!("{e:?}"))?;
            let error = fd - tangent;
            if [error.x, error.y, error.z]
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e-8)
            {
                return Err(format!(
                    "Dcay at {x:?}, column {j}, point {p:?}: {fd:?} vs {tangent:?}"
                ));
            }
        }
    }
    Ok(())
}

fn cayley(ctx: &mut Ctx) -> Outcome {
    let mut rng = SplitMix64::new(ctx.seed);
    let row = [0., 0., 2., 1., 0., 0.];
    let samples = (0..100).map(|_| {
        std::array::from_fn(|i| {
            // Each angular component in [-0.1, 0.1] keeps the norm below 0.2.
            (2. * rng.next_open01() - 1.) * if i < 3 { 0.1 } else { 1. }
        })
    });
    for x in std::iter::once(row).chain(samples) {
        if let Err(why) = check_differential(x) {
            return Outcome::fail(why);
        }
    }
    adopted::cayley()
}

fn calibration(_: &mut Ctx) -> Outcome {
    let frame = Se3::from_parts(So3::identity(), Vec3::new(1., 0., 0.)).and_then(|g| g.inverse());
    let t21 = match frame {
        Ok(frame) => frame,
        Err(e) => return Outcome::fail(format!("inverse frame: {e:?}")),
    };
    let tail = t21.adjoint_twist(twist([0., 0., 0.01, 0., 0., 0.]));
    if tail.angular != Vec3::new(0., 0., 0.01) || tail.linear != Vec3::new(0., 0.01, 0.) {
        return Outcome::fail(format!("unexpected Ad(T₂₁)·δ₁: {tail:?}"));
    }
    adopted::calibration()
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, milestone, controls, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            milestone,
            controls,
            run,
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates: &[],
            budget: Budget::DEFAULT,
            target_count: None,
        });
    };
    add(
        "ka:KA-836@host",
        Milestone::M1,
        &["NC-0572"],
        adopted::thermal,
    );
    add(
        "ka:KA-838@host",
        Milestone::M1,
        &["NC-0573"],
        adopted::contacts,
    );
    add(
        "ka:KA-840@host",
        Milestone::M1,
        &["NC-0574"],
        adopted::wheel,
    );
    add(
        "ka:KA-842@host",
        Milestone::M1,
        &["NC-0564"],
        adopted::ranking,
    );
    add("ka:KA-845@host", Milestone::M0, &["NC-0563"], cayley);
    add("ka:KA-846@host", Milestone::M8, &["NC-0571"], adopted::tube);
    add("ka:KA-849@host", Milestone::M3, &["NC-0567"], calibration);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
