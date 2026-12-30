//! Findings about a design, with the fields behind them and the smallest edits that remove them (RC2-13).
//!
//! An offered edit has been applied and checked again: its finding is gone, and nothing new fails. For a warning only
//! the way back is tried: the default of one field that the design has moved.
use super::mission::Mission;
use super::{Finding, Loop, Notes, Severity, Stage, check};
use frob_core::mechanism::{Effort, Mechanism};
use frob_design::document::{Design, DesignError, Kind, Parameter};
use std::collections::BTreeSet;

/// An edit goes this much further than it must, so that the repaired design does not sit on the edge.
const ROOM: f64 = 0.02;
/// Steps of the search along one field.
const STEPS: usize = 12;
/// How many edits are offered for one finding.
const OFFERED: usize = 3;
const PAYLOAD: &str = "rated_payload";

#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub field: String,
    pub before: String,
    pub after: String,
    /// How large the change is: the logarithm of the ratio, so that half and double are the same. A choice and a
    /// return to the default count as one.
    pub size: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reported {
    pub finding: Finding,
    /// Fields of the design that determine the links the finding names.
    pub fields: Vec<String>,
    /// The smallest first. Empty: no single edit removes this finding.
    pub edits: Vec<Edit>,
}

/// One robot and what is asked of it. An imported robot comes with its mechanism, because only the engine can
/// read its file; a template is compiled anew for every edit, at its rated payload.
struct Case<'a> {
    mission: &'a Mission,
    imported: Option<&'a Mechanism>,
}

/// All findings about a design. Edits are sought for those that fail, and for warnings among the defaults.
///
/// A payload of the mission takes the place of the design's `rated_payload`.
pub fn report(
    design: &Design,
    mission: &Mission,
    imported: Option<&Mechanism>,
) -> Result<Vec<Reported>, DesignError> {
    let loaded;
    let design = match &mission.payload {
        Some(payload) if imported.is_none() => {
            loaded = design.edited(&[(PAYLOAD, payload)])?.0;
            &loaded
        }
        _ => design,
    };
    let case = Case { mission, imported };
    let found = case.look(design)?;
    let names = match imported {
        Some(_) => Default::default(),
        None => design.compile(true)?.fields,
    };
    let mut out = Vec::with_capacity(found.len());
    for f in &found {
        // What is asked of a card or of the control has a field of its own. Everything else is asked of links.
        let mut fields: Vec<String> = match f.code {
            "heat-not-stated" => &["motor_card"][..],
            "battery-not-stated" => &["battery"],
            "too-late-to-balance" => &["control_delay", "control_period"],
            _ => &[],
        }
        .iter()
        .map(|x| (*x).to_owned())
        .collect();
        for link in &f.links {
            // The model names what it emits `link/part`. A drive's own fields come first where drives are at fault.
            let parts = names
                .iter()
                .filter_map(|(k, v)| Some((k.strip_prefix(link)?.strip_prefix('/')?, v)));
            let drive = matches!(f.stage, Stage::Strength | Stage::Speed);
            let mut parts: Vec<_> = parts.collect();
            parts.sort_by_key(|(part, _)| (*part == "actuator") != drive);
            for field in parts.into_iter().flat_map(|(_, v)| v) {
                if !fields.contains(field) {
                    fields.push(field.clone());
                }
            }
        }
        let edits = match f.severity {
            Severity::Fails => case.edits(design, f, &found),
            Severity::Warns => case.resets(design, f, &found),
            _ => Vec::new(),
        };
        // The fields that remove it come first: they are the ones responsible.
        for e in edits.iter().rev() {
            fields.retain(|x| x != &e.field);
            fields.insert(0, e.field.clone());
        }
        out.push(Reported {
            finding: f.clone(),
            fields,
            edits,
        });
    }
    Ok(out)
}

