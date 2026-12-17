//! KA-172. Check the production left-trivialized SE(3) Cayley differential
//! against rational block identities and derivatives of the actual map.
use frob_conformance::{
    compendium::{
        d1,
        d8::SplitMix64,
        rat::{
            self, Rat, hat3, mat3_eye, mat3_mul, mat3_scale, mat3_zero, mat6_eye, mat6_from_blocks,
            mat6_mul, r, ri, vec3_neg,
        },
    },
    tiers::{Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::{evidence::DetClass, testkit::CmpOp};
use frob_lie::{LieError, LieGroup, Se3, Twist, Vec3};

const TOLERANCE: f64 = 1e-7;

fn twist(a: [f64; 6]) -> Twist {
    Twist::new(Vec3::new(a[0], a[1], a[2]), Vec3::new(a[3], a[4], a[5]))
}

// Evaluate the two nearby poses relative to the *same* nominal frame.
// The logarithm is taken near identity even for the quarter-turn fixture.
fn central(x: [f64; 6], column: usize, inverse: Se3) -> Result<[f64; 6], LieError> {
    let displaced = |delta: f64| {
        let mut perturbed = x;
        perturbed[column] += delta;
        let pose = <Se3 as LieGroup>::cay(twist(perturbed))?;
        let t = LieGroup::log(LieGroup::compose(inverse, pose)?)?;
        Ok::<_, LieError>([
            t.angular.x,
            t.angular.y,
            t.angular.z,
            t.linear.x,
            t.linear.y,
            t.linear.z,
        ])
    };
    let h = 1e-5;
    let plus = displaced(h)?;
    let minus = displaced(-h)?;
    Ok(std::array::from_fn(|i| (plus[i] - minus[i]) / (2. * h)))
}

fn check(x: &d1::Twist) -> Result<(f64, f64), String> {
    // Factor the inverse's lower left block as (I + W/2)V/2.
    // Thus the forward block is -VJ/2. No matrix inversion routine
    // or floating-point approximation enters the exact check.
    let j = d1::dcay_so3(&x.omega);
    let forward = mat6_from_blocks(
        &j,
        &mat3_zero(),
        &mat3_scale(&r(-1, 2), &mat3_mul(&hat3(&x.v), &j)),
        &d1::inv_eye_minus_half_hat(&vec3_neg(&x.omega)),
    );
    let inverse = d1::dcay_inv_se3(x);
    if mat3_mul(&d1::dcay_inv_so3(&x.omega), &j) != mat3_eye()
        || mat6_mul(&inverse, &forward) != mat6_eye()
    {
        return Err("rational differential is not inverted".into());
    }
    let a = x.to_vec6().each_ref().map(Rat::to_f64);
    let t = twist(a);
    let err = |e: LieError| format!("Cayley evaluation: {e:?}");
    let nominal = <Se3 as LieGroup>::cay(t).map_err(err)?;
    let back = LieGroup::inverse(nominal).map_err(err)?;
    let actual = <Se3 as LieGroup>::dcay(t).map_err(err)?;
    let inv = <Se3 as LieGroup>::dcay_inv(t).map_err(err)?;
    let wrong = <Se3 as LieGroup>::dcay_inv(twist(a.map(|v| -v))).map_err(err)?;
    let mut worst = 0_f64;
    let mut mutant = 0_f64;
    for col in 0..6 {
        let diff = central(a, col, back).map_err(err)?;
        for row in 0..6 {
            let index = 6 * row + col;
            let target = f64::from(u8::from(row == col));
            let product = |m: &[f64]| (0..6).map(|k| m[6 * row + k] * diff[k]).sum::<f64>();
            let opposite = (product(&wrong.m) - target).abs();
            if !opposite.is_finite() {
                return Err("nonfinite sign control".into());
            }
            mutant = mutant.max(opposite);
            for residual in [
                actual.m[index] - forward[row][col].to_f64(),
                inv.m[index] - inverse[row][col].to_f64(),
                actual.m[index] - diff[row],
                product(&inv.m) - target,
            ] {
                if !residual.is_finite() || residual.abs() > TOLERANCE {
                    return Err(format!("component ({row},{col}) residual {residual:e}"));
                }
                worst = worst.max(residual.abs());
            }
        }
    }
    Ok((worst, mutant))
}

fn cayley(ctx: &mut Ctx) -> Outcome {
    let mut rng = SplitMix64::new(ctx.seed);
    let mut worst = 0_f64;
    for i in 0..1000 {
        let mut vector =
            || -> rat::Vec3 { std::array::from_fn(|_| r((rng.next_u64() % 17) as i64 - 8, 8)) };
        let x = match i {
            0 => d1::Twist::new([ri(0), ri(0), ri(2)], [ri(1), ri(0), ri(0)]),
            1 => d1::Twist::new(rat::vec3_zero(), rat::vec3_zero()),
            _ => d1::Twist::new(vector(), vector()),
        };
        match check(&x) {
            Ok((_, mutant)) if i == 0 && mutant <= TOLERANCE => {
                return Outcome::fail("opposite trivialization survived");
            }
            Ok((error, _)) => worst = worst.max(error),
            Err(e) => return Outcome::fail(format!("seed={} case={i} x={x:?}: {e}", ctx.seed)),
        }
    }
    Outcome::Pass {
        measured: Some(Measured::bounded(
            "SE(3) Cayley maximum absolute residual over 1000 twists",
            format!("{worst:e}"),
            "component",
            CmpOp::Le,
            "1e-7",
            true,
        )),
        determinism: Some(DetClass::D3Tolerance),
        synthetic: true,
    }
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:KA-172@host",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-KIN-01"],
        controls: &[],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: cayley,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
