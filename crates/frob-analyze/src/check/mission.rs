//! What a mission file (`frob.task/1`) asks of a robot that stands still.
//!
//! The reader of missions (`frob-spec`) refuses what is wrong and gives every value over all worlds; this takes the hard end
//! of each. What a file says and this check does not judge is listed, so that nobody reads silence as a pass.
use super::{From, Given, Site};
use frob_core::json::{Json, Limits, admit};
use frob_scene::terrain::Family;
use frob_spec::task::{
    TaskError, read_world,
    world::{Source, Span, WorldSpec},
};

pub type MissionError = TaskError;
type Result<T> = std::result::Result<T, MissionError>;

/// The world of a mission as the check needs it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mission {
    pub site: Site,
    /// The heaviest payload, with its unit. `None`: the file states none, and the check takes the one that the design is
    /// rated for.
    pub payload: Option<String>,
    /// Sections and values of the file that this check does not judge.
    pub unread: Vec<String>,
}

/// Values that the check uses on any ground.
const GENERAL: [&str; 6] = [
    "payload",
    "slope",
    "friction",
    "speed",
    "acceleration",
    "lip",
];

/// The grounds with a step up: how high it is, by how much single ones differ, and how round their edges are.
struct Step {
    family: Family,
    height: &'static str,
    spread: Option<&'static str>,
    edge: &'static str,
}
const STEPS: [Step; 2] = [
    Step {
        family: Family::Lip,
        height: "height",
        spread: None,
        edge: "edge_radius",
    },
    Step {
        family: Family::Stairs,
        height: "rise",
        spread: Some("rise_spread"),
        edge: "nosing_radius",
    },
];

fn judged(family: Option<Family>, name: &str) -> bool {
    let of_a_step = |s: &Step| {
        family.is_none_or(|f| f == s.family)
            && (name == s.height || Some(name) == s.spread || name == s.edge)
    };
    GENERAL.contains(&name) || STEPS.iter().any(of_a_step)
}

fn given(value: f64, source: Source) -> Given<f64> {
    let from = match source {
        Source::Generator => From::Default,
        Source::Stated => From::Mission,
        Source::Range => From::Range,
    };
    Given { value, from }
}
fn high(s: Span) -> Given<f64> {
    given(s.high, s.source)
}
fn low(s: Span) -> Given<f64> {
    given(s.low, s.source)
}

fn refuse<T>(field: &str, observed: impl ToString, required: impl ToString) -> Result<T> {
    Err(TaskError {
        field: field.into(),
        observed: observed.to_string(),
        required: required.to_string(),
    })
}

/// The steps on the way with their edges, the highest first. A lower one is listed only if its edge is sharper than on all
/// higher ones: a wheel of radius r meets a step of height h and edge radius e as steeply as h / (r + e) says.
fn hardest_steps(world: &WorldSpec, usual_edge: Given<f64>) -> Vec<[Given<f64>; 2]> {
    let mut all: Vec<[Given<f64>; 2]> = Vec::new();
    for step in &STEPS {
        let of = |name: &str| world.along(step.family, name);
        let spreads = step.spread.map(of).unwrap_or_default();
        let edges = of(step.edge);
        for (i, height) in of(step.height).into_iter().enumerate() {
            let most = match spreads.get(i) {
                Some(s) => given(height.high + s.high, height.source.max(s.source)),
                None => high(height),
            };
            all.push([most, edges.get(i).copied().map_or(usual_edge, low)]);
        }
    }
    all.sort_by(|[h, e], [k, f]| {
        k.value
            .total_cmp(&h.value)
            .then(e.value.total_cmp(&f.value))
    });
    let mut sharpest = f64::INFINITY;
    all.retain(|[_, edge]| {
        let sharper = edge.value < sharpest;
        sharpest = sharpest.min(edge.value);
        sharper
    });
    all
}