impl Case<'_> {
    fn look(&self, design: &Design) -> Result<Vec<Finding>, DesignError> {
        let compiled;
        let m = match self.imported {
            Some(m) => m,
            None => {
                compiled = design.compile(true)?.mechanism();
                &compiled
            }
        };
        let seconds = |name| design.number(name).unwrap_or(0.);
        let control = Loop {
            delay_s: seconds("control_delay"),
            period_s: seconds("control_period"),
        };
        let mut notes = Notes(check(m, &self.mission.site, Some(control)));
        if m.links.iter().any(|l| l.effort != Effort::Passive) {
            cards(design, &mut notes);
        }
        if self.imported.is_some()
            && let Some(payload) = &self.mission.payload
        {
            let what = format!(
                "the mission's payload of {payload} is not included: an imported robot has no place for it"
            );
            notes
                .add(
                    Stage::Standing,
                    Severity::Unknown,
                    "payload-not-placed",
                    what,
                )
                .missing = Some("a robot file with the payload as a body of its own".into());
        }
        notes.0.sort_by_key(|f| (f.severity, f.stage));
        Ok(notes.0)
    }
}

/// What the component cards leave open. This check knows no losses and no charge, so neither question passes here,
/// whatever the cards say.
fn cards(design: &Design, notes: &mut Notes) {
    let fields = design.fields();
    let named = |card: &str| fields.get(card).filter(|v| *v != "ideal");
    let run = "a run of the mission, which warms the motors and drains the battery";
    let (what, missing) = match named("motor_card") {
        None => (
            "whether its motors stay cool under a steady load is open: the motor card `ideal` states no losses".into(),
            "a motor card with winding resistance and thermal data",
        ),
        Some(card) => (
            format!("whether its motors stay cool is open: how warm `{card}` gets depends on the whole mission"),
            run,
        ),
    };
    notes
        .add(Stage::Strength, Severity::Unknown, "heat-not-stated", what)
        .missing = Some(missing.into());
    let (what, missing) = match named("battery") {
        None => (
            "how long the battery lasts is open: the battery `ideal` states no energy".into(),
            "a battery with its energy, and the losses of the motors",
        ),
        Some(card) => (
            format!(
                "how long the battery `{card}` lasts is open: that depends on the whole mission"
            ),
            run,
        ),
    };
    notes
        .add(Stage::Energy, Severity::Unknown, "battery-not-stated", what)
        .missing = Some(missing.into());
}

fn failures(found: &[Finding]) -> BTreeSet<&'static str> {
    found
        .iter()
        .filter(|f| f.severity == Severity::Fails)
        .map(|f| f.code)
        .collect()
}

/// How far a finding is from being gone: negative while it is there, as a part of what it needs. One that
/// has only turned into a warning is still there. A finding without a margin is there or not.
fn slack(found: &[Finding], code: &str) -> Option<f64> {
    match found.iter().find(|f| f.code == code) {
        None => Some(f64::INFINITY),
        Some(f) => Some(f.margin.map_or(-1., |m| m.slack())),
    }
}

