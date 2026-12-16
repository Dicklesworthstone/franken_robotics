//! KA-074. Complete enumeration on the rational regular target of SPEC-C-11.
//! This fixture has rational circle intersections on both waist branches.
use super::{Ctx, Outcome, Rat, Vec3, d1, mat3_eye, r, residual, ri, vec3_zero};

type Angles = [(Rat, Rat); 3];

fn forward(q: &Angles) -> Vec3 {
    let pitch = [ri(0), ri(-1), ri(0)];
    let axes = [
        d1::RevoluteScrew::from_axis_point([ri(0), ri(0), ri(1)], &vec3_zero()),
        d1::RevoluteScrew::from_axis_point(pitch.clone(), &vec3_zero()),
        d1::RevoluteScrew::from_axis_point(pitch, &[r(3, 10), ri(0), ri(0)]),
    ];
    let home = d1::Pose::new(mat3_eye(), [r(11, 20), ri(0), ri(0)]);
    d1::poe_forward_kinematics(&axes, q, &home).p
}

// In the signed radial plane the elbow lies on circles about the shoulder
// and the target. A positive squared height gives exactly two intersections.
fn intersections([x, y, z]: &Vec3) -> Option<Vec<Angles>> {
    let (upper, lower) = (r(3, 10), r(1, 4));
    let radius = (x.powu(2) + y.powu(2)).exact_sqrt()?;
    if radius.is_zero() {
        return None;
    }
    let d2 = radius.powu(2) + z.powu(2);
    let along = (d2.clone() + upper.powu(2) - lower.powu(2)) / (ri(2) * d2.clone());
    let height = (upper.powu(2) / d2 - along.powu(2)).exact_sqrt()?;
    if height.is_zero() {
        return None;
    }
    let mut solutions = Vec::new();
    for radial in [-&radius, radius] {
        for h in [&height, &(-&height)] {
            let ex = &along * &radial - h * z;
            let ez = &along * z + h * &radial;
            let c = &ex / &upper;
            let s = &ez / &upper;
            let u = (&radial - &ex) / lower.clone();
            let v = (z - &ez) / lower.clone();
            let elbow = (&c * &u + &s * &v, &c * &v - &s * &u);
            solutions.push([(x / &radial, y / &radial), (c, s), elbow]);
        }
    }
    Some(solutions)
}

fn closed_form(target: &Vec3) -> Vec<[f64; 3]> {
    let [x, y, z] = target.each_ref().map(Rat::to_f64);
    let mut roots = Vec::new();
    for sign in [1., -1.] {
        let radius = sign * x.hypot(y);
        let waist = (sign * y).atan2(sign * x);
        let bend = ((radius * radius + z * z - 0.3 * 0.3 - 0.25 * 0.25) / (2. * 0.3 * 0.25)).acos();
        for elbow in [bend, -bend] {
            let shoulder = z.atan2(radius) - (0.25 * elbow.sin()).atan2(0.3 + 0.25 * elbow.cos());
            roots.push([waist, shoulder, elbow]);
        }
    }
    roots
}

// Require a bijection. A second copy of a close root must never account for
// a lost elbow branch, even if every reported solution reaches the target.
fn match_roots(candidate: &[Angles], reference: &[[f64; 3]]) -> Option<f64> {
    if candidate.len() != reference.len() {
        return None;
    }
    let mut matched = vec![false; reference.len()];
    let mut worst: f64 = 0.;
    for angles in candidate {
        let mut found = None;
        for (index, root) in reference.iter().enumerate() {
            let mut error: f64 = 0.;
            for ((c, s), theta) in angles.iter().zip(root) {
                let delta = s.to_f64().atan2(c.to_f64()) - theta;
                if !delta.is_finite() {
                    return None;
                }
                error = error.max(delta.sin().atan2(delta.cos()).abs());
            }
            if error <= 1e-12 {
                if matched[index] || found.is_some() {
                    return None;
                }
                found = Some(index);
                worst = worst.max(error);
            }
        }
        matched[found?] = true;
    }
    Some(worst)
}

pub(super) fn positioning(_: &mut Ctx) -> Outcome {
    let generating = [
        (r(3, 5), r(4, 5)),
        (r(4, 5), r(3, 5)),
        (r(5, 13), r(12, 13)),
    ];
    let target = forward(&generating);
    let Some(mut roots) = intersections(&target) else {
        return Outcome::fail(format!("expected regular rational target {target:?}"));
    };
    if roots.len() != 4
        || !roots.contains(&generating)
        || roots
            .iter()
            .any(|q| q.iter().any(|(c, s)| c.powu(2) + s.powu(2) != ri(1)) || forward(q) != target)
    {
        return Outcome::fail(format!("invalid inverse branches {roots:?}"));
    }
    let reference = closed_form(&target);
    let Some(error) = match_roots(&roots, &reference) else {
        return Outcome::fail(format!(
            "inverse branches {roots:?} do not match {reference:?}"
        ));
    };
    roots[0] = roots[1].clone();
    if match_roots(&roots, &reference).is_some() || match_roots(&roots[1..], &reference).is_some() {
        return Outcome::fail("accepted duplicate or missing branch");
    }
    residual("four regular 3R roots", error, "rad", 1e-12)
}
