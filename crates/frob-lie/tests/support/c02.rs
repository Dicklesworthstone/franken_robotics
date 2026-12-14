//! Shared host fixtures for laws_c02 and the two Gauntlet tiers.
use frob_lie::{
    LieError, Quat, RotationChart, Se3, Se3Ops, So3, Twist, Vec3, Wrench,
    charts::LOOP_CUT_MARGIN_RAD,
};

pub trait Maps: Copy {
    type Motion;
    type Load;
    fn motion(self, x: Self::Motion) -> Self::Motion;
    fn load(self, w: Self::Load) -> Self::Load;
}
impl Maps for Se3 {
    type Motion = Twist;
    type Load = Wrench;
    fn motion(self, x: Twist) -> Twist {
        self.adjoint_twist(x)
    }
    fn load(self, w: Wrench) -> Wrench {
        self.coadjoint_wrench(w)
    }
}

pub fn pose([w, x, y, z]: [f64; 4], [a, b, c]: [f64; 3]) -> Se3 {
    Se3::from_parts(
        So3::try_from_quat(Quat { w, x, y, z }).expect("unit quaternion"),
        Vec3::new(a, b, c),
    )
    .expect("rigid frame")
}

pub fn fixtures() -> (Se3, Se3, Twist, Wrench) {
    let g = pose([1., 0., 0., 0.], [1., 0., 0.]);
    let h = pose([0.5, 0.5, 0.5, 0.5], [0., 2., 1.]);
    let x = frob_lie::twist(Vec3::new(0., 1., 2.), Vec3::new(3., 4., 5.));
    let w = Wrench::new(Vec3::new(0., 0., 0.), Vec3::new(0., 0., 1.));
    (g, h, x, w)
}

// Keep the reverse-of-composition and missing-lever controls independently
// executable by the tier runner, even in an ordinary non-mutation build.
pub fn functor(ad: fn(Se3, Twist) -> Twist) -> bool {
    let (g, h, x, _) = fixtures();
    ad(g.compose(h).unwrap(), x).to_array() == ad(g, ad(h, x)).to_array()
}
pub fn power(ad: fn(Se3, Twist) -> Twist, push: fn(Se3, Wrench) -> Wrench) -> bool {
    let (g, _, x, w) = fixtures();
    let moved = push(g, w);
    moved.to_array() == [0., -1., 0., 0., 0., 1.] && moved.pairing(ad(g, x)) == w.pairing(x)
}

pub fn wrong_map(g: Se3, w: Wrench) -> Wrench {
    let t = g.motion(Twist::new(w.torque, w.force));
    Wrench::new(t.angular, t.linear)
}

pub fn refuses_cut(query: fn(RotationChart, Se3) -> Result<Twist, LieError>) -> bool {
    // Halfway inside the loop margin but outside the ordinary log margin.
    let q = 0.00025_f64;
    let g = pose([q, (1. - q * q).sqrt(), 0., 0.], [1., 2., 3.]);
    let Err(e) = query(RotationChart::Identity, g) else {
        return false;
    };
    let LieError::ChartCut(cut) = e else {
        return false;
    };
    e.refusal_code() == Some("FROB-REF-213")
        && cut.requested_chart == RotationChart::Identity
        && cut.margin_rad == LOOP_CUT_MARGIN_RAD
        && cut.translation == Some([1., 2., 3.])
        && cut.quaternion == components(g.rotation())
        && !cut.covering_charts[0]
        && cut.covering_charts[1]
        && cut.suggested_chart == RotationChart::HalfTurnX
        && query(cut.suggested_chart, g).is_ok()
}

pub fn components(r: So3) -> [f64; 4] {
    let q = r.as_quat();
    [q.w, q.x, q.y, q.z]
}

// Pick the two best-conditioned distinct overlapping charts. At an axial
// half-turn only one of the four charts may be admissible.
pub fn chart_loop(g: Se3) -> Result<Option<f64>, LieError> {
    let q = components(g.rotation());
    let mut order = [0, 1, 2, 3];
    order.sort_by(|&a, &b| q[b].abs().total_cmp(&q[a].abs()));
    let mut r = g.rotation();
    let mut p = g;
    for i in [order[0], order[1], order[0]] {
        let chart = RotationChart::ALL[i];
        let (u, v) = match (chart.transition_rotation(r), chart.transition_pose(p)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(LieError::ChartCut(_)), Err(LieError::ChartCut(_))) if i == order[1] => {
                return Ok(None);
            }
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
        r = chart.restore_rotation(So3::exp(u)?)?;
        p = chart.restore_pose(Se3::exp(v)?)?;
    }
    // Compare actions, so antipodal quaternion representatives coincide.
    let mut worst = 0.0_f64;
    let rot = g.rotation().matrix().m;
    for a in [r, p.rotation()] {
        for (u, v) in a.matrix().m.into_iter().zip(rot) {
            let error = (u - v).abs() / f64::EPSILON;
            if !error.is_finite() {
                return Ok(Some(f64::INFINITY));
            }
            worst = worst.max(error);
        }
    }
    let t = g.translation();
    let d = p.translation() - t;
    for a in [d.x, d.y, d.z] {
        let error = a.abs() / (f64::EPSILON * t.norm().max(1.));
        if !error.is_finite() {
            return Ok(Some(f64::INFINITY));
        }
        worst = worst.max(error);
    }
    Ok(Some(worst))
}