impl Site {
    /// The hard end of everything that the check of a standing robot needs. What the mission leaves open stays a default.
    fn of(world: &WorldSpec) -> Result<Self> {
        let mut site = Self::default();
        if let Some(speed) = world.span("speed") {
            site.speed_m_s = high(speed);
        }
        if let Some(acceleration) = world.span("acceleration") {
            site.acceleration_m_s2 = high(acceleration);
        } else if site.speed_m_s.value == 0. {
            site.acceleration_m_s2 = Given {
                value: 0.,
                ..site.speed_m_s
            }; // it stays where it is
        }
        let mut most = site.friction;
        if let Some(friction) = world.friction() {
            (site.friction, most) = (low(friction), high(friction));
        }
        if let Some(scale) = world.span("friction_scale") {
            if scale.low < 0. {
                let field = "randomization.friction_scale";
                return refuse(field, scale.low, "a range that does not begin below 0");
            }
            site.friction = given(site.friction.value * scale.low, scale.source);
            most = given(most.value * scale.high, scale.source);
        }
        site.highest_friction = Some(most).filter(|m| m.value > site.friction.value);
        if world.family.is_some() {
            // The kind of ground names all there is: a flat one has neither a slope nor a lip.
            (site.slope_rad, site.lip_height_m) = (Given::mission(0.), Given::mission(0.));
        }
        let slopes = world.along(Family::Slope, "slope").into_iter().map(high);
        if let Some(steepest) = slopes.max_by(|a, b| a.value.total_cmp(&b.value)) {
            site.slope_rad = steepest;
        }
        let mut steps = hardest_steps(world, site.lip_edge_radius_m).into_iter();
        if let Some([height, edge]) = steps.next() {
            (site.lip_height_m, site.lip_edge_radius_m) = (height, edge);
        }
        site.sharper_lips = steps.collect();
        if world.family.is_none() {
            // No ground is built, so nobody has asked yet whether a lip is higher than its rounding (RC2-15).
            let radius = site.lip_edge_radius_m.value;
            for name in ["lip", "height", "rise"] {
                let least = world.ranges.get(name).map(|r| &r.low);
                if let Some(least) = least.or(world.value(name)).filter(|v| v.si <= radius) {
                    let required = format!("more than the edge radius of {} mm", radius * 1e3);
                    return refuse(&format!("world.{name}"), &least.text, required);
                }
            }
        }
        Ok(site)
    }
}

fn names(value: Option<&Json<'_>>) -> Vec<String> {
    let members = value.and_then(Json::as_object).unwrap_or_default();
    members.iter().map(|m| m.name.clone()).collect()
}

/// What a file says and the check does not use.
fn unread(doc: &Json<'_>, world: &WorldSpec) -> Vec<String> {
    // The unevenness of a floor is no step and a slippery patch no slope: a run judges these.
    let of_a_stretch = |place: &str, family: Option<Family>, stated: Vec<String>| {
        let uneven = matches!(
            family,
            Some(Family::Rough | Family::Rubble | Family::Gaps | Family::Patches)
        );
        let ground = family.filter(|_| uneven);
        let ground = ground.map(|f| format!("world.{place}family={}", f.name()));
        let rest = stated
            .into_iter()
            .filter(|n| n != "family" && n != "segments" && !judged(family, n))
            .map(|n| format!("world.{place}{n}"));
        ground.into_iter().chain(rest).collect::<Vec<_>>()
    };
    let section = |name: &str| doc.get(name).map(|m| &m.value);
    let mut out = of_a_stretch("", world.family, names(section("world")));
    let segments = section("world").and_then(|w| w.get("segments")?.value.as_array());
    let segments = segments.unwrap_or_default().iter();
    for (i, (segment, family)) in segments.zip(world.grounds().skip(1)).enumerate() {
        let stated = names(Some(&segment.value));
        out.extend(of_a_stretch(&format!("{}.", i + 1), Some(family), stated));
    }
    let drawn = names(section("randomization")).into_iter();
    let of_the_robot = drawn.filter(|n| n == "mass_scale" || n == "velocity_delta");
    out.extend(of_the_robot.map(|n| format!("randomization.{n}")));
    let used = [
        "schema",
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
        "world",
        "randomization",
    ];
    let sections = names(Some(doc)).into_iter();
    out.extend(sections.filter(|n| !used.contains(&n.as_str())));
    out
}

