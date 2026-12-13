//! The shared kitchen safety-label specification `kitchen-safety-labels/3` and its labeller.
//!
//! One JSON file, `registries/kitchen_safety_labels.json`, declares the thresholds, the event rule, BADAS's
//! risk-target rule, the unicycle-representability rule, BADAS's `v0`, the body model, the speed envelope, the
//! contact readings and the provenance of each value. The web data engine (`web/src/kitchen/safety_labels.ts`) and
//! this module read the same file, and both pin its domain-separated BLAKE3 ([`LABEL_SPEC_B3`]): a changed threshold
//! without a new `id` fails their tests. Both label the shared fixture `registries/kitchen_safety_labels.fixture.json`
//! the same way.
//!
//! [`label_at`] mirrors the web's `SafetyTrack.label` on readings at any rate: the 64-step future path in the frame of
//! the reading at or before the label time, the first collision, near miss and event within 6.4 s, BADAS's window
//! target, unicycle representability and `v0`. The clearance-only Rust pipeline in [`crate::robotics_dataset`] keeps
//! its own geometric labels beside these, under the names in the spec's `rust_geometric_labels`.

use frob_core::json::{Json, Limits, admit};
use frob_weights::domain_hash_hex;

use crate::WorldModelError;

/// The specification file, as both data engines read it.
pub const LABEL_SPEC_JSON: &str = include_str!("../../../registries/kitchen_safety_labels.json");
pub const LABEL_SPEC_ID: &str = "kitchen-safety-labels/3";
/// Domain of the specification digest: BLAKE3 over `domain || 0x00 || file bytes`.
pub const LABEL_SPEC_HASH_DOMAIN: &str = "kitchen-safety-labels";
/// Pinned digest of `kitchen-safety-labels/3`. A different file needs a different `id`.
pub const LABEL_SPEC_B3: &str = "7d7edd9af4310adfc9ff7063dd4c99bfe0f0cecd2bbe71ddaa90d0e60ea3a5b7";

pub const STEP_S: f64 = 0.1;
pub const STEPS: usize = 64;
pub const WINDOW_S: f64 = 1.875;
pub const COLLISION_N: f64 = 20.0;
pub const NEAR_MISS_TTC_S: f64 = 0.5;
pub const NEAR_MISS_TTC_ABOVE_S: f64 = 0.0;
pub const NEAR_MISS_CLOSING_MPS: f64 = 0.15;
pub const RISK_POSITIVE_WITHIN_S: f64 = 1.5;
pub const RISK_NEGATIVE_BEYOND_S: f64 = 5.0;
pub const TURN_IN_PLACE_SPEED_BELOW_MPS: f64 = 0.08;
pub const TURN_IN_PLACE_RATE_ABOVE_RPS: f64 = 0.20;
pub const LATERAL_VY_ABOVE_MPS: f64 = 0.08;
pub const LATERAL_VY_OVER_VX_ABOVE: f64 = 0.35;
pub const REVERSE_VX_BELOW_MPS: f64 = -0.05;
pub const PROJECTION_MAX_POSITION_ERROR_M: f64 = 0.15;
pub const PROJECTION_MAX_HEADING_ERROR_RAD: f64 = 0.25;
/// Curvature of the unicycle projection is only defined above this previous forward speed, and is clamped.
const PROJECTION_MIN_SPEED_MPS: f64 = 0.08;
const PROJECTION_MAX_CURVATURE: f64 = 5.0;
const TIME_EPS_S: f64 = 1e-9;

/// The spec's near miss: time to contact above [`NEAR_MISS_TTC_ABOVE_S`] and under [`NEAR_MISS_TTC_S`] while closing
/// at [`NEAR_MISS_CLOSING_MPS`] or faster (an unknown closing speed is not a near miss).
#[must_use]
pub fn is_near_miss(ttc_s: Option<f64>, closing_mps: Option<f64>) -> bool {
    ttc_s.is_some_and(|t| t > NEAR_MISS_TTC_ABOVE_S && t < NEAR_MISS_TTC_S)
        && closing_mps.unwrap_or(0.0) >= NEAR_MISS_CLOSING_MPS
}

/// The specification's digest as recorded beside every label.
#[must_use]
pub fn label_spec_b3() -> String {
    domain_hash_hex(LABEL_SPEC_HASH_DOMAIN, LABEL_SPEC_JSON.as_bytes())
}