impl Case<'_> {
    /// The fields that may change. What the mission asks is not up for repair.
    fn open(&self, design: &Design) -> impl Iterator<Item = &'static Parameter> + use<> {
        let carried = self.mission.payload.is_some();
        let all = design.parameters().into_iter();
        all.filter(move |p| p.name != PAYLOAD || !carried)
    }

    /// Whether the edited design no longer has this finding, at any severity, and fails nothing new. A finding of the same
    /// stage that was not there before, or a second one of a kind, only trades one trouble for another.
    fn clears(&self, edited: &Design, finding: &Finding, before: &[Finding]) -> bool {
        let count = |all: &[Finding], f: &Finding| {
            let same = |g: &&Finding| (g.stage, g.code) == (f.stage, f.code);
            all.iter().filter(same).count()
        };
        self.look(edited).is_ok_and(|found| {
            failures(&found).is_subset(&failures(before))
                && found.iter().all(|f| {
                    let known = || count(&found, f) <= count(before, f);
                    f.code != finding.code && (f.stage != finding.stage || known())
                })
        })
    }

    /// If going back to the default of one field removes a warning, then that field is its cause.
    fn resets(&self, design: &Design, finding: &Finding, before: &[Finding]) -> Vec<Edit> {
        let back = |p: &Parameter| {
            let (edited, changes) = design.edited(&[(p.name, p.default)]).ok()?;
            let change = changes.first()?; // none: it has its default already
            self.clears(&edited, finding, before).then(|| Edit {
                field: p.name.into(),
                before: change.before.clone().unwrap_or_default(),
                after: p.default.into(),
                size: 1.,
            })
        };
        let mut out: Vec<Edit> = self.open(design).filter_map(back).collect();
        // A robot that carries less is another robot, so that comes last.
        out.sort_by_key(|e| e.field == PAYLOAD);
        out.truncate(OFFERED);
        out
    }

    fn edits(&self, design: &Design, finding: &Finding, before: &[Finding]) -> Vec<Edit> {
        let values = design.fields();
        let mut out: Vec<Edit> = Vec::new();
        let clears = |value: &str, p: &Parameter| -> bool {
            let edited = design.edited(&[(p.name, value)]);
            edited.is_ok_and(|(d, _)| self.clears(&d, finding, before))
        };
        for p in self.open(design) {
            let Some(now) = values.get(p.name) else {
                continue;
            };
            let mut offer = |after: String, size: f64| {
                out.push(Edit {
                    field: p.name.into(),
                    before: now.clone(),
                    after,
                    size,
                });
            };
            match p.kind {
                Kind::Quantity(unit) => {
                    if let Some((after, size)) = self.number(design, finding, p, unit, &clears) {
                        offer(after, size);
                    }
                }
                Kind::Choice(options) => {
                    if let Some(o) = options.iter().find(|o| **o != now && clears(o, p)) {
                        offer((*o).into(), 1.);
                    }
                }
                Kind::Count(options) => {
                    let mut options: Vec<String> = options.iter().map(u8::to_string).collect();
                    let far = |o: &String| {
                        let gap = o.parse::<f64>().unwrap_or(0.) - now.parse::<f64>().unwrap_or(0.);
                        gap.abs()
                    };
                    options.sort_by(|a, b| far(a).total_cmp(&far(b)));
                    if let Some(o) = options.iter().find(|o| *o != now && clears(o, p)) {
                        offer(o.clone(), 1.);
                    }
                }
                Kind::Component => {}
            }
        }
        out.sort_by(|a, b| a.size.total_cmp(&b.size));
        out.truncate(OFFERED);
        out
    }

    /// The smallest change of one number that clears a margin: along the margin's slope, then by halving.
    fn number(
        &self,
        design: &Design,
        finding: &Finding,
        p: &Parameter,
        unit: &str,
        clears: &dyn Fn(&str, &Parameter) -> bool,
    ) -> Option<(String, f64)> {
        let (low, high) = p.range?;
        let (low, high): (f64, f64) = (low.parse().ok()?, high.parse().ok()?);
        let now = design.number(p.name)?;
        let write = |x: f64| format!("{x:.9}{unit}");
        let at = |x: f64| -> Option<f64> {
            let (edited, _) = design.edited(&[(p.name, &write(x))]).ok()?;
            slack(&self.look(&edited).ok()?, finding.code)
        };
        let start = finding.margin.map_or(-1., |m| m.slack());
        // Which way helps, from one small step each way. A field can sit at the end of its range.
        let nudge = (now.abs() * 0.01).max((high - low) * 1e-4);
        let gain = |x: f64| -> f64 {
            if x < low || x > high {
                return f64::NEG_INFINITY;
            }
            at(x).map_or(f64::NEG_INFINITY, |s| s - start)
        };
        let (up, down) = (gain(now + nudge), gain(now - nudge));
        let best = up.max(down);
        // Without a margin a small step may show nothing, so both ways are tried.
        let ways: &[f64] = match (best > 1e-9, finding.margin) {
            (true, _) if up >= down => &[1.],
            (true, _) => &[-1.],
            (false, None) => &[1., -1.],
            (false, Some(_)) => return None,
        };
        let tried = ways.iter().filter_map(|way| {
            let works = nearest(
                &at,
                now,
                *way,
                if *way > 0. { high } else { low },
                nudge,
                best,
                start,
            )?;
            let (after, value) = readable(works + ROOM * (works - now), now, unit, (low, high))?;
            // Between numbers of one sign the ratio counts, otherwise the part of the range.
            let size = if now * value > 0. {
                (value / now).ln().abs()
            } else {
                (value - now).abs() / (high - low)
            };
            clears(&after, p).then_some((after, size))
        });
        tried.min_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// The value nearest to `now` in one direction at which the finding is gone.
fn nearest(
    at: &dyn Fn(f64) -> Option<f64>,
    now: f64,
    way: f64,
    end: f64,
    nudge: f64,
    best: f64,
    start: f64,
) -> Option<f64> {
    // Straight along the slope first, then twice as far each time.
    let (mut fails, mut works, mut broken) = (now, None, None);
    let mut reach = if best.is_finite() && best > 1e-9 {
        nudge * ((ROOM - start) / best).max(1.)
    } else {
        nudge
    };
    for _ in 0..STEPS {
        let x = if (end - now).abs() <= reach {
            end
        } else {
            now + way * reach
        };
        match at(x) {
            Some(s) if s >= 0. => {
                works = Some(x);
                break;
            }
            Some(_) => fails = x,
            None => {
                broken = Some(x);
                break;
            }
        }
        if x == end {
            break;
        }
        reach *= 1.5;
    }
    // Beyond some value the design does not compile. What works may still lie short of it.
    if let (None, Some(mut broken)) = (works, broken) {
        for _ in 0..STEPS {
            let middle = (fails + broken) / 2.;
            match at(middle) {
                Some(s) if s >= 0. => {
                    works = Some(middle);
                    break;
                }
                Some(_) => fails = middle,
                None => broken = middle,
            }
        }
    }
    let mut works = works?;
    for _ in 0..STEPS {
        if (works - fails).abs() <= 0.005 * works.abs().max(nudge) {
            break;
        }
        let middle = (works + fails) / 2.;
        if at(middle).is_some_and(|s| s >= 0.) {
            works = middle;
        } else {
            fails = middle;
        }
    }
    Some(works)
}

/// Rounds away from the present value to three digits, in the unit a person would write.
fn readable(x: f64, now: f64, unit: &str, range: (f64, f64)) -> Option<(String, f64)> {
    let (scale, name) = match unit {
        "m" => (1e3, "mm"),
        "s" => (1e3, "ms"),
        other => (1., other),
    };
    let v = x * scale;
    let digits = 2 - v.abs().max(1e-9).log10().floor() as i32;
    let digits = digits.clamp(0, 6);
    let by = 10f64.powi(digits);
    let rounded = if x >= now {
        (v * by).ceil()
    } else {
        (v * by).floor()
    } / by;
    let value = rounded / scale;
    let value = value.clamp(range.0, range.1); // an end of the range is itself a value a person can write
    let shown = format!("{:.*}", digits as usize, value * scale);
    let shown = if shown.contains('.') {
        shown.trim_end_matches('0').trim_end_matches('.')
    } else {
        &shown
    };
    Some((format!("{shown}{name}"), value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_design::document::Family;

    fn look(
        design: &Design,
        mission: &Mission,
        imported: Option<&Mechanism>,
    ) -> Result<Vec<Finding>, DesignError> {
        Case { mission, imported }.look(design)
    }

    fn with(family: Family, edits: &[(&str, &str)]) -> Design {
        Design::new(family).unwrap().edited(edits).unwrap().0
    }

    #[test]
    fn no_default_design_fails_and_every_stage_that_is_not_decided_says_what_it_lacks() {
        for family in Family::ALL {
            let all = report(&Design::new(family).unwrap(), &Mission::default(), None).unwrap();
            for r in &all {
                let f = &r.finding;
                assert_ne!(f.severity, Severity::Fails, "{r:#?}");
                assert!(
                    !matches!(f.stage, Stage::WellFormed | Stage::Symmetry),
                    "{r:#?}"
                );
                assert_ne!(f.code, "not-computed", "{r:#?}");
                assert_eq!(
                    f.severity == Severity::Unknown,
                    f.missing.is_some(),
                    "{r:#?}"
                );
                assert!(!r.fields.is_empty() && r.edits.is_empty(), "{r:#?}");
            }
        }
    }

    /// Design, planted field and value, the first finding, and the fields that may be named for it.
    const PLANTED: &[(Family, &str, &str, &str, &[&str])] = &[
        (
            Family::Cart,
            "axle_torque",
            "0.05Nm",
            "too-weak-to-stand",
            &["axle_torque"],
        ),
        // A weight that is too large and a drive that is too weak are the same fault.
        (
            Family::Cart,
            "body_mass",
            "150kg",
            "too-weak-to-stand",
            &["body_mass", "axle_torque"],
        ),
        (
            Family::Cart,
            "rated_payload",
            "95kg",
            "too-weak-to-stand",
            &["rated_payload", "axle_torque"],
        ),
        (
            Family::Balancer,
            "axle_torque",
            "0.05Nm",
            "too-weak-to-stand",
            &["axle_torque"],
        ),
        (
            Family::Balancer,
            "control_delay",
            "500ms",
            "too-late-to-balance",
            &["control_delay"],
        ),
        (
            Family::Balancer,
            "control_period",
            "800ms",
            "too-late-to-balance",
            &["control_period"],
        ),
    ];

    #[test]
    fn a_planted_fault_is_the_first_finding_and_its_field_comes_first() {
        for &(family, field, value, code, named) in PLANTED {
            let all = report(&with(family, &[(field, value)]), &Mission::default(), None).unwrap();
            let first = &all[0];
            assert_eq!(
                (first.finding.severity, first.finding.code),
                (Severity::Fails, code),
                "{field}: {first:#?}"
            );
            assert!(
                named.contains(&first.fields[0].as_str()),
                "{field}: {:?}",
                first.fields
            );
            assert!(
                first.edits.iter().any(|e| e.field == field),
                "{field}: {:?}",
                first.edits
            );
        }
    }

    #[test]
    fn every_offered_edit_removes_its_finding_and_adds_no_failure() {
        for &(family, field, value, ..) in PLANTED {
            let bad = with(family, &[(field, value)]);
            let all = report(&bad, &Mission::default(), None).unwrap();
            let before = failures(&look(&bad, &Mission::default(), None).unwrap());
            for r in all.iter().filter(|r| r.finding.severity == Severity::Fails) {
                assert!(!r.edits.is_empty(), "{field}: {r:#?}");
                for e in &r.edits {
                    let (fixed, changes) = bad.edited(&[(&e.field, &e.after)]).unwrap();
                    assert_eq!(changes.len(), 1);
                    let found = look(&fixed, &Mission::default(), None).unwrap();
                    assert!(
                        found.iter().all(|f| f.code != r.finding.code),
                        "{field}: {e:?} {found:?}"
                    );
                    let after = failures(&found);
                    assert!(after.is_subset(&before), "{field}: {e:?} {after:?}");
                }
                assert!(r.edits.is_sorted_by(|a, b| a.size <= b.size));
            }
        }
    }

    #[test]
    fn an_edit_is_the_smallest_up_to_its_room() {
        // The torque that holds 5 kg and four wheels of 0.2 kg on 1:12: a little more is offered, and not more.
        let bad = with(Family::Cart, &[("axle_torque", "0.05Nm")]);
        let all = report(&bad, &Mission::default(), None).unwrap();
        let needs = all[0].finding.margin.unwrap().needs;
        let edit = all[0]
            .edits
            .iter()
            .find(|e| e.field == "axle_torque")
            .unwrap();
        let after = bad
            .edited(&[("axle_torque", &edit.after)])
            .unwrap()
            .0
            .number("axle_torque")
            .unwrap();
        assert!(after > needs && after < 1.04 * needs, "{needs} {edit:?}");
    }

    #[test]
    fn a_robot_that_falls_over_on_a_flat_floor_gets_an_edit_too() {
        // The payload hangs in front of the wheels, and a flat floor asks for a tipping angle of zero.
        let bad = with(
            Family::Cart,
            &[("rated_payload", "60kg"), ("payload_x", "0.19m")],
        );
        let mut flat = Mission::default();
        flat.site.slope_rad = super::super::Given::mission(0.);
        let all = report(&bad, &flat, None).unwrap();
        let first = &all[0];
        assert_eq!(first.finding.code, "tips-over", "{all:#?}");
        assert!(first.finding.margin.unwrap().has < 0.);
        assert!(!first.edits.is_empty(), "{first:#?}");
        for e in &first.edits {
            let fixed = bad.edited(&[(&e.field, &e.after)]).unwrap().0;
            let after = failures(&look(&fixed, &flat, None).unwrap());
            assert!(!after.contains("tips-over"), "{e:?} {after:?}");
        }
    }

    #[test]
    fn a_warning_names_the_moved_field_whose_default_removes_it() {
        for (family, field, value, code) in [
            (Family::Cart, "front_left", "passive", "not-mirrored"),
            (Family::Legged, "payload_y", "0.05m", "not-mirrored"),
        ] {
            // A second field that differs from its default and has nothing to do with it.
            let bad = with(family, &[(field, value), ("rated_payload", "5kg")]);
            let all = report(&bad, &Mission::default(), None).unwrap();
            let r = all.iter().find(|r| r.finding.code == code).unwrap();
            assert_eq!(r.finding.severity, Severity::Warns);
            let offered: Vec<&str> = r.edits.iter().map(|e| e.field.as_str()).collect();
            assert!(offered.contains(&field), "{r:#?}");
            assert_eq!(r.fields[0], offered[0], "{r:#?}");
            for e in &r.edits {
                let fixed = bad.edited(&[(&e.field, &e.after)]).unwrap().0;
                let found = look(&fixed, &Mission::default(), None).unwrap();
                assert!(found.iter().all(|f| f.code != code), "{e:?} {found:#?}");
            }
        }
    }

    #[test]
    fn a_fault_that_no_single_field_can_remove_gets_no_edit() {
        // Two faults that each alone make the balance impossible: a late reading and rare commands.
        let bad = with(
            Family::Balancer,
            &[("control_delay", "500ms"), ("control_period", "800ms")],
        );
        let all = report(&bad, &Mission::default(), None).unwrap();
        assert_eq!(all[0].finding.code, "too-late-to-balance");
        assert_eq!(all[0].edits, []);
    }

    #[test]
    fn a_payload_of_the_mission_is_carried_and_never_repaired_away() {
        let cart = Design::new(Family::Cart).unwrap();
        let heavy = Mission {
            payload: Some("95kg".into()),
            ..Mission::default()
        };
        let all = report(&cart, &heavy, None).unwrap();
        assert_eq!(all[0].finding.code, "too-weak-to-stand");
        assert_eq!(all[0].edits[0].field, "axle_torque");
        assert!(
            all.iter()
                .flat_map(|r| &r.edits)
                .all(|e| e.field != PAYLOAD)
        );
        let too_heavy = Mission {
            payload: Some("101kg".into()),
            ..Mission::default()
        };
        assert_eq!(report(&cart, &too_heavy, None).unwrap_err().field, PAYLOAD);
        // The engine reads an imported robot as it is, so a payload stays an open question.
        let m = cart.compile(true).unwrap().mechanism();
        let all = report(&cart, &heavy, Some(&m)).unwrap();
        assert!(
            all.iter().any(|r| r.finding.code == "payload-not-placed"
                && r.finding.severity == Severity::Unknown)
        );
        assert!(all.iter().all(|r| r.finding.severity != Severity::Fails));
    }

    #[test]
    fn taking_the_motor_away_is_no_repair() {
        let weak = with(
            Family::Cart,
            &[("front_right", "passive"), ("axle_torque", "0.05Nm")],
        );
        let mut flat = Mission::default();
        flat.site.slope_rad = super::super::Given::mission(0.);
        let all = report(&weak, &flat, None).unwrap();
        let climb = all.iter().find(|r| r.finding.code == "too-weak-to-climb");
        let climb = climb.unwrap();
        assert_eq!(climb.edits[0].field, "axle_torque", "{climb:#?}");
        let mut edits = all.iter().flat_map(|r| &r.edits);
        assert!(edits.all(|e| e.after != "passive"), "{all:#?}");
    }

    #[test]
    fn a_second_warning_of_the_same_kind_is_no_repair() {
        // Backwards the drives are too weak and forwards they slip. With one motor less they slip both ways.
        let weak = with(Family::Cart, &[("axle_torque", "0.2Nm")]);
        let mut quick = Mission::default();
        quick.site.slope_rad = super::super::Given::mission(0.);
        quick.site.friction = super::super::Given::mission(0.5);
        quick.site.acceleration_m_s2 = super::super::Given::mission(2.7);
        let all = report(&weak, &quick, None).unwrap();
        let climb = all.iter().find(|r| r.finding.code == "too-weak-to-climb");
        let climb = climb.unwrap();
        assert!(climb.edits.iter().all(|e| e.after != "passive"), "{all:#?}");
    }

    #[test]
    fn a_named_card_changes_what_is_missing_and_answers_nothing() {
        let missing = |motor: &str, battery: &str| -> Vec<(&'static str, String)> {
            let cart = with(Family::Cart, &[("motor_card", motor), ("battery", battery)]);
            let found = look(&cart, &Mission::default(), None).unwrap();
            let open = found
                .into_iter()
                .filter(|f| matches!(f.code, "heat-not-stated" | "battery-not-stated"));
            open.map(|f| (f.code, f.missing.unwrap())).collect()
        };
        let (ideal, named) = (
            missing("ideal", "ideal"),
            missing("hub-motor", "li-ion-24v"),
        );
        assert_eq!((ideal.len(), named.len()), (2, 2));
        for (a, b) in ideal.iter().zip(&named) {
            assert!(a.0 == b.0 && a.1 != b.1, "{a:?} {b:?}");
        }
    }

    #[test]
    fn the_search_comes_back_from_what_does_not_compile() {
        // Lower is better from 0.28 on, and below 0.25 nothing compiles. The slope leads below that at once.
        let at = |x: f64| (x >= 0.25).then_some((0.28 - x) * 5.);
        let start = (0.28 - 0.32) * 5.;
        let (nudge, best) = (0.0032, 0.0032 * 5. / 2.);
        let found = nearest(&at, 0.32, -1., 0.1, nudge, best, start).unwrap();
        assert!((0.277..=0.28).contains(&found), "{found}");
        // Nothing between here and there works.
        let never = |x: f64| (x >= 0.25).then_some(-1.);
        assert_eq!(nearest(&never, 0.32, -1., 0.1, nudge, best, start), None);
    }

    #[test]
    fn numbers_are_written_the_way_a_person_writes_them() {
        let r = |x, now, unit| readable(x, now, unit, (0., 1000.)).unwrap().0;
        assert_eq!(r(0.021_234, 0.06, "m"), "21.2mm");
        assert_eq!(r(0.061_234, 0.06, "m"), "61.3mm");
        assert_eq!(r(3.741, 1.2, "Nm"), "3.75Nm");
        assert_eq!(r(0.5, 1.2, "kg"), "0.5kg");
        assert_eq!(r(0.0632, 0.5, "s"), "63.2ms");
        assert_eq!(r(123.4, 100., "kg"), "124kg");
    }
}
