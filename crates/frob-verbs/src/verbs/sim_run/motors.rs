//! The motors of a robot in a run: from the names in its design to the joints of a scene, and what they did there
//! (RC2-16).

use std::collections::BTreeMap;
use std::sync::Arc;

use frob_actuate::card::run::{Bound, Card, CardFault, Cards, IDEAL, Names};
use frob_chronicle::replay::MotorCards;
use frob_design::Design;
use frob_fsim::motor::{
    AMBIENT_K, Brownout, EnergyAccount, Flow, JointAccount, Line, MotorEvent, MotorStart,
    ZERO_CELSIUS_K,
};
use frob_fsim::referee::scene::RefereeScene;

use super::super::HandlerFault;
use super::super::referee::bad_input;
use super::super::stack_guard::{num, object, text, unmapped};
use super::fault;
use crate::envelope::Tree;

/// The card files that lie beside a design, by the names that the design gives them.
pub(in crate::handlers) type Files = BTreeMap<String, Vec<u8>>;

const CURRENTS: &str = "of the direct-current motor that draws the same power, which is 0.87 times the peak of a phase";

pub(super) fn refuse(fault: &CardFault) -> HandlerFault {
    let observed = format!("{}: {}", fault.field, fault.observed);
    bad_input("design", &observed, &fault.required)
}

/// The cards that a design names. `None` if all its drives are ideal.
pub(in crate::handlers) fn read(
    design: &Design,
    files: &Files,
) -> Result<Option<Arc<Cards>>, HandlerFault> {
    let fields = design.fields();
    let name = |field: &str| fields.get(field).map_or(IDEAL, String::as_str);
    let names = Names {
        motor: name("motor_card"),
        gear: name("gear"),
        battery: name("battery"),
    };
    let mut open = |file: &str| {
        files.get(file).cloned().ok_or_else(|| CardFault {
            field: file.into(),
            observed: "no such file".into(),
            required: "a card file beside the design".into(),
        })
    };
    let cards = Cards::read(names, &mut open).map_err(|f| refuse(&f))?;
    Ok(cards.map(Arc::new))
}

/// The files among the cards, for a ledger. The cards of the catalogue come with the program.
pub(in crate::handlers) fn retained(cards: &Cards) -> Result<Option<MotorCards>, HandlerFault> {
    let mut files = Vec::new();
    for (name, bytes) in cards.files() {
        let card = std::str::from_utf8(bytes).map_err(unmapped)?;
        files.push((name.to_owned(), text(card)));
    }
    if files.is_empty() {
        return Ok(None);
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Some(MotorCards {
        digest: cards.digest().to_string(),
        files: Tree::Obj(files).to_canonical().map_err(unmapped)?,
    }))
}

/// Reads what [`retained`] wrote.
pub(in crate::handlers) fn restored(bytes: &[u8]) -> Option<Files> {
    let files = Tree::parse(bytes).ok()?;
    let files = files.as_object()?.iter();
    files
        .map(|(name, card)| Some((name.clone(), card.as_str()?.as_bytes().to_vec())))
        .collect()
}

/// The motors of one robot in one scene.
pub(in crate::handlers) struct Powered {
    /// The identity of the motors. Together with the robot and the start it decides what they do.
    pub(in crate::handlers) digest: String,
    cards: Arc<Cards>,
    bound: Bound,
}

impl Powered {
    /// Puts the motors in the place of the ideal drives. The scene has to stand as the run starts. One temperature in
    /// `start` is that of all windings.
    pub(in crate::handlers) fn new(
        cards: &Arc<Cards>,
        scene: &mut RefereeScene,
        mut start: MotorStart,
    ) -> Result<Self, HandlerFault> {
        let refused = |r| fault("design", &r);
        let driven = scene.driven_joints().map_err(refused)?;
        let mut bound = cards.on(&driven).map_err(|f| refuse(&f))?;
        if let [all] = start.winding_k[..] {
            start.winding_k = vec![all; bound.set.joints.len()];
        }
        bound.set.start = start;
        scene.attach_motors(&bound.set).map_err(refused)?;
        Ok(Self {
            digest: cards.digest().to_string(),
            cards: Arc::clone(cards),
            bound,
        })
    }

