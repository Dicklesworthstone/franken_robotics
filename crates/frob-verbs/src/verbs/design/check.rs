//! `design.check` (RC2-13): what is wrong with a robot before anything is simulated.
use super::{Opened, Result, bad, number, obj, refuse, strings, text};
use crate::{envelope::Tree, handlers::documents};
use frob_analyze::check::{
    Finding, From, Severity, Stage, Status,
    mission::{Mission, MissionError},
    not_covered,
    repair::{Reported, report},
    stages,
};
use std::path::Path;

/// A task file is a page of numbers. A megabyte leaves room for every section of one.
const MISSION_LIMIT: usize = 1 << 20;

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::WellFormed => "well-formed",
        Stage::Standing => "standing",
        Stage::Strength => "strength",
        Stage::Speed => "speed",
        Stage::Obstacles => "obstacles",
        Stage::Control => "control",
        Stage::Symmetry => "symmetry",
        Stage::Energy => "energy",
    }
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Fails => "fails",
        Severity::Warns => "warns",
        Severity::Unknown => "unknown",
    }
}

/// Six digits: more than any input has, and the same on every machine whatever its sine is.
pub(in crate::handlers) fn real(x: f64) -> Tree {
    let digits = format!("{x:.5e}");
    digits
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .map_or(Tree::Null, |x| if x == 0. { number(0) } else { number(x) })
}

fn mission(root: &Path, path: &str) -> Result<Mission> {
    if !path.ends_with(".ftask") {
        return Err(bad("mission", path, "a relative .ftask file"));
    }
    let file = documents::read_from(&documents::project(root, "mission")?, path, "mission")?;
    if file.len() > MISSION_LIMIT {
        return Err(bad(
            "mission",
            &format!("{} bytes", file.len()),
            "a task file of at most 1 MiB",
        ));
    }
    Mission::read(file.as_bytes()).map_err(|e: MissionError| {
        bad(
            "mission",
            &format!("{}: {}", e.field, e.observed),
            &format!("{}: {}", e.field, e.required),
        )
    })
}

/// The mechanism of an imported robot, in its `home` keyframe if the file has one.
#[cfg(feature = "referee")]
fn imported(file: &Opened) -> Option<Result<frob_core::mechanism::Mechanism, String>> {
    let external = file.external.as_ref()?;
    let read = || {
        let options = frob_fsim::referee::scene::SceneOptions::default();
        // The floor of the check replaces every world that the file brings along.
        let mut scene = external
            .source
            .load(true, &external.assets, &options)
            .map_err(|e| e.to_string())?;
        let home = scene.keyframes().any(|k| k == "home");
        if home {
            scene.apply_keyframe("home").map_err(|e| e.to_string())?;
        }
        scene.mechanism()
    };
    Some(read())
}

/// Without the engine only templates can be opened, and those compile here.
#[cfg(not(feature = "referee"))]
fn imported(_: &Opened) -> Option<Result<frob_core::mechanism::Mechanism, String>> {
    None
}

fn finding(r: &Reported, name: &str) -> Tree {
    let f = &r.finding;
    let margin = f.margin.map_or(Tree::Null, |m| {
        obj([
            ("has", real(m.has)),
            ("needs", real(m.needs)),
            ("unit", text(if m.unit.is_empty() { "1" } else { m.unit })),
            ("short_by", real(m.short_by())),
        ])
    });
    let used = f.used.iter().map(|&(name, value, from)| {
        let from = match from {
            From::Mission => "mission",
            From::Range => "hard end of the mission's range",
            From::Default => "default",
        };
        obj([
            ("name", text(name)),
            ("value", real(value)),
            ("from", text(from)),
        ])
    });
    let edits = r.edits.iter().map(|e| {
        obj([
            ("field", text(&e.field)),
            ("before", text(&e.before)),
            ("after", text(&e.after)),
            ("command", text(edit_command(name, &e.field, &e.after))),
        ])
    });
    obj([
        ("stage", text(stage_name(f.stage))),
        ("severity", text(severity_name(f.severity))),
        ("code", text(f.code)),
        ("what", text(&f.what)),
        ("margin", margin),
        ("fields", strings(&r.fields)),
        ("links", strings(&f.links)),
        ("edits", Tree::Arr(edits.collect())),
        (
            "no_single_edit",
            Tree::Bool(f.severity == Severity::Fails && r.edits.is_empty()),
        ),
        ("missing", f.missing.as_deref().map_or(Tree::Null, text)),
        ("used", Tree::Arr(used.collect())),
    ])
}

