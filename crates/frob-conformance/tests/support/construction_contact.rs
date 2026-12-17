//! Exact host observations for the rolling row and the finite contact patch.
//! These exercise the rational witnesses, independently of the referee site.
use frob_conformance::{
    compendium::{
        d3::{Cone4Force, Cone4Vel, cone4d_pairing, in_cone4d_exact, in_dual_cone4d_exact},
        d8::SplitMix64,
        rat::{
            Mat3, Rat, Vec3, dot3, mat3_add, mat3_diag, mat3_eye, mat3_inv, mat3_mul, mat3_scale,
            mat3_sub, mat3_transpose, mat3_vec, outer3, r, ri, vec3_scale, vec3_sub,
        },
    },
    tiers::{Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::evidence::DetClass;

fn verified(name: &str, count: usize, expected: usize) -> Outcome {
    if count != expected {
        return Outcome::fail(format!("{name}: {count} of {expected}"));
    }
    Outcome::Pass {
        measured: Some(Measured::exact(
            name,
            count.to_string(),
            "cases",
            expected.to_string(),
        )),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

// P = I - M^-1 a a^T / (a^T M^-1 a) for a single rolling constraint.
fn projector(mass: &Mat3, row: &Vec3) -> Option<Mat3> {
    let normal = mat3_vec(&mat3_inv(mass)?, row);
    let denom = dot3(row, &normal);
    if !denom.is_pos() {
        return None;
    }
    Some(mat3_sub(
        &mat3_eye(),
        &mat3_scale(&(ri(1) / denom), &outer3(&normal, row)),
    ))
}

fn rolling(ctx: &mut Ctx) -> Outcome {
    let mut rng = SplitMix64::new(ctx.seed);
    let mut count = 0;
    for case in 0..1000 {
        let mut draw = || ri((rng.next_u64() % 9) as i64 - 4);
        let (mass, row, velocity) = match case {
            // The Euclidean projection sends (0,1,0) to (-1/2,1/2,0),
            // increasing the squared kinetic norm from 1 to 5/2.
            0 => (
                mat3_diag(&[ri(9), ri(1), ri(1)]),
                [ri(1), ri(1), ri(0)],
                [ri(0), ri(1), ri(0)],
            ),
            1 => (mat3_eye(), [ri(1), ri(1), ri(0)], [ri(1), ri(-1), ri(2)]),
            _ => {
                let z = [draw(), draw(), draw()];
                let mass = mat3_add(&mat3_diag(&[ri(2), ri(3), ri(1)]), &outer3(&z, &z));
                (mass, [draw(), ri(1), draw()], [draw(), draw(), draw()])
            }
        };
        let Some(p) = projector(&mass, &row) else {
            return Outcome::fail(format!("singular projection at case {case}"));
        };
        let norm2 = |v: &Vec3| dot3(v, &mat3_vec(&mass, v));
        let after = mat3_vec(&p, &velocity);
        let before = norm2(&velocity);
        let retained = norm2(&after);
        if mat3_mul(&p, &p) != p
            || mat3_mul(&mass, &p) != mat3_mul(&mat3_transpose(&p), &mass)
            || !dot3(&row, &after).is_zero()
            || &retained + &norm2(&vec3_sub(&velocity, &after)) != before
            || retained > before
            || (retained == before) != dot3(&row, &velocity).is_zero()
        {
            return Outcome::fail(format!(
                "seed={} case={case}: {before} -> {retained}",
                ctx.seed
            ));
        }
        if case == 0 {
            let Some(wrong) = projector(&mat3_eye(), &row) else {
                return Outcome::fail("singular Euclidean control");
            };
            if norm2(&mat3_vec(&wrong, &velocity)) <= before {
                return Outcome::fail("Euclidean control did not add kinetic energy");
            }
        }
        count += 1;
    }
    verified("kinetic projection identities", count, 1000)
}

// Project in homogeneous coordinates. The third tangent coordinate is
// spin impulse divided by patch radius. Its paired residual is r*omega.
fn project(x: &Cone4Force, mu: &Rat, radius: &Rat) -> Option<Cone4Force> {
    let tangent = [x.t1.clone(), x.t2.clone(), &x.spin / radius];
    let norm = dot3(&tangent, &tangent).exact_sqrt()?;
    if norm <= mu * &x.n {
        return Some(x.clone());
    }
    if mu * &norm <= -&x.n {
        return Some(Cone4Force {
            n: ri(0),
            t1: ri(0),
            t2: ri(0),
            spin: ri(0),
        });
    }
    let n = (&x.n + &(mu * &norm)) / (ri(1) + mu * mu);
    let [t1, t2, twist] = vec3_scale(&((mu * &n) / norm), &tangent);
    Some(Cone4Force {
        n,
        t1,
        t2,
        spin: &twist * radius,
    })
}

fn certified(x: &Cone4Force, p: &Cone4Force, mu: &Rat, radius: &Rat) -> bool {
    let residual = Cone4Vel {
        n: &p.n - &x.n,
        t1: &p.t1 - &x.t1,
        t2: &p.t2 - &x.t2,
        omega_n: (&p.spin - &x.spin) / radius.powu(2),
    };
    in_cone4d_exact(p, mu, radius)
        && in_dual_cone4d_exact(&residual, mu, radius)
        && cone4d_pairing(p, &residual).is_zero()
}

fn patch(_: &mut Ctx) -> Outcome {
    let mut count = 0;
    for [a, b, spin] in [[2, 3, 6], [1, 4, 8], [-2, 3, -6]] {
        for mu in [r(1, 2), ri(1), r(3, 2)] {
            for normal in [-20, 1, 20] {
                let impulse = |radius: &Rat| Cone4Force {
                    n: ri(normal),
                    t1: ri(a),
                    t2: ri(b),
                    spin: &ri(spin) * radius,
                };
                let (m, mm) = (r(1, 50), ri(20));
                let (x, y) = (impulse(&m), impulse(&mm));
                let (Some(p), Some(q)) = (project(&x, &mu, &m), project(&y, &mu, &mm)) else {
                    return Outcome::fail("rational norm rejected");
                };
                if !certified(&x, &p, &mu, &m)
                    || !certified(&y, &q, &mu, &mm)
                    || p.n != q.n
                    || p.t1 != q.t1
                    || p.t2 != q.t2
                    || &p.spin * &ri(1000) != q.spin
                {
                    return Outcome::fail(format!("mu={mu}, x={x:?}, p={p:?}, q={q:?}"));
                }
                count += 1;
            }
        }
    }
    // An outer square pyramid accepts this point unchanged. Its tangent
    // norm is sqrt(2), so that answer must fail the circular cone test.
    let corner = Cone4Force {
        n: ri(1),
        t1: ri(1),
        t2: ri(1),
        spin: ri(0),
    };
    if certified(&corner, &corner, &ri(1), &ri(1)) {
        return Outcome::fail("pyramid corner accepted");
    }
    verified("contact projection pairs (m, mm)", count, 27)
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    for (id, gates, milestone, run) in [
        (
            "ka:KA-176@host",
            &["GATE-TRAC-01"],
            Milestone::M1,
            rolling as fn(&mut Ctx) -> Outcome,
        ),
        ("ka:KA-180@host", &["GATE-TRAC-04"], Milestone::M2, patch),
    ] {
        entries.push(Entry {
            id,
            gates,
            milestone,
            run,
            tier: Tier::G0Laws,
            site: Site::Host,
            controls: &[],
            budget: Budget::DEFAULT,
            target_count: None,
        });
    }
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
