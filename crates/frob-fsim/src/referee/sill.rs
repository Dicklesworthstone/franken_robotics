//! The sill task (RC2-02): a front-drive cart crosses a door sill on contact physics.
//!
//! It is the first half of `fixture:cart-sill-dock` (N24b-05): the designs, the sill and the
//! crossing. The dock, the dwell rule and the winding law stay in N24b-05.
//!
//! A design is an MJCF cart that stands on z = 0 and has no floor of its own. It has:
//! - a free body named `chassis` carrying a site named `payload`, the middle of its top face;
//! - wheel links `front_left`, `front_right`, `rear_left` and `rear_right`;
//! - one control per driven wheel, which takes a wheel rate in rad/s.
//!
//! A [`SillWorld`] adds the rest: the payload box on that site, the floor, the sill and their
//! friction. The floor and the sill have contact priority 1, so their friction decides every
//! pair whatever the design's geoms say.

use super::profile::ContactProfile;
use super::scene::{RefereeScene, SceneOptions};
use super::{Rational, RefereeRefusal, RefereeRefusalKind};

/// Sill length along the lane (N24b-05).
pub const SILL_LENGTH_M: f64 = 0.10;
/// A run that has not crossed by then is stuck.
pub const HORIZON_S: f64 = 6.0;
/// Chassis tilt at which a run has tipped (N24b-05's hard limit).
pub const TIP_DEG: f64 = 35.0;
/// Ground speed the drive aims for (N24b-05).
pub const TARGET_SPEED_M_S: f64 = 0.30;
/// Wheel links a cart has.
pub const WHEELS: [&str; 4] = ["front_left", "front_right", "rear_left", "rear_right"];
/// Payload box half sizes (N24b-05: 0.18 x 0.14 x 0.08 m).
pub const PAYLOAD_HALF_M: [f64; 3] = [0.09, 0.07, 0.04];
/// Laws of `registries/contact_profiles.toml` that a crossing depends on: the highest lip a slow
/// cart with a driven front axle climbs, at each friction of the battery. A verb that runs this
/// task chooses its contact profile by them (RC2-12, step 4).
pub const LAWS: [&str; 3] = ["lip.front-0.4", "lip.front-0.7", "lip.front-1.0"];

/// Everything a run adds to a design.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SillWorld {
    /// Sill height.
    pub lip_m: f64,
    /// Radius of the sill's upper edges; 0 is a sharp box.
    pub edge_m: f64,
    /// Coulomb friction of the floor and the sill.
    pub mu: f64,
    /// Payload mass. The payload is the world's, so two designs in one world carry the same load.
    pub payload_kg: f64,
    /// Payload offset along the chassis x axis from the `payload` site.
    pub payload_x_m: f64,
    /// Gap between the front tread and the sill at the start.
    pub gap_m: f64,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SillOutcome {
    /// Both rear wheel centres are past the sill.
    Crossed { at_s: f64 },
    /// The horizon came first.
    Stuck,
    /// The chassis tilted past [`TIP_DEG`].
    Tipped { at_s: f64 },
}

impl SillOutcome {
    /// The outcome decided after the step that ends at `at_s`, if any: tipped when the chassis
    /// tilt exceeds [`TIP_DEG`], crossed when both rear wheel centres are past `past_m`.
    #[must_use]
    pub fn after_step(at_s: f64, tilt_deg: f64, rear_x_m: [f64; 2], past_m: f64) -> Option<Self> {
        if tilt_deg > TIP_DEG {
            Some(Self::Tipped { at_s })
        } else if rear_x_m.iter().all(|&x| x > past_m) {
            Some(Self::Crossed { at_s })
        } else {
            None
        }
    }

    /// The outcome's class, without its time.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Crossed { .. } => "crossed",
            Self::Stuck => "stuck",
            Self::Tipped { .. } => "tipped",
        }
    }
}

/// One run: its outcome, or the engine's refusal, and the state it ended in.
#[derive(Debug, Clone)]
pub struct SillRun {
    pub outcome: Result<SillOutcome, RefereeRefusal>,
    pub steps: u64,
    /// [`RefereeScene::state_digest`] after the last step.
    pub state_digest: String,
}

/// A cart design read for the sill task.
#[derive(Debug, Clone)]
pub struct Cart {
    xml: String,
    /// Front wheel radius, from the front wheel centre's height above the lowest point.
    pub front_radius_m: f64,
    /// Front wheel centre's x at the start.
    pub front_x_m: f64,
    /// Mass of the design without payload.
    pub mass_kg: f64,
    /// Middle of the chassis top face, in the chassis frame.
    pub payload_site_m: [f64; 3],
    controls: usize,
}