    /// The joints that have a motor, and its numbers.
    pub(in crate::handlers) fn set(&self) -> &frob_fsim::motor::MotorSet {
        &self.bound.set
    }

    /// The cards, how the run started, and what the motors did in it.
    pub(in crate::handlers) fn answer(&self, account: &EnergyAccount) -> Tree {
        let mut members = described(&self.cards);
        let start = &self.bound.set.start;
        members.push((
            "start".into(),
            started(start.charge, start.winding_k.iter().copied()),
        ));
        members.push(("account".into(), tree(account, true)));
        Tree::Obj(members)
    }
}

fn started(charge: f64, winding_k: impl Iterator<Item = f64>) -> Tree {
    object([
        ("charge", num(charge)),
        ("hottest_c", celsius(winding_k.fold(AMBIENT_K, f64::max))),
    ])
}

fn celsius(kelvin: f64) -> Tree {
    num(kelvin - ZERO_CELSIUS_K)
}

/// What the design says about its motors.
pub(in crate::handlers) fn described(cards: &Cards) -> Vec<(String, Tree)> {
    let card = |c: &Card| {
        object([
            ("name", text(&c.name)),
            ("file", c.file.as_ref().map_or(Tree::Null, text)),
            ("digest", text(c.digest())),
            ("unused", Tree::Arr(c.unused.iter().map(text).collect())),
        ])
    };
    let motors = cards.motors().map(|(joints, with)| {
        object([
            ("joints", text(joints.unwrap_or("all"))),
            ("card", with.map_or(Tree::Null, card)),
        ])
    });
    let or_ideal = |c: Option<&Card>| c.map_or(Tree::Null, card);
    [
        ("digest", text(cards.digest())),
        ("motors", Tree::Arr(motors.collect())),
        ("gear", or_ideal(cards.gear_card())),
        ("battery", or_ideal(cards.battery())),
        ("ambient_c", celsius(AMBIENT_K)),
        ("currents", text(CURRENTS)),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .into()
}

/// The account of the energy. `split` is false for one that was read from a ledger's flat list of numbers, which leaves
/// out what became of the energy of each motor.
pub(in crate::handlers) fn tree(account: &EnergyAccount, split: bool) -> Tree {
    let joint = |j: &JointAccount| {
        let part = |x: f64| if split { num(x) } else { Tree::Null };
        object([
            ("joint", text(&j.joint)),
            ("electrical_j", part(j.electrical_j)),
            ("copper_j", part(j.copper_j)),
            ("core_j", part(j.core_j)),
            ("gear_j", part(j.gear_j)),
            ("friction_j", part(j.friction_j)),
            ("shaft_j", part(j.shaft_j)),
            ("peak_current_a", num(j.peak_current_a)),
            ("hottest_c", celsius(j.hottest_k)),
        ])
    };
    let lines = Line::ALL.map(|line| (line.name().to_owned(), num(account.flow.get(line))));
    let Tree::Obj(mut members) = summary(account) else {
        return Tree::Null;
    };
    let more = [
        ("seconds", num(account.seconds)),
        ("lines_j", Tree::Obj(lines.into())),
        ("heat_stored_j", num(account.heat_stored_j)),
        ("integration", num(account.integration())),
        (
            "joints",
            Tree::Arr(account.joints.iter().map(joint).collect()),
        ),
        (
            "ideal_joints",
            Tree::Arr(account.ideal.iter().map(text).collect()),
        ),
    ];
    members.extend(more.map(|(k, v)| (k.to_owned(), v)));
    Tree::Obj(members)
}

/// The part of an account that every world of a batch reports.
pub(in crate::handlers) fn summary(account: &EnergyAccount) -> Tree {
    let event = |(step, event): &(u64, MotorEvent)| {
        let joint = match event {
            MotorEvent::Brownout { .. } => Tree::Null,
            MotorEvent::Derated { joint }
            | MotorEvent::TooHot { joint }
            | MotorEvent::CurrentLimit { joint } => text(joint),
        };
        let bus = match event {
            MotorEvent::Brownout {
                why,
                bus_v,
                current_a,
            } => object([
                ("why", text(why.name())),
                ("bus_v", num(bus_v)),
                ("current_a", num(current_a)),
            ]),
            _ => Tree::Null,
        };
        object([
            ("tick", num(step)),
            ("kind", text(event.name())),
            ("joint", joint),
            ("bus", bus),
        ])
    };
    let hottest = account.hottest().map_or(Tree::Null, |(joint, kelvin)| {
        object([("joint", text(joint)), ("c", celsius(kelvin))])
    });
    let battery = account.battery.map_or(Tree::Null, |(charge, lowest)| {
        object([("charge", num(charge)), ("lowest_bus_v", num(lowest))])
    });
    object([
        ("drawn_j", num(account.drawn_j())),
        ("moved_j", num(account.moved_j)),
        ("residual", num(account.residual())),
        ("made_by_contacts", num(account.made_by_contacts())),
        ("doubt", account.doubt().map_or(Tree::Null, text)),
        ("hottest", hottest),
        ("battery", battery),
        (
            "events",
            Tree::Arr(account.events.iter().map(event).collect()),
        ),
    ])
}

const PREFIX: &str = "motors.";
const CAUSES: [Brownout; 3] = [Brownout::Empty, Brownout::Current, Brownout::Voltage];

/// The account as named numbers, which is what a cell keeps of it.
pub(in crate::handlers) fn measures(account: &EnergyAccount) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    let mut put = |name: String, value: f64| {
        out.insert(format!("{PREFIX}{name}"), value);
    };
    for line in Line::ALL {
        put(format!("{}_j", line.name()), account.flow.get(line));
    }
    put("seconds".into(), account.seconds);
    put("moved_j".into(), account.moved_j);
    put("heat_stored_j".into(), account.heat_stored_j);
    for j in &account.joints {
        put(format!("peak_current_a/{}", j.joint), j.peak_current_a);
        put(format!("hottest_k/{}", j.joint), j.hottest_k);
        put(format!("square_a2_s/{}", j.joint), j.square_a2_s);
    }
    for joint in &account.ideal {
        put(format!("ideal/{joint}"), 1.);
    }
    if let Some((charge, lowest)) = account.battery {
        put("charge".into(), charge);
        put("lowest_bus_v".into(), lowest);
    }
    for (step, event) in &account.events {
        let what = match event {
            MotorEvent::Brownout {
                why,
                bus_v,
                current_a,
            } => {
                put("brownout_bus_v".into(), *bus_v);
                put("brownout_current_a".into(), *current_a);
                why.name()
            }
            MotorEvent::Derated { joint }
            | MotorEvent::TooHot { joint }
            | MotorEvent::CurrentLimit { joint } => joint,
        };
        put(format!("tick/{}/{what}", event.name()), *step as f64);
    }
    out
}