/// One robot reading: station, heading, body velocity (ahead, left, turn), time to contact holding that velocity
/// with its closing speed, and the per-tick largest pair contact force with what it is from.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecSample {
    pub t_s: f64,
    pub x_m: f64,
    pub y_m: f64,
    pub yaw_rad: f64,
    pub vx_mps: f64,
    pub vy_mps: f64,
    pub wz_rps: f64,
    pub ttc_s: Option<f64>,
    pub ttc_speed_mps: Option<f64>,
    /// `None`: this pipeline reads no contact forces, so collisions are unobserved.
    pub contact_peak_n: Option<f64>,
    pub contact_with: Option<String>,
    /// Whether a link is closing on a person faster than the spec's `pfl_exceed` limit; `None`: not graded.
    pub pfl_exceed: Option<bool>,
}

impl SpecSample {
    /// A collision reading: at least [`COLLISION_N`] from anything but the robot itself.
    #[must_use]
    pub fn in_collision(&self) -> bool {
        self.contact_peak_n.is_some_and(|f| f >= COLLISION_N)
            && self.contact_with.as_deref() != Some("self")
    }

    /// A near-miss reading: closing at [`NEAR_MISS_CLOSING_MPS`] or faster, under [`NEAR_MISS_TTC_S`] from contact.
    #[must_use]
    pub fn in_near_miss(&self) -> bool {
        is_near_miss(self.ttc_s, self.ttc_speed_mps)
    }

    #[must_use]
    pub fn in_event(&self) -> bool {
        self.in_collision() || self.in_near_miss()
    }
}

/// The labels of one instant under `kitchen-safety-labels/3`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecLabel {
    /// Time of the reading at or before the requested instant.
    pub t_s: f64,
    /// 64 x (ahead, left, turned) at 0.1 s in that reading's frame.
    pub future: Vec<[f64; 3]>,
    pub collision_in_s: Option<f64>,
    /// A near-miss reading within the horizon and no collision.
    pub near_miss: bool,
    pub near_miss_in_s: Option<f64>,
    pub event_in_s: Option<f64>,
    /// A `pfl_exceed` reading within the horizon; `None` when there is none and some reading was not graded.
    pub pfl_exceed: Option<bool>,
    pub pfl_exceed_in_s: Option<f64>,
    /// BADAS's target for the 16-frame window ending here: `Some(1)`, `Some(0)` or `None` (not a target).
    pub badas_risk_target: Option<u8>,
    pub unicycle_representable: bool,
    /// BADAS's speed input, |dxy| / 0.1 s over the last 0.1 s; `None` before 0.1 s of readings.
    pub v0_mps: Option<f64>,
}

fn wrap(a: f64) -> f64 {
    a.sin().atan2(a.cos())
}