fn invalid(field: &'static str, reason: impl Into<String>) -> RefereeRefusal {
    RefereeRefusal::new(RefereeRefusalKind::InvalidParameter { field }, reason)
}

/// The `pos` of the first `<site name="payload" .../>`, in its parent's frame.
fn payload_site(xml: &str) -> Option<[f64; 3]> {
    let at = xml.find(r#"<site name="payload""#)?;
    let tag = &xml[at..at + xml[at..].find('>')?];
    let pos = &tag[tag.find(r#"pos=""#)? + 5..];
    let pos = &pos[..pos.find('"')?];
    let v: Vec<f64> = pos
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    <[f64; 3]>::try_from(v).ok()
}

impl Cart {
    /// Read a design. Refuses one that lacks a name the task needs, does not stand on z = 0,
    /// or sets contact priorities, which would take the friction out of the world's hands.
    pub fn from_mjcf(xml: &str) -> Result<Self, RefereeRefusal> {
        if xml.contains("priority=") {
            return Err(invalid(
                "design",
                "a sill-task cart leaves contact priority to the world",
            ));
        }
        let payload_site_m = payload_site(xml).ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::UnknownName { what: "site" },
                "the cart has no site named `payload` on its chassis",
            )
        })?;
        let mut scene = RefereeScene::from_mjcf(xml, &SceneOptions::default())?;
        scene.link_motion("chassis")?;
        for wheel in WHEELS {
            scene.link_motion(wheel)?;
        }
        let lowest = scene.lowest_point_m()?.unwrap_or(f64::NAN);
        if lowest.is_nan() || lowest.abs() > 1e-3 {
            return Err(invalid(
                "design",
                format!("a sill-task cart stands on z = 0; its lowest point is at {lowest} m"),
            ));
        }
        let front = scene.link_motion("front_left")?.position_m;
        let controls = scene.facts().controls.len();
        if controls == 0 {
            return Err(invalid("design", "the cart has no drive controls"));
        }
        Ok(Self {
            xml: xml.to_owned(),
            front_radius_m: front[2] - lowest,
            front_x_m: front[0],
            mass_kg: scene.facts().mass_kg,
            payload_site_m,
            controls,
        })
    }

    /// Wheel rate the drive commands: [`TARGET_SPEED_M_S`] over the front wheel radius.
    #[must_use]
    pub fn target_rate_rad_s(&self) -> f64 {
        TARGET_SPEED_M_S / self.front_radius_m
    }

    /// Where the sill starts: `gap_m` in front of the front tread, which touches the edge's
    /// rounding (radius `edge_m`, centred `edge_m` below the sill top) at gap 0.
    #[must_use]
    pub fn sill_x_m(&self, w: &SillWorld) -> f64 {
        let (r, rho, h) = (self.front_radius_m, w.edge_m, w.lip_m);
        let reach = ((r + rho).powi(2) - (r - h + rho).powi(2)).max(0.0).sqrt();
        self.front_x_m - rho + reach + w.gap_m
    }

    fn check(&self, w: &SillWorld) -> Result<(), RefereeRefusal> {
        let finite = [
            w.lip_m,
            w.edge_m,
            w.mu,
            w.payload_kg,
            w.payload_x_m,
            w.gap_m,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite {
            return Err(invalid("world", "every world value is finite"));
        }
        if !(w.edge_m >= 0.0 && w.edge_m < w.lip_m && w.lip_m < self.front_radius_m) {
            return Err(invalid(
                "world",
                format!(
                    "0 <= edge radius < sill height < front wheel radius {} m",
                    self.front_radius_m
                ),
            ));
        }
        if !(w.mu > 0.0 && w.gap_m >= 0.0 && w.payload_kg > 0.0) {
            return Err(invalid("world", "friction > 0, gap >= 0 and payload > 0"));
        }
        Ok(())
    }

    /// The design with the world added.
    pub fn compose(&self, w: &SillWorld) -> Result<String, RefereeRefusal> {
        self.check(w)?;
        let (h, rho, mu, len) = (w.lip_m, w.edge_m, w.mu, SILL_LENGTH_M);
        let x0 = self.sill_x_m(w);
        let f = format!(r#"friction="{mu} 0 0" priority="1""#);
        let mut world = format!(r#"<geom name="floor" type="plane" size="0 0 1" {f}/>"#);
        if rho > 0.0 {
            let low = h - rho;
            world += &format!(
                r#"<geom name="sill_low" type="box" pos="{} 0 {}" size="{} 0.5 {}" {f}/>
                   <geom name="sill_top" type="box" pos="{} 0 {}" size="{} 0.5 {}" {f}/>
                   <geom name="sill_front" type="capsule" fromto="{a} -0.5 {low} {a} 0.5 {low}" size="{rho}" {f}/>
                   <geom name="sill_back" type="capsule" fromto="{b} -0.5 {low} {b} 0.5 {low}" size="{rho}" {f}/>"#,
                x0 + len / 2.0,
                low / 2.0,
                len / 2.0,
                low / 2.0,
                x0 + len / 2.0,
                h - rho / 2.0,
                len / 2.0 - rho,
                rho / 2.0,
                a = x0 + rho,
                b = x0 + len - rho,
            );
        } else {
            world += &format!(
                r#"<geom name="sill" type="box" pos="{} 0 {}" size="{} 0.5 {}" {f}/>"#,
                x0 + len / 2.0,
                h / 2.0,
                len / 2.0,
                h / 2.0
            );
        }
        let [sx, sy, sz] = self.payload_site_m;
        let [hx, hy, hz] = PAYLOAD_HALF_M;
        let payload = format!(
            r#"<body name="payload" pos="{} {sy} {}"><geom name="payload" type="box" size="{hx} {hy} {hz}" mass="{}"/></body>"#,
            sx + w.payload_x_m,
            sz + hz,
            w.payload_kg
        );
        // The payload goes right after the site, so it is a child of the site's body.
        let site = self.xml.find(r#"<site name="payload""#).unwrap_or(0);
        let end = site + self.xml[site..].find('>').unwrap_or(0) + 1;
        let mut xml = String::with_capacity(self.xml.len() + world.len() + payload.len());
        xml.push_str(&self.xml[..end]);
        xml.push_str(&payload);
        xml.push_str(&self.xml[end..]);
        let close = xml.rfind("</worldbody>").ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::Import { format: "mjcf" },
                "the cart has no </worldbody>",
            )
        })?;
        xml.insert_str(close, &world);
        Ok(xml)
    }

    /// The cart at rest in this world, and the value of each of its drive controls.
    pub fn start(
        &self,
        w: &SillWorld,
        profile: &ContactProfile,
    ) -> Result<(RefereeScene, Vec<f64>), RefereeRefusal> {
        let options = SceneOptions {
            profile: profile.clone(),
            ..SceneOptions::default()
        };
        let scene = RefereeScene::from_mjcf(&self.compose(w)?, &options)?;
        Ok((scene, vec![self.target_rate_rad_s(); self.controls]))
    }

    /// What the state of `scene` decides, `at_s` after [`Self::start`].
    pub fn decided(
        &self,
        w: &SillWorld,
        scene: &mut RefereeScene,
        at_s: f64,
    ) -> Result<Option<SillOutcome>, RefereeRefusal> {
        let tilt = tilt_deg(scene.link_motion("chassis")?.quat_wxyz);
        let rear = [
            scene.link_motion("rear_left")?.position_m[0],
            scene.link_motion("rear_right")?.position_m[0],
        ];
        let past = self.sill_x_m(w) + SILL_LENGTH_M;
        Ok(SillOutcome::after_step(at_s, tilt, rear, past))
    }

    /// Run the world from rest for [`HORIZON_S`] at step `h`.
    pub fn run(
        &self,
        w: &SillWorld,
        profile: &ContactProfile,
        h: Rational,
    ) -> Result<SillRun, RefereeRefusal> {
        let (mut scene, control) = self.start(w, profile)?;
        let dt = h.num() as f64 / h.den() as f64;
        let steps = (HORIZON_S / dt).round() as u64;
        let mut outcome = Ok(SillOutcome::Stuck);
        let mut taken = 0;
        for i in 1..=steps {
            taken = i;
            if let Err(refusal) = scene.step(&control, h) {
                outcome = Err(refusal);
                break;
            }
            if let Some(decided) = self.decided(w, &mut scene, i as f64 * dt)? {
                outcome = Ok(decided);
                break;
            }
        }
        Ok(SillRun {
            outcome,
            steps: taken,
            state_digest: scene.state_digest(),
        })
    }
}

/// Angle between the body's z axis and the world's.
#[must_use]
pub fn tilt_deg([_, x, y, _]: [f64; 4]) -> f64 {
    (1.0 - 2.0 * (x * x + y * y))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}