/// The command that writes the repaired robot beside the old one.
fn edit_command(name: &str, field: &str, after: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    format!("frob design edit {name} --set {field}={after} --out {stem}-repaired.fbot --json")
}

fn verdict(found: &[Finding]) -> &'static str {
    let any = |severity| found.iter().any(|f| f.severity == severity);
    if any(Severity::Fails) {
        "fails"
    } else if any(Severity::Unknown) {
        "undecided"
    } else if any(Severity::Warns) {
        "warns"
    } else {
        "passes"
    }
}

pub(super) fn check(root: &Path, name: &str, file: &Opened, task: Option<&str>) -> Result<Tree> {
    let wanted = task.map(|path| mission(root, path)).transpose()?;
    let asked = wanted.clone().unwrap_or_default();
    let lone = |finding| Reported {
        finding,
        fields: Vec::new(),
        edits: Vec::new(),
    };
    let reported = match imported(file) {
        Some(Err(reason)) => vec![lone(not_covered(&reason))],
        Some(Ok(m)) => report(&file.design, &asked, Some(&m)).map_err(refuse)?,
        None => report(&file.design, &asked, None).map_err(refuse)?,
    };
    let found: Vec<Finding> = reported.iter().map(|r| r.finding.clone()).collect();
    let states = stages(&found).map(|(stage, status)| {
        let status = match status {
            Status::Passed => "passed",
            Status::Refused => "refused",
            Status::Undecided => "undecided",
            Status::NotRun => "not-run",
        };
        obj([("stage", text(stage_name(stage))), ("status", text(status))])
    });
    let asked_of = match (task, wanted) {
        (Some(path), Some(m)) => obj([
            ("path", text(path)),
            ("payload", m.payload.map_or(Tree::Null, text)),
            ("not_judged", strings(&m.unread)),
        ]),
        _ => Tree::Null,
    };
    Ok(obj([
        ("design_id", text(file.design.id().map_err(refuse)?)),
        ("verdict", text(verdict(&found))),
        ("stages", Tree::Arr(states.into())),
        (
            "findings",
            Tree::Arr(reported.iter().map(|r| finding(r, name)).collect()),
        ),
        ("mission", asked_of),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_design::{Design, Family};

    fn get<'a>(tree: &'a Tree, path: &[&str]) -> &'a Tree {
        path.iter().fold(tree, |t, key| match key.parse::<usize>() {
            Ok(i) => &t.as_array().unwrap()[i],
            Err(_) => t.get(key).unwrap_or_else(|| panic!("no {key} in {t:?}")),
        })
    }

    fn of(edits: &[(&str, &str)]) -> Tree {
        let design = Design::new(Family::Cart).unwrap().edited(edits).unwrap().0;
        check(Path::new("."), "a/cart.fbot", &Opened::new(design), None).unwrap()
    }

    #[test]
    fn a_weak_cart_fails_with_its_field_its_margin_and_a_command_that_repairs_it() {
        let answer = of(&[("axle_torque", "0.05Nm")]);
        let is = |path: &[&str], want: &str| assert_eq!(get(&answer, path).as_str(), Some(want));
        is(&["verdict"], "fails");
        is(&["findings", "0", "code"], "too-weak-to-stand");
        is(&["findings", "0", "stage"], "strength");
        is(&["findings", "0", "fields", "0"], "axle_torque");
        is(&["findings", "0", "margin", "unit"], "Nm");
        is(&["findings", "0", "used", "0", "from"], "default");
        is(&["stages", "2", "status"], "refused");
        let command = get(&answer, &["findings", "0", "edits", "0", "command"])
            .as_str()
            .unwrap();
        let value = get(&answer, &["findings", "0", "edits", "0", "after"])
            .as_str()
            .unwrap();
        assert_eq!(
            command,
            format!(
                "frob design edit a/cart.fbot --set axle_torque={value} --out a/cart-repaired.fbot --json"
            )
        );
        // Each finding brings its own smallest edit: enough torque to stand is not yet enough to climb.
        let after = of(&[("axle_torque", value)]);
        let left = |answer: &Tree| -> Vec<String> {
            let found = get(answer, &["findings"]).as_array().unwrap();
            found
                .iter()
                .filter(|f| get(f, &["severity"]).as_str() == Some("fails"))
                .map(|f| get(f, &["code"]).as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(left(&after), ["too-weak-to-climb"]);
        let enough = get(&after, &["findings", "0", "edits", "0", "after"])
            .as_str()
            .unwrap();
        assert!(left(&of(&[("axle_torque", enough)])).is_empty());
    }

    #[test]
    fn an_open_question_is_undecided_and_says_what_it_lacks() {
        let answer = of(&[]);
        assert_eq!(get(&answer, &["verdict"]).as_str(), Some("undecided"));
        assert_eq!(
            get(&answer, &["stages", "7", "status"]).as_str(),
            Some("undecided")
        );
        for f in get(&answer, &["findings"]).as_array().unwrap() {
            let unknown = f.get("severity").unwrap().as_str() == Some("unknown");
            assert_eq!(
                unknown,
                f.get("missing").unwrap().as_str().is_some(),
                "{f:?}"
            );
        }
    }

    /// The robot of one row of the defect table, sound or with its defect.
    #[cfg(feature = "referee")]
    fn specimen(root: &Path, row: &Tree, broken: bool) -> Opened {
        let list = |key: &str| -> Vec<(String, String)> {
            let words = row.get(key).and_then(Tree::as_array).unwrap_or_default();
            words
                .iter()
                .map(|w| w.as_str().unwrap().split_once('=').unwrap())
                .map(|(k, v)| (k.into(), v.into()))
                .collect()
        };
        let set = |design: Design, edits: Vec<(String, String)>| -> Design {
            let edits: Vec<_> = edits
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            design.edited(&edits).unwrap().0
        };
        let robot = get(row, &["robot"]).as_str().unwrap();
        let mut design = match robot {
            "cart" => Design::new(Family::Cart).unwrap(),
            "quadruped" => Design::new(Family::Legged).unwrap(),
            "hexapod" => set(
                Design::new(Family::Legged).unwrap(),
                vec![("legs".into(), "6".into())],
            ),
            file => {
                let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../frob-fsim/assets");
                let mut body = std::fs::read_to_string(assets.join(file)).unwrap();
                for change in get(row, &["replace"])
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|_| broken)
                {
                    let [from, to] = ["0", "1"].map(|i| get(change, &[i]).as_str().unwrap());
                    let times = body.matches(from).count().to_string();
                    assert!(get(change, &["2"]).same_value(&number(times)), "{from}");
                    body = body.replace(from, to);
                }
                std::fs::write(root.join(file), body).unwrap();
                return super::super::open(root, file, "design").unwrap();
            }
        };
        design = set(design, list("base"));
        if broken {
            design = set(design, list("plant"));
        }
        Opened::new(design)
    }

    /// One defect on each kind of robot. `scripts/e2e/design_check_any.sh` runs all forty.
    #[cfg(feature = "referee")]
    #[test]
    fn a_planted_defect_comes_first_and_the_edit_offered_for_it_removes_it() {
        const SOME: [&str; 4] = [
            "cart-payload-aside",
            "quadruped-short-shank",
            "hexapod-narrow-stance",
            "import-one-weak-thigh",
        ];
        let table = Tree::parse(include_bytes!(
            "../../../tests/fixtures/design_check_defects.json"
        ))
        .unwrap();
        let root = std::env::temp_dir().join(format!("frob-design-check-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let rows = get(&table, &["defects"]).as_array().unwrap();
        let mut seen = 0;
        for row in rows {
            let id = get(row, &["id"]).as_str().unwrap();
            if !SOME.contains(&id) {
                continue;
            }
            seen += 1;
            let task = row.get("mission").and_then(Tree::as_str).map(|name| {
                let off = || Tree::Bool(false);
                let file = obj([
                    ("schema", text("frob.task/1")),
                    ("execution_authorized", off()),
                    ("hardware_safety_signoff", off()),
                    ("sim_to_real_certified", off()),
                    ("world", get(&table, &["missions", name]).clone()),
                ]);
                let path = format!("{name}.ftask");
                std::fs::write(root.join(&path), file.to_canonical().unwrap().as_bytes()).unwrap();
                path
            });
            let look = |file: &Opened| check(&root, "robot.fbot", file, task.as_deref()).unwrap();
            let codes = |answer: &Tree, only_fails: bool| -> Vec<String> {
                let found = get(answer, &["findings"]).as_array().unwrap();
                let counts =
                    |f: &&Tree| !only_fails || get(f, &["severity"]).as_str() == Some("fails");
                found
                    .iter()
                    .filter(counts)
                    .map(|f| get(f, &["code"]).as_str().unwrap().into())
                    .collect()
            };
            let sound = look(&specimen(&root, row, false));
            assert_eq!(
                codes(&sound, true),
                Vec::<String>::new(),
                "{id}: the sound robot fails"
            );
            let known = codes(&sound, false);

            let broken = specimen(&root, row, true);
            let answer = look(&broken);
            let found = get(&answer, &["findings"]).as_array().unwrap();
            let is_new = |f: &&Tree| !known.iter().any(|k| get(f, &["code"]).as_str() == Some(k));
            let first = found
                .iter()
                .find(is_new)
                .unwrap_or_else(|| panic!("{id}: nothing new found"));
            let code = get(first, &["code"]).as_str().unwrap();
            assert_eq!(Some(code), get(row, &["code"]).as_str(), "{id}: {first:?}");
            let place = if row.get("replace").is_some() {
                "links"
            } else {
                "fields"
            };
            let named = get(first, &[place])
                .as_array()
                .unwrap()
                .first()
                .and_then(Tree::as_str);
            let right = get(row, &["names"]).as_array().unwrap();
            assert!(
                right.iter().any(|n| n.as_str() == named),
                "{id}: it names {named:?}"
            );

            let Some(edit) = get(first, &["edits"]).as_array().unwrap().first() else {
                continue;
            };
            let [field, after] = ["field", "after"].map(|k| get(edit, &[k]).as_str().unwrap());
            let repaired = Opened::new(broken.design.edited(&[(field, after)]).unwrap().0);
            let left = codes(&look(&repaired), true);
            let before = codes(&answer, true);
            assert!(
                !left.iter().any(|c| c == code),
                "{id}: {field}={after} leaves it"
            );
            assert!(
                left.iter().all(|c| before.contains(c)),
                "{id}: {field}={after} adds one of {left:?}"
            );
        }
        assert_eq!(seen, SOME.len());
    }

    #[test]
    fn numbers_have_six_digits_and_no_infinity() {
        assert!(real(1. / 3.).same_value(&number(0.333333)));
        assert!(real(-0.).same_value(&number(0)));
        assert!(real(f64::INFINITY).same_value(&Tree::Null));
    }
}