/// The account that [`measures`] took apart, without the energy of each motor. `None` if there were no motors.
pub(in crate::handlers) fn account_of(measures: &BTreeMap<String, f64>) -> Option<EnergyAccount> {
    let get = |name: &str| measures.get(&format!("{PREFIX}{name}")).copied();
    let below = |name: &'static str| {
        let start = format!("{PREFIX}{name}/");
        measures
            .iter()
            .filter_map(move |(k, v)| Some((k.strip_prefix(&start)?.to_owned(), *v)))
    };
    let mut flow = Flow::default();
    for line in Line::ALL {
        flow.add(line, get(&format!("{}_j", line.name()))?);
    }
    let joints = below("peak_current_a").map(|(joint, peak_current_a)| {
        let of = |name: &str| get(&format!("{name}/{joint}"));
        let hottest_k = of("hottest_k")?;
        Some(JointAccount {
            electrical_j: 0.,
            copper_j: 0.,
            core_j: 0.,
            gear_j: 0.,
            friction_j: 0.,
            shaft_j: 0.,
            peak_current_a,
            square_a2_s: of("square_a2_s")?,
            winding_k: hottest_k,
            hottest_k,
            joint,
        })
    });
    let event = |(name, step): (String, f64)| {
        let (kind, what) = name.split_once('/')?;
        let joint = what.to_owned();
        let event = match kind {
            "brownout" => MotorEvent::Brownout {
                why: CAUSES.into_iter().find(|c| c.name() == what)?,
                bus_v: get("brownout_bus_v")?,
                current_a: get("brownout_current_a")?,
            },
            "derated" => MotorEvent::Derated { joint },
            "too-hot" => MotorEvent::TooHot { joint },
            "current-limit" => MotorEvent::CurrentLimit { joint },
            _ => return None,
        };
        Some((step as u64, event))
    };
    let mut events: Vec<_> = below("tick").map(event).collect::<Option<_>>()?;
    events.sort_by_key(|(step, _)| *step);
    Some(EnergyAccount {
        seconds: get("seconds")?,
        flow,
        moved_j: get("moved_j")?,
        heat_stored_j: get("heat_stored_j")?,
        joints: joints.collect::<Option<_>>()?,
        ideal: below("ideal").map(|(joint, _)| joint).collect(),
        battery: get("charge").zip(get("lowest_bus_v")),
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> EnergyAccount {
        let mut flow = Flow::default();
        flow.add(Line::Battery, -10.);
        flow.add(Line::Copper, 7.5);
        flow.add(Line::Contact, 2.45);
        let joint = |name: &str, peak_current_a: f64| JointAccount {
            joint: name.into(),
            electrical_j: 0.,
            copper_j: 0.,
            core_j: 0.,
            gear_j: 0.,
            friction_j: 0.,
            shaft_j: 0.,
            peak_current_a,
            square_a2_s: 3.,
            winding_k: 330.,
            hottest_k: 330.,
        };
        EnergyAccount {
            seconds: 2.,
            flow,
            moved_j: 10.,
            heat_stored_j: 6.,
            joints: vec![joint("leg0_hip", 12.), joint("leg0_knee", 21.)],
            ideal: vec!["leg1_hip".into()],
            battery: Some((0.75, 41.5)),
            events: vec![
                (
                    3,
                    MotorEvent::CurrentLimit {
                        joint: "leg0_knee".into(),
                    },
                ),
                (
                    17,
                    MotorEvent::Brownout {
                        why: Brownout::Voltage,
                        bus_v: 39.,
                        current_a: 64.,
                    },
                ),
            ],
        }
    }

    #[test]
    fn a_cell_gives_the_account_back_that_it_kept() {
        let account = account();
        let kept = measures(&account);
        assert_eq!(account_of(&kept).as_ref(), Some(&account));
        assert_eq!(account_of(&BTreeMap::new()), None, "no motors");

        let mut torn = kept.clone();
        torn.remove("motors.hottest_k/leg0_knee").unwrap();
        assert_eq!(account_of(&torn), None, "a joint without its temperature");
        let answer = tree(&account_of(&kept).unwrap(), false);
        let joints = answer.get("joints").and_then(Tree::as_array).unwrap();
        assert_eq!(joints[0].get("copper_j"), Some(&Tree::Null));
        assert_eq!(joints[1].get("peak_current_a"), Some(&num(21.)));
    }

    #[test]
    fn an_answer_names_what_makes_its_account_doubtful() {
        let mut account = account();
        let doubt = |a: &EnergyAccount| {
            let answer = summary(a);
            answer
                .get("doubt")
                .and_then(Tree::as_str)
                .map(str::to_owned)
        };
        // 0.05 J of 10 J are missing, and one joint has no motor.
        let says = doubt(&account).expect("an ideal joint");
        assert!(says.contains("leg1_hip"), "{says}");
        account.ideal.clear();
        assert_eq!(doubt(&account), None);
        account.flow.add(Line::Copper, -0.2);
        let says = doubt(&account).expect("2.5 % are missing");
        assert!(says.contains("2.50 %"), "{says}");
    }
}