impl Mission {
    /// Reads a `.ftask` file.
    ///
    /// # Errors
    /// Names the first member that is unknown, has the wrong unit or lies outside its limits.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let world = read_world(bytes)?;
        let doc = match admit(bytes, &Limits::default()) {
            Ok(doc) => doc,
            Err(e) => return refuse("mission", e, "a JSON document"),
        };
        let heaviest = world.ranges.get("payload").map(|r| &r.high);
        let payload = heaviest.or(world.value("payload"));
        Ok(Self {
            site: Site::of(&world)?,
            payload: payload.map(|p| p.text.clone()),
            unread: unread(doc.value(), &world),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rest: &str) -> String {
        format!(
            r#"{{"schema":"frob.task/1","execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false{rest}}}"#
        )
    }
    fn read(rest: &str) -> Result<Mission> {
        Mission::read(file(rest).as_bytes())
    }
    fn refused(rest: &str) -> String {
        let e = read(rest).unwrap_err();
        format!("{} | {} | {}", e.field, e.observed, e.required)
    }

    #[test]
    fn a_lower_step_counts_too_if_its_edge_is_sharper() {
        let course = r#","world":{"family":"course","segments":[
            {"family":"lip","height":"9mm","edge_radius":"2mm"},
            {"family":"lip","height":"12mm","edge_radius":"11mm"},
            {"family":"lip","height":"11.5mm","edge_radius":"2mm"}]}"#;
        let site = read(course).unwrap().site;
        assert_eq!(site.lip_height_m, Given::mission(0.012));
        assert_eq!(site.lip_edge_radius_m, Given::mission(0.011));
        // The third is lower and sharper; the first is lower than that and no sharper.
        assert_eq!(site.sharper_lips.len(), 1, "{:?}", site.sharper_lips);
        let [height, edge] = site.sharper_lips[0];
        assert!((height.value - 0.0115).abs() < 1e-15 && edge == Given::mission(0.002));
    }

    #[test]
    fn stated_values_replace_the_defaults_and_the_rest_stays_marked_as_default() {
        let m = read(r#","world":{"slope":"15deg","friction":"0.6","speed":"3.6km/h","payload":"2kg","duration":"2h"}"#).unwrap();
        assert!((m.site.slope_rad.value - 15f64.to_radians()).abs() < 1e-15);
        assert_eq!(m.site.slope_rad.from, From::Mission);
        assert_eq!(m.site.friction, Given::mission(0.6));
        assert_eq!(m.site.highest_friction, None);
        assert!((m.site.speed_m_s.value - 1.).abs() < 1e-15);
        assert_eq!(m.site.acceleration_m_s2, Site::default().acceleration_m_s2);
        assert_eq!(m.site.lip_height_m, Site::default().lip_height_m);
        assert_eq!(m.payload.as_deref(), Some("2kg"));
        assert_eq!(m.unread, ["world.duration"]);
        assert_eq!(read(r#","world":{}"#).unwrap(), Mission::default());
        // Nobody speeds up to stay where he is, unless the mission says so.
        for (rest, acceleration) in [("", 0.), (r#","acceleration":"2m/s2""#, 2.)] {
            let m = read(&format!(r#","world":{{"speed":"0m/s"{rest}}}"#)).unwrap();
            assert_eq!(m.site.acceleration_m_s2, Given::mission(acceleration));
        }
    }

    #[test]
    fn a_range_gives_its_hard_end_for_every_value() {
        let m = read(
            r#","world":{"friction":0.6,"lip":"14mm","edge_radius":"3mm","payload":"1kg","acceleration":"1m/s2"},
            "randomization":{"friction":{"range":[0.4,0.8],"distribution":"uniform","stream":"floor"},"lip":{"range":["10mm","20mm"]},
            "edge_radius":{"range":["2mm","4mm"]},"payload":{"range":["0kg","2500g"]}}"#,
        )
        .unwrap();
        let at = |value| given(value, Source::Range);
        assert_eq!(m.site.friction, at(0.4));
        assert_eq!(m.site.highest_friction, Some(at(0.8)));
        assert_eq!(m.site.lip_height_m, at(0.02));
        assert_eq!(m.site.lip_edge_radius_m, at(0.002));
        assert_eq!(m.site.acceleration_m_s2, Given::mission(1.));
        assert_eq!(m.payload.as_deref(), Some("2.5kg"));
        // A scale on the friction makes the floor smoother still, down to ice.
        for (scale, friction) in [("[0.5,1]", 0.3), ("[0,1]", 0.)] {
            let rest = format!(
                r#","world":{{"friction":0.6}},"randomization":{{"friction_scale":{scale},"mass_scale":[0.9,1.1]}}"#
            );
            let m = read(&rest).unwrap();
            assert_eq!(m.site.friction, at(friction));
            assert_eq!(m.site.highest_friction, Some(at(0.6)));
            assert_eq!(m.unread, ["randomization.mass_scale"]);
        }
    }

    #[test]
    fn a_family_names_all_there_is_and_a_course_gives_its_hardest_segment() {
        let flat = read(r#","world":{"family":"flat"}"#).unwrap().site;
        assert_eq!(
            (flat.slope_rad, flat.lip_height_m),
            (Given::mission(0.), Given::mission(0.))
        );
        // The floor that a run gets if nobody says how smooth it is.
        assert_eq!(flat.friction, Given::default(0.8));
        let course = r#","world":{"family":"course","segments":[{"family":"slope","slope":"5deg"},{"family":"lip","height":"12mm"},
            {"family":"slope","slope":"9deg"},{"family":"stairs","rise":"170mm","rise_spread":"0mm","nosing_radius":"8mm","count":3}]}"#;
        let m = read(course).unwrap();
        assert!((m.site.slope_rad.value - 9f64.to_radians()).abs() < 1e-15);
        assert_eq!(m.site.lip_height_m, Given::mission(0.17));
        // The edge is that of the highest step and not that of the lip.
        assert_eq!(m.site.lip_edge_radius_m, Given::mission(0.008));
        assert_eq!(m.unread, ["world.4.count"]);
        let ranged =
            format!(r#"{course},"randomization":{{"2.height":{{"range":["5mm","200mm"]}}}}"#);
        let site = read(&ranged).unwrap().site;
        assert_eq!(site.lip_height_m, given(0.2, Source::Range));
        assert_eq!(site.lip_edge_radius_m, Given::default(0.002));
        // Single steps differ by up to 3 mm if nobody says anything.
        let stairs = read(r#","world":{"family":"stairs","rise":"150mm"}"#).unwrap();
        assert!((stairs.site.lip_height_m.value - 0.153).abs() < 1e-15);
        assert_eq!(stairs.site.lip_height_m.from, From::Mission);
        // A slope that is stated beside a lip counts, although the generator lays none.
        let hall = read(r#","world":{"family":"lip","lip":"10mm","slope":"2deg"}"#).unwrap();
        assert!((hall.site.slope_rad.value - 2f64.to_radians()).abs() < 1e-15);
        assert_eq!(hall.site.lip_height_m, Given::mission(0.01));
        // The height of a rough floor is not a lip.
        let rough = read(r#","world":{"family":"rough","rms":"30mm"}"#).unwrap();
        assert_eq!(rough.site.lip_height_m, Given::mission(0.));
        assert_eq!(rough.unread, ["world.family=rough", "world.rms"]);
    }

    #[test]
    fn what_a_file_cannot_mean_is_refused_by_name() {
        for (rest, says) in [
            ("", "world | missing"),
            (r#","world":{"slpoe":"5deg"}"#, "world.slpoe | unknown"),
            (r#","world":{"slope":"5mm"}"#, "world.slope | 5mm |"),
            (r#","world":{"slope":5}"#, "world.slope | 5 |"),
            (r#","world":{"slope":"95deg"}"#, "world.slope | 95deg"),
            (r#","world":{"friction":"-0.1"}"#, "world.friction | -0.1"),
            (r#","world":{"friction":"nan"}"#, "world.friction | nan"),
            (
                r#","world":{"lip":"2mm"}"#,
                "world.lip | 2mm | more than the edge radius of 2 mm",
            ),
            (r#","world":{"family":"ice"}"#, "world.family | ice |"),
            (
                r#","world":{"family":"course","segments":[{"slope":"5deg"}]}"#,
                "world.1.family | missing",
            ),
            (
                r#","world":{},"randomization":{"slope":{"range":["1deg","2deg"]}}"#,
                "randomization.slope | no such value",
            ),
            (
                r#","world":{"slope":"5deg"},"randomization":{"slope":{"range":["6deg","7deg"]}}"#,
                "holds the nominal value 5deg",
            ),
            (
                r#","world":{"slope":"5deg"},"randomization":{"slope":{"range":["5deg"]}}"#,
                "randomization.slope.range",
            ),
            (
                r#","world":{"slope":"5deg"},"randomization":{"slope":{"rnage":[]}}"#,
                "randomization.slope.rnage",
            ),
            (
                r#","world":{"lip":"14mm"},"randomization":{"lip":{"range":["1mm","14mm"]}}"#,
                "world.lip | 1mm | more than",
            ),
            (
                r#","world":{},"randomization":{"friction_scale":[-1,1]}"#,
                "randomization.friction_scale | -1 |",
            ),
            (r#","world":{},"score":1"#, "score | unknown"),
        ] {
            let got = refused(rest);
            assert!(got.contains(says), "{rest}: {got}");
        }
        let signed = file(r#","world":{}"#).replacen("false", "true", 1);
        assert_eq!(
            Mission::read(signed.as_bytes()).unwrap_err().field,
            "execution_authorized"
        );
        let other = file(r#","world":{}"#).replace("frob.task/1", "frob.task/2");
        assert_eq!(Mission::read(other.as_bytes()).unwrap_err().field, "schema");
    }

    #[test]
    fn sections_that_are_not_judged_are_listed() {
        let m = read(r#","world":{"start":{"heading":"5deg"}},"requirements":[],"study":{}"#);
        let m = m.unwrap();
        assert_eq!(m.unread, ["world.start", "requirements", "study"]);
        assert_eq!(m.site, Site::default());
    }
}
