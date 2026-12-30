//! What a mission does to a robot beside its controller: where it starts, a push on the way, and how hard its joints work
//! (RC2-22).
use super::{
    Rational, RefereeRefusal, RefereeRefusalKind, RefereeScene, SceneContact, finite, upstream,
};
use crate::mechanism::Effort;
use crate::model::Point;

/// The robot is pressed this deep into the floor to see where it touches it.
const PRESSED_M: f64 = 1e-4;
/// A contact that leans more than this is not one with a level floor. The gentlest slope of a generated world has 0.0017.
const LEANS: f64 = 1e-4;
/// The distance to an obstacle is halved this often, from less than the length of a robot.
const HALVINGS: usize = 30;

/// The largest effort of every driven joint.
#[derive(Debug, Clone, PartialEq)]
pub struct EffortLimits(Vec<(usize, [f64; 2])>);

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl RefereeScene {
    /// The first link, whose place is the place of the robot.
    fn base(&self) -> Result<String, RefereeRefusal> {
        self.facts.link_names.first().cloned().ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::UnknownName { what: "link" },
                "the robot has no moving link",
            )
        })
    }

    fn moved(&mut self, by: Point, turn: Point) -> Result<(), RefereeRefusal> {
        let (state, still) = (self.state(), [0.; 3]);
        self.start_near(&state, &[], (by, turn, &[]), (still, still, &[]))
    }

    /// The contacts of the pose as it is. The step that finds them is too short to move anything.
    fn touched(&mut self) -> Result<Vec<SceneContact>, RefereeRefusal> {
        let still = vec![0.; self.facts.controls.len()];
        self.step(&still, Rational::from_raw(1, 1_000_000))?;
        let fixed = |c: &SceneContact| c.link_a.is_some() != c.link_b.is_some();
        Ok(self.contacts().into_iter().filter(fixed).collect())
    }

    /// Moves a robot that stands on the level floor before `edge_m` along x until it touches what begins there, and then
    /// back by `gap_m`. Where nothing stands up from the floor, its foremost contact with the floor counts instead. Returns
    /// how far it was moved. It starts there at time 0 with the speeds that it had.
    ///
    /// # Errors
    /// Refuses a robot that does not stand on the floor, and whatever [`Self::start_near`] refuses.
    pub fn drive_up_to(&mut self, edge_m: f64, gap_m: f64) -> Result<f64, RefereeRefusal> {
        finite("gap", &[edge_m, gap_m])?;
        let (state, still) = (self.state(), [0.; 3]);
        let at = |scene: &mut Self, by: Point| {
            scene.start_near(&state, &[], (by, still, &[]), (still, still, &[]))
        };
        at(self, [0., 0., -PRESSED_M])?;
        let feet = self.touched()?;
        let foremost = feet.iter().map(|c| c.position_m[0]).max_by(f64::total_cmp);
        at(self, still)?;
        let (Some(foremost), Some(front)) = (foremost, self.reach_m([1., 0., 0.])?) else {
            return Err(RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter { field: "gap" },
                "the robot does not stand on the floor before the obstacle",
            ));
        };
        let touches = |scene: &mut Self, by: f64| {
            at(scene, [by, 0., 0.])?;
            let contacts = scene.touched()?;
            Ok(contacts.iter().any(|c| {
                let [x, y, _] = c.normal;
                // Right over an edge a contact points straight up, but it is deeper than the robot stands on the floor.
                (x.hypot(y) > LEANS && c.distance_m <= 0.) || c.distance_m < -PRESSED_M
            }))
        };
        // Nothing can touch before the foremost point is there, and with a contact of the floor there something does.
        let (mut free, mut there) = (edge_m - front, edge_m - foremost);
        if touches(self, free)? {
            there = free;
        } else if touches(self, there)? {
            for _ in 0..HALVINGS {
                let middle = free.midpoint(there);
                if touches(self, middle)? {
                    there = middle;
                } else {
                    free = middle;
                }
            }
        }
        let by = there - gap_m;
        at(self, [by, 0., 0.])?;
        Ok(by)
    }

    /// Sets the robot down on a plane through `at` that rises by `angle` along x, with its first link over `at`. It is
    /// turned with the plane, or stays `upright` and touches the plane with its lowest point across it.
    ///
    /// # Errors
    /// Refuses a robot without shapes, and whatever [`Self::start_near`] refuses.
    pub fn stand_on_rise(
        &mut self,
        at: Point,
        angle: f64,
        upright: bool,
    ) -> Result<(), RefereeRefusal> {
        finite("rise", &[at[0], at[1], at[2], angle])?;
        if !upright {
            self.moved([0.; 3], [0., -angle, 0.])?;
        }
        let base = self.base()?;
        let from = self.link_motion(&base)?.position_m;
        let (sin, cos) = angle.sin_cos();
        let out = [-sin, 0., cos];
        let depth = self.reach_m(out.map(|x| -x))?.ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter { field: "rise" },
                "a robot without shapes touches no ground",
            )
        })?;
        let along = [at[0] - from[0], at[1] - from[1], 0.];
        let above = -depth - dot(at, out) + dot(along, out);
        self.moved([along[0], along[1], -above / cos], [0.; 3])
    }

    /// Gives the first link an impulse at its centre of mass, in world axes. Everything stays where it is, and the speeds
    /// jump as a blow makes them jump: contacts answer in the next step.
    ///
    /// # Errors
    /// Refuses a robot without a moving link, and an impulse that is not finite.
    pub fn push(&mut self, impulse_n_s: Point) -> Result<(), RefereeRefusal> {
        finite("impulse", &impulse_n_s)?;
        self.base()?;
        let rotors = self.rotors();
        let world = &mut self.scene.world;
        let centre = world.model().links()[0].inertia().center_of_mass();
        let arms = world.point_jacobian_local(0, centre).map_err(upstream)?;
        let blow = arms.jac_lin.iter().map(|&arm| dot(arm, impulse_n_s));
        let blow: Vec<f64> = blow.collect();
        let mut jump = world.solve_mass_matrix(&blow).map_err(upstream)?;
        // Every rotor turns with its joint and adds its reflected inertia there. The engine solves for the links alone, so
        // the rotors come in one after the other (Sherman and Morrison).
        let mut known: Vec<(usize, f64, Vec<f64>)> = Vec::with_capacity(rotors.len());
        let slowed = |x: &mut [f64], (dof, inertia, of_unit): &(usize, f64, Vec<f64>)| {
            let share = inertia * x[*dof] / (1. + inertia * of_unit[*dof]);
            x.iter_mut().zip(of_unit).for_each(|(x, z)| *x -= share * z);
        };
        for (dof, inertia) in rotors {
            let mut unit = vec![0.; blow.len()];
            unit[dof] = 1.;
            let mut of_unit = world.solve_mass_matrix(&unit).map_err(upstream)?;
            known.iter().for_each(|rotor| slowed(&mut of_unit, rotor));
            known.push((dof, inertia, of_unit));
        }
        known.iter().for_each(|rotor| slowed(&mut jump, rotor));
        let v: Vec<f64> = world.qvel().iter().zip(jump).map(|(v, d)| v + d).collect();
        finite("velocity", &v)?;
        self.jump_to(&v)
    }

    /// The largest effort of each driven joint. `None` if one of them has no stated limit, or nothing is driven.
    ///
    /// # Errors
    /// Names an actuator that does not drive one joint.
    pub fn effort_limits(&self) -> Result<Option<EffortLimits>, String> {
        let mut limits = Vec::new();
        for (link, (effort, _)) in self.drives()?.into_iter().enumerate() {
            match (effort.most(), self.scene.world.model().dof_adr(link)) {
                (Some(most), Some(dof)) if most[0].max(most[1]) > 0. => limits.push((dof, most)),
                _ if effort == Effort::Passive => {}
                _ => return Ok(None),
            }
        }
        Ok((!limits.is_empty()).then_some(EffortLimits(limits)))
    }

    /// The largest effort of a joint in the last step, as a share of its limit.
    #[must_use]
    pub fn effort_share(&self, limits: &EffortLimits) -> f64 {
        let efforts = self.scene.world.last_qfrc_actuator();
        let share = |&(dof, [back, forth]): &(usize, [f64; 2])| {
            let effort = efforts.get(dof).copied().unwrap_or(0.);
            // A drive that gives nothing one way is never asked for more than nothing there.
            let most = if effort < 0. { back } else { forth };
            if most > 0. { effort.abs() / most } else { 0. }
        };
        limits.0.iter().map(share).fold(0., f64::max)
    }
}