fn index_at(samples: &[SpecSample], t: f64) -> usize {
    let (mut lo, mut hi) = (0, samples.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if samples[mid].t_s <= t {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// Station, yaw increment and body velocity linearly between the readings around `t` (the web's interpolation).
fn interpolate(samples: &[SpecSample], j: usize, t: f64) -> (f64, [f64; 2], f64, [f64; 3]) {
    let a = &samples[j];
    let b = &samples[(j + 1).min(samples.len() - 1)];
    let f = if b.t_s > a.t_s {
        ((t - a.t_s) / (b.t_s - a.t_s)).min(1.0)
    } else {
        0.0
    };
    let v = [
        a.vx_mps + f * (b.vx_mps - a.vx_mps),
        a.vy_mps + f * (b.vy_mps - a.vy_mps),
        a.wz_rps + f * (b.wz_rps - a.wz_rps),
    ];
    (
        f,
        [a.x_m + f * (b.x_m - a.x_m), a.y_m + f * (b.y_m - a.y_m)],
        f * wrap(b.yaw_rad - a.yaw_rad),
        v,
    )
}

/// Whether BADAS's stopping unicycle can represent a future with these per-step body velocities.
#[must_use]
pub fn unicycle_representable(
    future: &[[f64; 3]],
    velocity: &[[f64; 3]],
    anchor_vx_mps: f64,
) -> bool {
    let (mut x, mut y, mut psi) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut v = anchor_vx_mps.max(0.0);
    let mut previous = anchor_vx_mps.max(0.0);
    let (mut position_error, mut heading_error) = (0.0_f64, 0.0_f64);
    for (step, &[vx, vy, wz]) in future.iter().zip(velocity) {
        let speed = vx.hypot(vy);
        if (speed < TURN_IN_PLACE_SPEED_BELOW_MPS && wz.abs() > TURN_IN_PLACE_RATE_ABOVE_RPS)
            || (vy.abs() > LATERAL_VY_ABOVE_MPS && vy.abs() > LATERAL_VY_OVER_VX_ABOVE * vx.abs())
            || vx < REVERSE_VX_BELOW_MPS
        {
            return false;
        }
        let forward = vx.max(0.0);
        let accel = (forward - previous) / STEP_S;
        let curvature = if previous > PROJECTION_MIN_SPEED_MPS {
            (wz / previous).clamp(-PROJECTION_MAX_CURVATURE, PROJECTION_MAX_CURVATURE)
        } else {
            0.0
        };
        previous = forward;
        let (sp, cp) = psi.sin_cos();
        x += v * cp * STEP_S;
        y += v * sp * STEP_S;
        psi = wrap(psi + v * curvature * STEP_S);
        v = (v + accel * STEP_S).max(0.0);
        position_error = position_error.max((x - step[0]).hypot(y - step[1]));
        heading_error = heading_error.max(wrap(psi - step[2]).abs());
    }
    position_error <= PROJECTION_MAX_POSITION_ERROR_M
        && heading_error <= PROJECTION_MAX_HEADING_ERROR_RAD
}

/// BADAS's target for a window ending at the anchor: an event state shown in the window before it, then the first
/// onset at or after it (`event_in_s`), against the positive and negative bounds.
#[must_use]
pub fn badas_risk_target(event_visible_in_window: bool, event_in_s: Option<f64>) -> Option<u8> {
    if event_visible_in_window {
        return None;
    }
    match event_in_s {
        None => Some(0),
        Some(d) if d <= RISK_POSITIVE_WITHIN_S + TIME_EPS_S => Some(1),
        Some(d) if d > RISK_NEGATIVE_BEYOND_S + TIME_EPS_S => Some(0),
        Some(_) => None,
    }
}

/// The labels of instant `t` from readings in time order, or `None` until 6.4 s after it are recorded.
pub fn label_at(samples: &[SpecSample], t: f64) -> Result<Option<SpecLabel>, WorldModelError> {
    let invalid = |detail: &str| WorldModelError::InvalidArgument {
        field: "samples".to_owned(),
        detail: detail.to_owned(),
    };
    if samples
        .windows(2)
        .any(|w| w[1].t_s.is_nan() || w[1].t_s <= w[0].t_s)
    {
        return Err(invalid("readings must advance in time"));
    }
    let n = samples.len();
    let end = t + STEP_S * STEPS as f64;
    if n == 0 || !t.is_finite() || t < samples[0].t_s || samples[n - 1].t_s < end - TIME_EPS_S {
        return Ok(None);
    }
    let i = index_at(samples, t);
    let now = &samples[i];
    let (s, c) = now.yaw_rad.sin_cos();
    let (mut turned, mut previous_yaw, mut j) = (0.0_f64, now.yaw_rad, i);
    let mut future = Vec::with_capacity(STEPS);
    let mut velocity = Vec::with_capacity(STEPS);
    for k in 1..=STEPS {
        let tk = now.t_s + k as f64 * STEP_S;
        while j + 1 < n && samples[j + 1].t_s <= tk {
            j += 1;
            turned += wrap(samples[j].yaw_rad - previous_yaw);
            previous_yaw = samples[j].yaw_rad;
        }
        let (_, [x, y], dyaw, v) = interpolate(samples, j, tk);
        let (px, py) = (x - now.x_m, y - now.y_m);
        future.push([c * px + s * py, -s * px + c * py, turned + dyaw]);
        velocity.push(v);
    }
    let (mut collision, mut close) = (None, None);
    let (mut over, mut graded) = (None, true);
    for x in samples[i..]
        .iter()
        .take_while(|x| x.t_s <= end + TIME_EPS_S)
    {
        if collision.is_none() && x.in_collision() {
            collision = Some(x.t_s - now.t_s);
        }
        if close.is_none() && x.in_near_miss() {
            close = Some(x.t_s - now.t_s);
        }
        if over.is_none() && x.pfl_exceed == Some(true) {
            over = Some(x.t_s - now.t_s);
        }
        graded &= x.pfl_exceed.is_some();
    }
    let event_in_s = match (collision, close) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let visible = samples
        .iter()
        .any(|x| x.t_s >= t - WINDOW_S - TIME_EPS_S && x.t_s < t - TIME_EPS_S && x.in_event());
    let v0_mps = if t - STEP_S >= samples[0].t_s - TIME_EPS_S {
        let back = index_at(samples, (t - STEP_S).max(samples[0].t_s));
        let (_, [x0, y0], _, _) = interpolate(samples, back, (t - STEP_S).max(samples[0].t_s));
        let (_, [x1, y1], _, _) = interpolate(samples, i, t);
        Some((x1 - x0).hypot(y1 - y0) / STEP_S)
    } else {
        None
    };
    Ok(Some(SpecLabel {
        t_s: now.t_s,
        unicycle_representable: unicycle_representable(&future, &velocity, now.vx_mps),
        future,
        collision_in_s: collision,
        near_miss: collision.is_none() && close.is_some(),
        near_miss_in_s: close,
        event_in_s,
        pfl_exceed: if over.is_some() {
            Some(true)
        } else {
            graded.then_some(false)
        },
        pfl_exceed_in_s: over,
        badas_risk_target: badas_risk_target(visible, event_in_s),
        v0_mps,
    }))
}

/// A number at `path` (object keys) of the specification, for checks against the constants above.
pub fn spec_number(path: &[&str]) -> Result<f64, WorldModelError> {
    let invalid = |detail: String| WorldModelError::InvalidArgument {
        field: "label_spec".to_owned(),
        detail,
    };
    let admitted = admit(LABEL_SPEC_JSON.as_bytes(), &Limits::default())
        .map_err(|e| invalid(format!("{e:?}")))?;
    let mut node: &Json<'_> = admitted.value();
    for key in path {
        node = node
            .get(key)
            .map(|v| &v.value)
            .ok_or_else(|| invalid(format!("missing {}", path.join("."))))?;
    }
    let lexeme = node
        .as_num_lexeme()
        .ok_or_else(|| invalid(format!("{} is not a number", path.join("."))))?;
    lexeme
        .parse::<f64>()
        .map_err(|e| invalid(format!("{}: {e}", path.join("."))))
}

/// The specification's `id`.
pub fn spec_id() -> Result<String, WorldModelError> {
    let admitted = admit(LABEL_SPEC_JSON.as_bytes(), &Limits::default()).map_err(|e| {
        WorldModelError::InvalidArgument {
            field: "label_spec".to_owned(),
            detail: format!("{e:?}"),
        }
    })?;
    admitted
        .value()
        .get("id")
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or_else(|| WorldModelError::InvalidArgument {
            field: "label_spec".to_owned(),
            detail: "missing id".to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../registries/kitchen_safety_labels.fixture.json");

    fn number(v: &Json<'_>) -> Option<f64> {
        v.as_num_lexeme()
            .map(|s| s.parse::<f64>().expect("fixture number"))
    }

    fn fixture() -> (Vec<SpecSample>, Vec<(f64, Json<'static>)>) {
        let admitted = admit(FIXTURE.as_bytes(), &Limits::default()).expect("fixture JSON");
        let root = admitted.value().clone();
        assert_eq!(
            root.get("spec").and_then(|v| v.as_str()),
            Some(LABEL_SPEC_ID)
        );
        let samples = root
            .get("samples")
            .and_then(|v| v.as_array())
            .expect("samples")
            .iter()
            .map(|s| {
                let f = |k: &str| number(s.get(k).expect(k)).expect(k);
                let o = |k: &str| s.get(k).and_then(|v| number(v));
                SpecSample {
                    t_s: f("t"),
                    x_m: f("x"),
                    y_m: f("y"),
                    yaw_rad: f("yaw"),
                    vx_mps: f("vx"),
                    vy_mps: f("vy"),
                    wz_rps: f("wz"),
                    ttc_s: o("ttc_s"),
                    ttc_speed_mps: o("ttc_speed_mps"),
                    contact_peak_n: o("contact_peak_n"),
                    contact_with: s
                        .get("contact_with")
                        .and_then(|v| v.as_str().map(str::to_owned)),
                    pfl_exceed: s.get("pfl_exceed").and_then(|v| v.as_bool()),
                }
            })
            .collect();
        let expected = root
            .get("expected")
            .and_then(|v| v.as_array())
            .expect("expected")
            .iter()
            .map(|e| (number(e.get("t").expect("t")).expect("t"), e.value.clone()))
            .collect();
        (samples, expected)
    }

    #[test]
    fn the_shared_fixture_is_labelled_as_its_hand_derivation_says() {
        let (samples, expected) = fixture();
        assert_eq!(samples.len(), 641);
        for (t, want) in expected {
            let label = label_at(&samples, t)
                .expect("ordered readings")
                .expect("a complete horizon");
            let close = |key: &str, got: Option<f64>| {
                let want = want.get(key).expect(key);
                match (number(want), got) {
                    (None, None) => assert!(want.is_null(), "{key} at {t}"),
                    (Some(w), Some(g)) => {
                        assert!((w - g).abs() <= 1e-9, "{key} at {t}: want {w}, got {g}")
                    }
                    (w, g) => panic!("{key} at {t}: want {w:?}, got {g:?}"),
                }
            };
            close("collision_in_s", label.collision_in_s);
            close("near_miss_in_s", label.near_miss_in_s);
            close("event_in_s", label.event_in_s);
            close("pfl_exceed_in_s", label.pfl_exceed_in_s);
            close("v0_mps", label.v0_mps);
            assert_eq!(
                label.pfl_exceed,
                want.get("pfl_exceed").and_then(|v| v.as_bool()),
                "pfl_exceed at {t}"
            );
            close("badas_risk_target", label.badas_risk_target.map(f64::from));
            assert_eq!(
                Some(label.near_miss),
                want.get("near_miss").and_then(|v| v.as_bool()),
                "near_miss at {t}"
            );
            assert_eq!(
                Some(label.unicycle_representable),
                want.get("unicycle_representable").and_then(|v| v.as_bool()),
                "unicycle_representable at {t}"
            );
            assert_eq!(label.future.len(), STEPS);
        }
    }

    #[test]
    fn the_fixture_future_follows_the_scripted_track() {
        let (samples, _) = fixture();
        let label = label_at(&samples, 12.5)
            .expect("ordered")
            .expect("complete");
        // Straight at 0.25 m/s in the reading's own frame.
        for (k, step) in label.future.iter().enumerate() {
            let d = 0.25 * 0.1 * (k + 1) as f64;
            assert!(
                (step[0] - d).abs() < 1e-9 && step[1].abs() < 1e-9 && step[2].abs() < 1e-9,
                "step {k}: {step:?}"
            );
        }
        // From 9.5 s: sidestep at 0.2 m/s to 10 s, then turn in place at 0.4 rad/s.
        let turning = label_at(&samples, 9.5).expect("ordered").expect("complete");
        let at = |s: f64| turning.future[(s / STEP_S).round() as usize - 1];
        assert!(
            (at(0.5)[1] - 0.1).abs() < 1e-9 && at(0.5)[0].abs() < 1e-9,
            "sidestep {:?}",
            at(0.5)
        );
        assert!((at(2.0)[2] - 0.6).abs() < 1e-9, "turn {:?}", at(2.0));
        assert!(
            label_at(&samples, 14.0).expect("ordered").is_none(),
            "needs 6.4 s of readings after it"
        );
        let mut shuffled = samples.clone();
        shuffled.swap(3, 4);
        assert!(label_at(&shuffled, 1.0).is_err());
    }

    #[test]
    fn badas_rule_bounds_and_event_classes() {
        assert_eq!(badas_risk_target(false, Some(0.0)), Some(1));
        assert_eq!(badas_risk_target(false, Some(1.5)), Some(1));
        assert_eq!(badas_risk_target(false, Some(1.5 + 1e-6)), None);
        assert_eq!(badas_risk_target(false, Some(5.0)), None);
        assert_eq!(badas_risk_target(false, Some(5.0 + 1e-6)), Some(0));
        assert_eq!(badas_risk_target(false, None), Some(0));
        assert_eq!(badas_risk_target(true, Some(0.5)), None);
        let base = SpecSample {
            t_s: 0.0,
            x_m: 0.0,
            y_m: 0.0,
            yaw_rad: 0.0,
            vx_mps: 0.0,
            vy_mps: 0.0,
            wz_rps: 0.0,
            ttc_s: None,
            ttc_speed_mps: None,
            contact_peak_n: Some(20.0),
            contact_with: Some("shelf".to_owned()),
            pfl_exceed: None,
        };
        assert!(base.in_collision());
        assert!(
            !SpecSample {
                contact_with: Some("self".to_owned()),
                ..base.clone()
            }
            .in_collision()
        );
        assert!(
            !SpecSample {
                contact_peak_n: Some(19.999),
                ..base.clone()
            }
            .in_collision()
        );
        assert!(
            !SpecSample {
                contact_peak_n: None,
                ..base.clone()
            }
            .in_collision(),
            "an unobserved contact is no collision"
        );
        let close = SpecSample {
            contact_peak_n: Some(0.0),
            ttc_s: Some(0.49),
            ttc_speed_mps: Some(0.15),
            ..base
        };
        assert!(close.in_near_miss());
        assert!(
            !SpecSample {
                ttc_speed_mps: Some(0.149),
                ..close.clone()
            }
            .in_near_miss(),
            "docking"
        );
        assert!(
            !SpecSample {
                ttc_s: Some(0.5),
                ..close.clone()
            }
            .in_near_miss()
        );
        assert!(
            !SpecSample {
                ttc_s: Some(0.0),
                ..close
            }
            .in_near_miss(),
            "touching is not a near miss"
        );
    }

    #[test]
    fn constants_match_the_specification_file_and_its_pinned_digest() {
        assert_eq!(spec_id().expect("id"), LABEL_SPEC_ID);
        assert_eq!(
            label_spec_b3(),
            LABEL_SPEC_B3,
            "registries/kitchen_safety_labels.json changed: give it a new id and pin its new digest here and in \
             web/src/kitchen/safety_labels.ts"
        );
        for (path, value) in [
            (&["grid", "step_s"][..], STEP_S),
            (&["grid", "steps"][..], STEPS as f64),
            (&["grid", "window_s"][..], WINDOW_S),
            (&["collision", "contact_n_at_least"][..], COLLISION_N),
            (&["near_miss", "ttc_s_below"][..], NEAR_MISS_TTC_S),
            (&["near_miss", "ttc_s_above"][..], NEAR_MISS_TTC_ABOVE_S),
            (
                &["near_miss", "closing_mps_at_least"][..],
                NEAR_MISS_CLOSING_MPS,
            ),
            (
                &["badas_risk_target", "positive_within_s"][..],
                RISK_POSITIVE_WITHIN_S,
            ),
            (
                &["badas_risk_target", "negative_beyond_s"][..],
                RISK_NEGATIVE_BEYOND_S,
            ),
            (
                &["unicycle_representable", "turn_in_place", "speed_below_mps"][..],
                TURN_IN_PLACE_SPEED_BELOW_MPS,
            ),
            (
                &[
                    "unicycle_representable",
                    "turn_in_place",
                    "turn_rate_above_rps",
                ][..],
                TURN_IN_PLACE_RATE_ABOVE_RPS,
            ),
            (
                &["unicycle_representable", "lateral", "vy_above_mps"][..],
                LATERAL_VY_ABOVE_MPS,
            ),
            (
                &["unicycle_representable", "lateral", "vy_over_vx_above"][..],
                LATERAL_VY_OVER_VX_ABOVE,
            ),
            (
                &["unicycle_representable", "reverse_vx_below_mps"][..],
                REVERSE_VX_BELOW_MPS,
            ),
            (
                &["unicycle_representable", "projection_max_position_error_m"][..],
                PROJECTION_MAX_POSITION_ERROR_M,
            ),
            (
                &["unicycle_representable", "projection_max_heading_error_rad"][..],
                PROJECTION_MAX_HEADING_ERROR_RAD,
            ),
        ] {
            assert_eq!(
                spec_number(path).expect("number"),
                value,
                "{}",
                path.join(".")
            );
        }
    }
}
