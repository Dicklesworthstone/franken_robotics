//! What a request names becomes addresses here, and what an address names is found again.

use super::{
    AUTO, HOLD, SILL, bad_input, eval_compare,
    mission::{self, Mission},
    motors::Measured,
    profile, recorded, scene,
    scene::Floor,
    step, unmapped,
};
use crate::{
    envelope::{HandlerFault, Tree},
    envelope_meter::machine,
    handlers::{
        control::auto::{self, Baseline},
        design,
        documents::{MAX_DOCUMENT_BYTES, MAX_FILE_BYTES},
        scene::Terrain,
        sim_run::{
            batch,
            referee::{foundation_pin, steps_of},
            scene::RobotInput,
            stack_guard::{object, text},
        },
    },
};
use frob_arena::cells::{Cell, IDEAL, NONE, RUNNER_VERSION, is_name};
use frob_chronicle::{
    cells::ChronicleCells,
    m0::{FsqliteLedger, TableId},
    replay::{self, RetainedDesign, SceneSource},
};
use frob_core::{
    fork::WorldAddr,
    id::{Blake3, hash_blob},
};
use frob_design::Design;
use frob_fsim::referee::{
    batch::{MAX_WORKERS, Randomization},
    profile::ProfileRow,
    scene::{SceneOptions, SceneRobot},
    sill::{Cart, HORIZON_S, LAWS},
};
use frob_spec::task::{Study, TaskSpec};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

/// Some episodes of one robot, as a line of a plan or the options of a request state them.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::handlers) struct Asked {
    /// A robot of the catalog, or a file.
    pub design: String,
    pub scene: Option<String>,
    pub controller: Option<String>,
    pub hold: Option<String>,
    /// `sill-crossing`, a file of ranges to draw from, or `none` for the robot as it is written.
    pub task: Option<String>,
    /// A file that says where the robot runs, what it has to do and for how long, in place of the scene, the task and the
    /// time.
    pub mission: Option<String>,
    /// Of the sill task: `rest` or `run-up`.
    pub start: Option<String>,
    pub seconds: Option<String>,
    pub run_seed: u64,
    pub worlds: Range<u64>,
    pub episode: u64,
    pub contact_profile: Option<String>,
    pub half_step: bool,
    /// The longest step in seconds that the other robots of the same answer allow ([`Lab::longest_step_s`]). Robots that
    /// are compared run in the same steps and under the same contact profile.
    pub longest_step_s: f64,
}

impl Asked {
    /// This robot in these worlds, with nothing else stated.
    pub fn of(design: &str, run_seed: u64, worlds: Range<u64>) -> Self {
        Self {
            design: design.to_owned(),
            scene: None,
            controller: None,
            hold: None,
            task: None,
            mission: None,
            start: None,
            seconds: None,
            run_seed,
            worlds,
            episode: 0,
            contact_profile: None,
            half_step: false,
            longest_step_s: f64::INFINITY,
        }
    }

    /// The sill task of `eval compare`.
    pub fn sill(design: &str, start: &str, run_seed: u64, worlds: Range<u64>) -> Self {
        Self {
            task: Some(eval_compare::TASK.to_owned()),
            start: Some(start.to_owned()),
            ..Self::of(design, run_seed, worlds)
        }
    }

    fn from_line(line: &Tree) -> Result<Self, HandlerFault> {
        const MEMBERS: [&str; 14] = [
            "design",
            "scene",
            "controller",
            "hold",
            "task",
            "mission",
            "start",
            "seconds",
            "run_seed",
            "world",
            "worlds",
            "episode",
            "contact_profile",
            "half_step",
        ];
        let members = line
            .as_object()
            .ok_or_else(|| bad_input("cells", "no object", "one JSON object in each line"))?;
        let mut seen = BTreeSet::new();
        for (name, _) in members {
            if !MEMBERS.contains(&name.as_str()) || !seen.insert(name) {
                return Err(bad_input("cells", name, &MEMBERS.join(", ")));
            }
        }
        let string = |name: &str| match line.get(name) {
            None => Ok(None),
            Some(Tree::Str(value)) => Ok(Some(value.clone())),
            Some(_) => Err(bad_input("cells", name, "text")),
        };
        let whole = |name: &str, default: u64| match line.get(name) {
            None => Ok(default),
            Some(value) => value
                .as_int53()
                .and_then(|n| u64::try_from(n).ok())
                .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
                .ok_or_else(|| bad_input("cells", name, "a whole number")),
        };
        let (first, count) = (whole("world", 0)?, whole("worlds", 1)?);
        let worlds = first..first.saturating_add(count);
        if count == 0 {
            return Err(bad_input("cells", "worlds: 0", "at least one world"));
        }
        Ok(Self {
            design: string("design")?
                .ok_or_else(|| bad_input("cells", "no design", "a design in each line"))?,
            scene: string("scene")?,
            controller: string("controller")?,
            hold: string("hold")?,
            task: string("task")?,
            mission: string("mission")?,
            start: string("start")?,
            seconds: string("seconds")?,
            run_seed: whole("run_seed", 0)?,
            worlds,
            episode: whole("episode", 0)?,
            contact_profile: string("contact_profile")?,
            half_step: match line.get("half_step") {
                None => false,
                Some(value) => value
                    .as_bool()
                    .ok_or_else(|| bad_input("cells", "half_step", "true or false"))?,
            },
            longest_step_s: f64::INFINITY,
        })
    }
}

/// More cells than an hour of one computer can run.
pub(super) const MOST_CELLS: u64 = 100_000;

/// A design, what its controller is made for (the friction of a level floor and, in a mission, the payload), and the contact
/// profile.
type PilotKey = (String, String, Blake3);

/// Everything that the cells of one request name, in memory and ready to run.
pub(in crate::handlers) struct Lab {
    root: PathBuf,
    /// Which design a name in the request stands for, as a cart of the sill task and otherwise.
    known: BTreeMap<(bool, String), String>,
    robots: BTreeMap<String, Arc<RobotInput>>,
    /// The templates among the robots, on which a mission can put a payload of its own.
    designs: BTreeMap<String, Design>,
    /// The card files that these templates name.
    cards: BTreeMap<String, scene::motors::Files>,
    carts: BTreeMap<String, (Cart, RetainedDesign)>,
    floors: BTreeMap<String, Floor>,
    draws: BTreeMap<String, (Randomization, Vec<u8>)>,
    pub(super) missions: BTreeMap<String, Mission>,
    /// What each mission file is called and which study it asks for.
    files: BTreeMap<String, Named>,
    pilots: BTreeMap<PilotKey, Arc<Baseline>>,
    /// How the motors of some cells start.
    pub(super) warm: BTreeMap<String, Measured>,
    /// Steps made and seconds spent on them, for each design.
    speeds: Mutex<BTreeMap<String, (f64, f64)>>,
}

/// A mission as its file states it, with what the cells leave out.
#[derive(Debug, Clone)]
pub(in crate::handlers) struct Named {
    pub name: String,
    pub task_id: String,
    /// The mission in the addresses of its cells.
    pub run_id: String,
    pub study: Study,
}

/// Runs `f` on every item, on at most [`MAX_WORKERS`] threads, and returns the results in the order of the items.
pub(super) fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let threads = thread::available_parallelism().map_or(1, usize::from);
    let work = || {
        let mut mine = Vec::new();
        while let Some((i, item)) = {
            let i = next.fetch_add(1, Ordering::Relaxed);
            items.get(i).map(|item| (i, item))
        } {
            mine.push((i, f(item)));
        }
        mine
    };
    let mut all: Vec<(usize, R)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..threads.min(MAX_WORKERS).min(items.len()))
            .map(|_| scope.spawn(work))
            .collect();
        let done = workers.into_iter().map(|w| match w.join() {
            Ok(mine) => mine,
            Err(panic) => std::panic::resume_unwind(panic),
        });
        done.flatten().collect()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// The same episode in each of these worlds.
fn in_each_world(cell: &Cell, worlds: &Range<u64>) -> Vec<Cell> {
    let of = |world| {
        let mut cell = cell.clone();
        cell.address.world = world;
        cell
    };
    worlds.clone().map(of).collect()
}

/// The controller that a line asks for, or its constant pose. `auto` is what a line gets that names neither.
fn controlled(asked: &Asked, auto: bool) -> Result<String, HandlerFault> {
    let auto = match asked.controller.as_deref() {
        None => auto,
        Some(NONE) => false,
        Some(auto::AUTO) => true,
        Some(other) => return Err(bad_input("controller", other, "auto or none")),
    };
    match (auto, asked.hold.as_deref()) {
        (true, Some(hold)) => Err(bad_input("hold", hold, scene::NO_HOLD)),
        (true, None) => Ok(auto::AUTO.to_owned()),
        (false, Some(hold)) => {
            let name = format!("{HOLD}{}", scene::one_spelling(hold)?);
            let required = "joint names of visible ASCII characters without spaces, and fewer than 4000 characters in all";
            is_name(&name)
                .then_some(name)
                .ok_or_else(|| bad_input("hold", hold, required))
        }
        (false, None) => Ok(NONE.to_owned()),
    }
}

/// A mass as a design states it, which has nine decimals and no exponent.
fn load(kg: f64) -> String {
    let digits = format!("{kg:.9}");
    let digits = digits.trim_end_matches('0').trim_end_matches('.');
    format!("{digits}kg")
}

fn floor_name(floor: &Floor) -> String {
    match floor {
        Floor::Level(friction) => format!("flat:{friction}"),
        Floor::World(terrain) => terrain.id().to_owned(),
    }
}

/// The ranges with all their defaults written out. Files that ask for the same draws are one mission.
pub(super) fn written_out(ranges: Randomization) -> Result<(String, Vec<u8>), HandlerFault> {
    let document = object([
        ("schema", text("frob.task/1")),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
        ("randomization", batch::settings(ranges)),
    ]);
    let bytes = document.to_canonical().map_err(unmapped)?;
    let name = format!("task:{}", hash_blob(bytes.as_bytes()));
    Ok((name, bytes.as_bytes().to_vec()))
}

fn catalog(name: &str) -> Option<SceneRobot> {
    SceneRobot::ALL.into_iter().find(|r| r.as_str() == name)
}

/// Only the engine and the rules that a cell was run with give its bits again.
fn current(cell: &Cell) -> Result<(), HandlerFault> {
    let pin = foundation_pin()?;
    if cell.engine == pin && cell.runner == RUNNER_VERSION {
        return Ok(());
    }
    let observed = format!("engine {}, runner version {}", cell.engine, cell.runner);
    let required = format!("engine {pin}, runner version {RUNNER_VERSION}, which this program has");
    Err(bad_input("cell", &observed, &required))
}

impl Lab {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            known: BTreeMap::new(),
            robots: BTreeMap::new(),
            designs: BTreeMap::new(),
            cards: BTreeMap::new(),
            carts: BTreeMap::new(),
            floors: BTreeMap::new(),
            draws: BTreeMap::new(),
            missions: BTreeMap::new(),
            files: BTreeMap::new(),
            pilots: BTreeMap::new(),
            warm: BTreeMap::new(),
            speeds: Mutex::default(),
        }
    }

    /// The cells of a `.jsonl` file: in each line what [`Asked`] takes, or a whole address whose inputs `store` has.
    pub fn read(
        &mut self,
        path: &str,
        store: Option<&ChronicleCells>,
    ) -> Result<Vec<Cell>, HandlerFault> {
        let project = crate::handlers::documents::project(&self.root, "cells")?;
        let file = crate::handlers::documents::read_from(&project, path, "cells")?;
        let mut cells = Vec::new();
        for (i, line) in file.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let of_line = |fault| at_line(i + 1, fault);
            let tree = Tree::parse(line.as_bytes()).map_err(|e| {
                of_line(bad_input(
                    "cells",
                    &e.message,
                    "one JSON object in each line",
                ))
            })?;
            if tree.get("schema").is_some() {
                let cell = Cell::from_bytes(line.as_bytes()).map_err(|e| {
                    of_line(bad_input("cells", &e.to_string(), "an address of a cell"))
                })?;
                self.recall(store, &cell).map_err(of_line)?;
                cells.push(cell);
            } else {
                let asked = Asked::from_line(&tree).map_err(of_line)?;
                cells.extend(self.add(&asked).map_err(of_line)?);
            }
            if cells.len() as u64 > MOST_CELLS {
                let required =
                    format!("at most {MOST_CELLS} cells, in several plans if there are more");
                return Err(of_line(bad_input(
                    "cells",
                    &cells.len().to_string(),
                    &required,
                )));
            }
        }
        if cells.is_empty() {
            return Err(bad_input("cells", "an empty plan", "at least one cell"));
        }
        Ok(cells)
    }

    /// The addresses of these episodes. A baseline controller has no digest yet; [`Self::settle`] gives it one.
    pub fn add(&mut self, asked: &Asked) -> Result<Vec<Cell>, HandlerFault> {
        let worlds = asked.worlds.end.saturating_sub(asked.worlds.start);
        if worlds > MOST_CELLS {
            let required = format!("at most {MOST_CELLS}");
            return Err(bad_input("worlds", &worlds.to_string(), &required));
        }
        let last = asked.worlds.end.saturating_sub(1);
        recorded(&WorldAddr::new(asked.run_seed, last, asked.episode))?;
        let sill = asked.task.as_deref() == Some(eval_compare::TASK);
        let mission = match &asked.mission {
            Some(path) => Some(self.mission(path)?.run_id),
            None => None,
        };
        let design = self.design(sill && mission.is_none(), &asked.design)?;
        let own = self.robots.get(&design);
        let own = own.map_or(Ok(f64::INFINITY), |robot| robot.longest_step_s())?;
        let longest_s = own.min(asked.longest_step_s);
        let laws: &[&str] = if let Some(id) = &mission {
            &self.missions[id].laws
        } else if sill {
            &LAWS
        } else {
            &[]
        };
        let row = eval_compare::profile_for(asked.contact_profile.as_deref(), laws, longest_s)?;
        let whole = row.profile.step_within(longest_s);
        let halves = if asked.half_step { 2 } else { 1 };
        let step = (whole.num(), whole.den() * halves);
        if let Some(path) = &asked.mission {
            return self.on_a_mission(asked, path, step, row);
        }
        let horizon = if sill {
            if let Some(seconds) = &asked.seconds {
                return Err(bad_input(
                    "seconds",
                    seconds,
                    "none, the sill task has its own horizon",
                ));
            }
            HORIZON_S.to_string()
        } else {
            asked.seconds.clone().unwrap_or_else(|| "2".to_owned())
        };
        let ticks = steps_of(&horizon, (u128::from(step.0), u128::from(step.1)))
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| {
                let required = format!("a whole number of steps of {}/{} s", step.0, step.1);
                bad_input("seconds", &horizon, &required)
            })?;
        let digest = Blake3::from_hex(&row.profile.digest()).map_err(unmapped)?;
        let first = WorldAddr::new(asked.run_seed, asked.worlds.start, asked.episode);
        let mut cell = Cell::new(
            design,
            NONE,
            first,
            (ticks, step),
            digest,
            foundation_pin()?,
        );
        if sill {
            self.at_the_sill(asked, &mut cell)?;
        } else {
            self.on_a_floor(asked, &mut cell)?;
        }
        Ok(in_each_world(&cell, &asked.worlds))
    }

    /// The longest step in seconds that the motors of all these robots allow.
    pub fn longest_step_s(&mut self, names: &[String]) -> Result<f64, HandlerFault> {
        let mut longest_s = f64::INFINITY;
        for name in names {
            let id = self.design(false, name)?;
            longest_s = longest_s.min(self.robots[&id].longest_step_s()?);
        }
        Ok(longest_s)
    }

    /// Reads a mission file, once.
    pub fn mission(&mut self, path: &str) -> Result<Named, HandlerFault> {
        if let Some(named) = self.files.get(path) {
            return Ok(named.clone());
        }
        if !path.ends_with(".ftask") {
            return Err(bad_input(
                "mission",
                path,
                "a relative path to a .ftask file",
            ));
        }
        let project = crate::handlers::documents::project(&self.root, "mission")?;
        let file = crate::handlers::documents::read_from(&project, path, "mission")?;
        let spec = TaskSpec::read(file.as_bytes()).map_err(|e| mission::refuse(&e))?;
        let mission = Mission::new(&spec)?;
        let named = Named {
            name: spec.name.clone(),
            task_id: spec.task_id().map_err(unmapped)?.to_string(),
            run_id: mission.id.clone(),
            study: spec.study,
        };
        self.missions.insert(mission.id.clone(), mission);
        self.files.insert(path.to_owned(), named.clone());
        Ok(named)
    }

    /// The cells of a mission. It says where the robot runs, how long, and what differs from world to world.
    fn on_a_mission(
        &mut self,
        asked: &Asked,
        path: &str,
        step: (u64, u64),
        row: &ProfileRow,
    ) -> Result<Vec<Cell>, HandlerFault> {
        for (name, value) in [
            ("scene", &asked.scene),
            ("task", &asked.task),
            ("start", &asked.start),
            ("seconds", &asked.seconds),
        ] {
            if let Some(value) = value {
                return Err(bad_input(
                    name,
                    value,
                    "none beside a mission, which states it",
                ));
            }
        }
        if asked.episode != 0 {
            let required = "0, because a mission draws everything from the seed and the world";
            return Err(bad_input("episode", &asked.episode.to_string(), required));
        }
        let id = self.mission(path)?.run_id;
        let design = self.design(false, &asked.design)?;
        let mission = &self.missions[&id];
        self.fits(mission, &design)?;
        let first = WorldAddr::new(asked.run_seed, asked.worlds.start, 0);
        let digest = Blake3::from_hex(&row.profile.digest()).map_err(unmapped)?;
        let length = (mission.steps(step)?, step);
        let mut cell = Cell::new(
            design,
            mission::WORLD,
            first,
            length,
            digest,
            foundation_pin()?,
        );
        cell.mission = id;
        cell.controller = controlled(asked, asked.hold.is_none())?;
        self.equip(&mut cell)?;
        Ok(in_each_world(&cell, &asked.worlds))
    }

    /// Refuses a robot that a mission is not for, or that cannot carry one of its payloads.
    fn fits(&self, mission: &Mission, design: &str) -> Result<(), HandlerFault> {
        let template = self.designs.get(design);
        let family = template.and_then(Design::family).map(|f| f.name());
        let families = &mission.spec.robot_family;
        if !families.is_empty() && !family.is_some_and(|f| families.iter().any(|x| x == f)) {
            let observed = format!("robot_family: {}", family.unwrap_or("a robot from a file"));
            return Err(bad_input("mission", &observed, &families.join(" or ")));
        }
        for payload in mission.payloads() {
            if template.is_some() || payload != 0. {
                self.carrying(design, payload)?;
            }
        }
        Ok(())
    }

    /// The robot with this payload on it, and not with the one that its design is rated for.
    pub(super) fn carrying(
        &self,
        design: &str,
        payload_kg: f64,
    ) -> Result<Arc<RobotInput>, HandlerFault> {
        let load = load(payload_kg);
        let refuse = |observed: &str, required: &str| {
            let observed = format!("payload {load}: {observed}");
            bad_input("mission", &observed, required)
        };
        let Some(template) = self.designs.get(design) else {
            if payload_kg != 0. {
                let required = "a template, which has a place for a payload";
                return Err(refuse("a robot from a file", required));
            }
            let robot = self.robots.get(design).cloned();
            return robot.ok_or_else(|| Self::missing("design", design));
        };
        let changed = template.edited(&[("rated_payload", &load)]);
        let (loaded, _) = changed.map_err(|e| {
            let observed = format!("{} {}", e.field, e.observed);
            refuse(&observed, &e.required)
        })?;
        let none = scene::motors::Files::new();
        let cards = self.cards.get(design).unwrap_or(&none);
        RobotInput::template(&loaded, cards).map(Arc::new)
    }

    /// The id of a robot of the catalog or of a file, which is read once.
    fn design(&mut self, cart: bool, name: &str) -> Result<String, HandlerFault> {
        let asked = (cart, name.to_owned());
        if let Some(id) = self.known.get(&asked) {
            return Ok(id.clone());
        }
        let id = if let (Some(robot), false) = (catalog(name), cart) {
            let robot = RobotInput::catalog(robot)?;
            let id = robot.model_id.clone();
            self.robots.insert(id.clone(), Arc::new(robot));
            id
        } else {
            if !crate::handlers::sim_run::is_robot_file(name) {
                let required =
                    "a robot of the catalog, or a relative path to a .fbot, MJCF or URDF file";
                return Err(bad_input("design", name, required));
            }
            self.take(cart, design::open(&self.root, name, "design")?)?
        };
        self.known.insert(asked, id.clone());
        Ok(id)
    }

    fn take(&mut self, cart: bool, opened: design::Opened) -> Result<String, HandlerFault> {
        let id = opened.design.id().map_err(design::refuse)?.to_string();
        if cart {
            let document = opened.design.canonical_bytes().map_err(design::refuse)?;
            let (_, cart) = eval_compare::cart(&opened, "design")?;
            let retained = RetainedDesign {
                document,
                meshes: opened.external.map(|file| file.assets).unwrap_or_default(),
                cards: None,
            };
            self.carts.insert(id.clone(), (cart, retained));
        } else {
            let template = opened.external.is_none();
            let template = template.then(|| (opened.design.clone(), opened.cards.clone()));
            // A cell states its world, so that the surroundings in a robot's own file never count.
            let robot = RobotInput::document(opened, true)?;
            // The id of a design covers the names of its card files, and not what stands in them.
            let motors = |robot: &RobotInput| robot.motors.as_ref().map(|cards| cards.digest());
            if let Some(held) = self.robots.get(&id)
                && motors(held) != motors(&robot)
            {
                let required = "the same card files beside every copy of one design in a request";
                return Err(bad_input("design", &id, required));
            }
            if let Some((design, cards)) = template {
                self.designs.insert(id.clone(), design);
                self.cards.insert(id.clone(), cards);
            }
            self.robots.insert(id.clone(), Arc::new(robot));
        }
        Ok(id)
    }

    fn at_the_sill(&self, asked: &Asked, cell: &mut Cell) -> Result<(), HandlerFault> {
        for (name, value) in [
            ("scene", &asked.scene),
            ("controller", &asked.controller),
            ("hold", &asked.hold),
        ] {
            if let Some(value) = value {
                return Err(bad_input(name, value, "none, the sill task has its own"));
            }
        }
        if asked.episode != 0 {
            let required = "0, because the sill task draws its worlds from seed and world alone";
            return Err(bad_input("episode", &asked.episode.to_string(), required));
        }
        let start = asked.start.as_deref().unwrap_or(eval_compare::STARTS[0]);
        if !eval_compare::STARTS.contains(&start) {
            return Err(bad_input(
                "start",
                start,
                &eval_compare::STARTS.join(" or "),
            ));
        }
        cell.world = format!("{SILL}/{start}");
        cell.controller = SILL.to_owned();
        cell.mission = SILL.to_owned();
        Ok(())
    }

    fn on_a_floor(&mut self, asked: &Asked, cell: &mut Cell) -> Result<(), HandlerFault> {
        if let Some(start) = &asked.start {
            return Err(bad_input("start", start, "none, only the sill task has it"));
        }
        cell.controller = controlled(asked, false)?;
        let auto = cell.controller == auto::AUTO;
        let named = asked.scene.as_deref().filter(|scene| *scene != NONE);
        let named = named
            .map(|scene| Floor::named(&self.root, scene))
            .transpose()?;
        // A template stands on a floor unless it is given another, and a controller is made for a robot on a floor.
        let stands = self
            .robots
            .get(&cell.design)
            .is_some_and(|robot| robot.stands_on_a_floor());
        let usual = || (auto || stands).then_some(Floor::Level(scene::FLOOR_FRICTION));
        if let Some(floor) = named.or_else(usual) {
            cell.world = floor_name(&floor);
            self.floors.entry(cell.world.clone()).or_insert(floor);
        }
        if asked.task.as_deref() != Some(NONE) {
            let (ranges, _) = batch::read_task(&self.root, asked.task.as_deref())?;
            let (name, document) = written_out(ranges)?;
            cell.mission = name.clone();
            self.draws.insert(name, (ranges, document));
        }
        self.equip(cell)
    }

    /// Finds what a whole address names, from the inputs that `store` kept.
    pub fn recall(
        &mut self,
        store: Option<&ChronicleCells>,
        cell: &Cell,
    ) -> Result<(), HandlerFault> {
        current(cell)?;
        profile(&cell.profile)?;
        recorded(&cell.address)?;
        // Whatever this program cannot do for an address must not be stored as the result of that address.
        let sill = cell.mission == SILL;
        let controller = match cell.controller.strip_prefix(HOLD) {
            _ if sill => cell.controller == SILL,
            Some(hold) => scene::one_spelling(hold).is_ok_and(|one| one == hold),
            None => cell.controller == NONE || cell.controller.starts_with(AUTO),
        };
        let episode = cell.address.episode;
        for (field, stated, fits, required) in [
            (
                "start",
                &cell.start,
                cell.start == NONE,
                "none, until RC2-18",
            ),
            (
                "sensing",
                &cell.sensing,
                cell.sensing == IDEAL,
                "ideal, because no controller reads a sensor yet",
            ),
            (
                "controller",
                &cell.controller,
                controller,
                "none, a pose with its joints in the order of their names, a baseline controller, or the one of the sill task",
            ),
            (
                "episode",
                &episode.to_string(),
                !sill || episode == 0,
                "0 for the sill task",
            ),
        ] {
            if !fits {
                return Err(bad_input("cell", &format!("{field} {stated}"), required));
            }
        }
        let missing = |what: &str, name: &str| {
            let required =
                format!("a {what} that this ledger holds, or a line that names its file");
            bad_input("cell", name, &required)
        };
        let input = |name: &str| match store {
            Some(store) => store.input(name).map_err(unmapped),
            None => Ok(None),
        };
        let cart = cell.mission == SILL;
        let held = if cart {
            self.carts.contains_key(&cell.design)
        } else {
            self.robots.contains_key(&cell.design)
        };
        if !held {
            let mut catalog = SceneRobot::ALL.into_iter().map(RobotInput::catalog);
            let named = catalog.find(|r| r.as_ref().is_ok_and(|r| r.model_id == cell.design));
            if let Some(robot) = named {
                self.robots.insert(cell.design.clone(), Arc::new(robot?));
            } else {
                let ledger = store.map(ChronicleCells::ledger);
                let stored = ledger
                    .map(|ledger| stored_design(ledger, cell))
                    .transpose()?
                    .flatten();
                let opened = stored.ok_or_else(|| missing("design", &cell.design))?;
                if self.take(cart, opened)? != cell.design {
                    return Err(unmapped(format!(
                        "the ledger holds another design as {}",
                        cell.design
                    )));
                }
            }
        }
        if cart {
            return self.check_motors(cell);
        }
        if mission::is(&cell.mission) {
            if !self.missions.contains_key(&cell.mission) {
                let document = input(&cell.mission)?;
                let document = document.ok_or_else(|| missing("mission", &cell.mission))?;
                let spec = TaskSpec::read(&document).map_err(|e| mission::refuse(&e))?;
                let mission = Mission::new(&spec)?;
                if mission.id != cell.mission {
                    let named = &cell.mission;
                    return Err(unmapped(format!(
                        "the ledger holds another mission as {named}"
                    )));
                }
                self.missions.insert(mission.id.clone(), mission);
            }
            let mission = &self.missions[&cell.mission];
            let own = (mission::WORLD, 0, mission.steps(cell.step)?);
            let stated = (cell.world.as_str(), cell.address.episode, cell.ticks);
            if stated != own {
                let say = |(world, episode, ticks): (&str, u64, u64)| {
                    format!("world {world}, episode {episode}, {ticks} steps")
                };
                let required = say(own) + ", as its mission has it";
                return Err(bad_input("cell", &say(stated), &required));
            }
            self.fits(mission, &cell.design)?;
            return self.check_motors(cell);
        }
        if cell.world != NONE && !self.floors.contains_key(&cell.world) {
            let floor = if cell.world.starts_with("flat:") {
                Floor::named(&self.root, &cell.world)?
            } else {
                let recipe = input(&cell.world)?.ok_or_else(|| missing("world", &cell.world))?;
                let recipe = String::from_utf8(recipe).map_err(unmapped)?;
                Floor::World(Arc::new(Terrain::from_recipe(&recipe)?))
            };
            if floor_name(&floor) != cell.world {
                return Err(unmapped(format!(
                    "the ledger holds another world as {}",
                    cell.world
                )));
            }
            self.floors.insert(cell.world.clone(), floor);
        }
        if cell.mission != NONE && !self.draws.contains_key(&cell.mission) {
            let document = input(&cell.mission)?.ok_or_else(|| missing("task", &cell.mission))?;
            let (ranges, _) = batch::parse_task(&cell.mission, &document)?;
            let (name, document) = written_out(ranges)?;
            if name != cell.mission {
                return Err(unmapped(format!(
                    "the ledger holds another task as {}",
                    cell.mission
                )));
            }
            self.draws.insert(name, (ranges, document));
        }
        self.check_motors(cell)
    }

    /// Gives every cell with a baseline controller the id of that controller. The ledger knows those it has seen, and
    /// the others are made now, unless `make` forbids it: the cells of an unknown controller are in no store.
    pub fn settle(
        &mut self,
        cells: &mut [Cell],
        store: Option<&ChronicleCells>,
        make: bool,
    ) -> Result<(), HandlerFault> {
        let mut names: BTreeMap<PilotKey, String> = BTreeMap::new();
        for pass in 0..2 {
            let mut unknown = Vec::new();
            for cell in cells.iter_mut().filter(|c| c.controller == auto::AUTO) {
                let key = self.pilot_key(cell)?;
                if let Some(name) = names.get(&key) {
                    cell.controller.clone_from(name);
                    continue;
                }
                let mut name = self.pilots.get(&key).map(controller).transpose()?;
                if let (None, Some(store)) = (&name, store) {
                    let kept = store.input(&memo(&key, cell)).map_err(unmapped)?;
                    name = kept.map(String::from_utf8).transpose().map_err(unmapped)?;
                }
                match name {
                    Some(name) => {
                        cell.controller.clone_from(&name);
                        names.insert(key, name);
                    }
                    None => unknown.push(cell.clone()),
                }
            }
            if pass == 1 || !make || unknown.is_empty() {
                break;
            }
            self.make_pilots(&unknown)?;
        }
        Ok(())
    }

    /// Makes the baseline controllers that these cells need and that are not there yet.
    pub fn make_pilots<'a>(
        &mut self,
        cells: impl IntoIterator<Item = &'a Cell>,
    ) -> Result<(), HandlerFault> {
        let mut needed: BTreeMap<PilotKey, &Cell> = BTreeMap::new();
        for cell in cells
            .into_iter()
            .filter(|c| c.controller.starts_with(auto::AUTO))
        {
            let key = self.pilot_key(cell)?;
            if !self.pilots.contains_key(&key) {
                needed.entry(key).or_insert(cell);
            }
        }
        let needed: Vec<_> = needed.into_iter().collect();
        let made = each(&needed, |(_, cell)| {
            let (friction, payload_kg) = self.made_for(cell)?;
            let robot = match payload_kg {
                Some(kg) => self.carrying(&cell.design, kg)?,
                None => Arc::clone(self.robot_of(cell)?),
            };
            let options = SceneOptions {
                profile: profile(&cell.profile)?.profile.clone(),
                ..SceneOptions::default()
            };
            let baseline = Baseline::new(&robot, &Floor::Level(friction), &options)?;
            let now = controller(&baseline)?;
            if cell.controller != auto::AUTO && cell.controller != now {
                let required = format!(
                    "{now}, which runner version {RUNNER_VERSION} makes for {}",
                    cell.design
                );
                return Err(bad_input("cell", &cell.controller, &required));
            }
            Ok(baseline)
        });
        for ((key, _), baseline) in needed.into_iter().zip(made) {
            self.pilots.insert(key, baseline?);
        }
        Ok(())
    }

    /// The friction of the level floor that the controller of a cell is made on, and the payload that a mission puts on a
    /// template.
    fn made_for(&self, cell: &Cell) -> Result<(f64, Option<f64>), HandlerFault> {
        if mission::is(&cell.mission) {
            let mission = self.mission_of(cell)?;
            let payload = self.designs.contains_key(&cell.design);
            return Ok((mission.friction, payload.then_some(mission.payload_kg)));
        }
        let floor = self.floor_of(cell)?;
        Ok((floor.map_or(scene::FLOOR_FRICTION, Floor::friction), None))
    }

    fn pilot_key(&self, cell: &Cell) -> Result<PilotKey, HandlerFault> {
        let made_for = match self.made_for(cell)? {
            (friction, Some(kg)) => format!("{friction}+{}", load(kg)),
            (friction, None) => friction.to_string(),
        };
        Ok((cell.design.clone(), made_for, cell.profile))
    }

    /// Keeps everything that these addresses name, before any of them runs.
    pub fn keep(&self, store: &mut ChronicleCells, cells: &[Cell]) -> Result<(), HandlerFault> {
        let mut inputs = Vec::new();
        let mut seen = BTreeSet::new();
        for cell in cells {
            if !seen.insert((
                &cell.design,
                &cell.world,
                &cell.controller,
                &cell.mission,
                cell.profile,
            )) {
                continue;
            }
            if cell.controller.starts_with(AUTO) {
                inputs.push((
                    memo(&self.pilot_key(cell)?, cell),
                    cell.controller.clone().into_bytes(),
                ));
            }
            if let Some(Floor::World(terrain)) = self.floors.get(&cell.world) {
                inputs.push((cell.world.clone(), terrain.recipe().as_bytes().to_vec()));
            }
            if let Some((_, document)) = self.draws.get(&cell.mission) {
                inputs.push((cell.mission.clone(), document.clone()));
            }
            if let Some(mission) = self.missions.get(&cell.mission) {
                inputs.push((cell.mission.clone(), mission.document.clone()));
            }
        }
        let named: BTreeSet<_> = cells
            .iter()
            .map(|c| (c.mission == SILL, &c.design))
            .collect();
        let mut designs = Vec::with_capacity(named.len());
        for (cart, design) in named {
            let (retained, is_mjcf) = if cart {
                let cart = self.carts.get(design);
                (cart.map(|(_, retained)| retained.clone()), true)
            } else if let Some(robot) = self.robots.get(design) {
                (robot.retained()?, robot.is_mjcf())
            } else {
                (None, false)
            };
            designs.extend(retained.map(|retained| (design, retained, is_mjcf)));
        }
        let kept = store.keep(|txn| {
            for (name, bytes) in &inputs {
                txn.put(name, bytes)?;
            }
            for (design, retained, is_mjcf) in &designs {
                let source = SceneSource {
                    design,
                    retained: Some(retained),
                    is_mjcf: *is_mjcf,
                    hold: None,
                };
                txn.robot(design, &source)?;
            }
            Ok(())
        });
        kept.map_err(unmapped)
    }

    pub(super) fn missing(what: &str, name: &str) -> HandlerFault {
        unmapped(format!("the {what} {name} of a cell was not set up"))
    }

    pub(super) fn mission_of(&self, cell: &Cell) -> Result<&Mission, HandlerFault> {
        let mission = self.missions.get(&cell.mission);
        mission.ok_or_else(|| Self::missing("mission", &cell.mission))
    }

    /// What the draw of its world changes for a cell of a mission.
    pub(super) fn drawn(&self, cell: &Cell) -> Tree {
        let world = u32::try_from(cell.address.world).unwrap_or(u32::MAX);
        let mission = self.missions.get(&cell.mission);
        let drawn = mission.map(|mission| mission.drawn(cell.address.run_seed, world));
        let drawn = drawn.into_iter().flatten();
        Tree::Obj(drawn.map(|(name, value)| (name, text(value))).collect())
    }

    pub(super) fn robot_of(&self, cell: &Cell) -> Result<&Arc<RobotInput>, HandlerFault> {
        let robot = self.robots.get(&cell.design);
        robot.ok_or_else(|| Self::missing("design", &cell.design))
    }

    pub(super) fn cart_of(&self, cell: &Cell) -> Result<&Cart, HandlerFault> {
        let cart = self.carts.get(&cell.design).map(|(cart, _)| cart);
        cart.ok_or_else(|| Self::missing("cart", &cell.design))
    }

    pub(super) fn floor_of(&self, cell: &Cell) -> Result<Option<&Floor>, HandlerFault> {
        if cell.world == NONE {
            return Ok(None);
        }
        let floor = self.floors.get(&cell.world);
        floor
            .map(Some)
            .ok_or_else(|| Self::missing("world", &cell.world))
    }

    pub(super) fn ranges_of(&self, cell: &Cell) -> Result<Option<Randomization>, HandlerFault> {
        if cell.mission == NONE {
            return Ok(None);
        }
        let ranges = self.draws.get(&cell.mission).map(|(ranges, _)| *ranges);
        ranges
            .map(Some)
            .ok_or_else(|| Self::missing("task", &cell.mission))
    }

    /// The controller of a cell, told about the floor and the step of this cell.
    pub(super) fn baseline_of(&self, cell: &Cell) -> Result<Option<Arc<Baseline>>, HandlerFault> {
        let level = Floor::Level(scene::FLOOR_FRICTION);
        let floor = self.floor_of(cell)?.unwrap_or(&level);
        self.baseline_on(cell, floor, self.robot_of(cell)?.foot_radius_m)
    }

    pub(super) fn baseline_on(
        &self,
        cell: &Cell,
        floor: &Floor,
        foot_radius_m: Option<f64>,
    ) -> Result<Option<Arc<Baseline>>, HandlerFault> {
        if !cell.controller.starts_with(AUTO) {
            return Ok(None);
        }
        let baseline = self.pilots.get(&self.pilot_key(cell)?);
        let baseline = baseline.ok_or_else(|| Self::missing("controller", &cell.controller))?;
        if controller(baseline)? != cell.controller {
            let required =
                controller(baseline)? + ", which this program makes for the same robot and floor";
            return Err(bad_input("cell", &cell.controller, &required));
        }
        Ok(Some(baseline.told(floor, foot_radius_m, step(cell)?.1)))
    }

    /// Counts the steps of a run and the time that they took.
    pub(super) fn took(&self, cell: &Cell, steps: u64, seconds: f64) {
        // A poisoned lock only means that another worker panicked, which ends the whole plan anyway.
        if let Ok(mut speeds) = self.speeds.lock() {
            let sum = speeds.entry(speed_name(cell)).or_default();
            sum.0 += steps as f64;
            sum.1 += seconds;
        }
    }

    /// The steps of all cells that ended since the start.
    pub fn steps(&self) -> u64 {
        let speeds = self.speeds.lock();
        speeds.map_or(0, |speeds| {
            speeds.values().map(|(steps, _)| *steps).sum::<f64>() as u64
        })
    }

    /// What was measured since the start, as rows of the ledger.
    pub fn speeds(&self) -> Vec<(String, String)> {
        let speeds = self.speeds.lock().map(|s| s.clone()).unwrap_or_default();
        let rows = speeds.into_iter().filter(|(_, (steps, _))| *steps > 0.);
        rows.map(|(name, (steps, seconds))| (name, (steps / seconds).to_string()))
            .collect()
    }

    /// Steps per second of one worker with a robot, if this computer has run it before.
    pub fn speed(ledger: &FsqliteLedger, cell: &Cell) -> Result<Option<f64>, HandlerFault> {
        let row = ledger
            .get_committed(TableId::Meta, speed_name(cell).as_bytes())
            .map_err(unmapped)?;
        let text = row.map(String::from_utf8).transpose().map_err(unmapped)?;
        Ok(text.and_then(|speed| speed.parse().ok()))
    }
}

/// A build without optimisation is many times slower, and its speeds say nothing about the other's.
fn speed_name(cell: &Cell) -> String {
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    format!(
        "cell.speed/1/{}/{build}/{}/{}",
        machine(),
        cell.design,
        cell.profile
    )
}

fn controller(baseline: &Arc<Baseline>) -> Result<String, HandlerFault> {
    let (id, _) = baseline.identity();
    let hex = id
        .strip_prefix("c:")
        .ok_or_else(|| unmapped(format!("{id} is no controller")))?;
    Ok(format!("{AUTO}{hex}"))
}

/// Where the ledger remembers which controller the baseline rule gave. A repeated plan then runs nothing at all.
fn memo((design, friction, profile): &PilotKey, cell: &Cell) -> String {
    format!(
        "auto/{design}/{friction}/{profile}/{}/{}",
        cell.engine, cell.runner
    )
}

/// The design of a cell as a ledger kept it, with its meshes and the cards of its motors.
fn stored_design(
    ledger: &FsqliteLedger,
    cell: &Cell,
) -> Result<Option<design::Opened>, HandlerFault> {
    let id = &cell.design;
    let row = ledger
        .get_committed(TableId::Meta, replay::source_key(id).as_bytes())
        .map_err(unmapped)?;
    let Some(row) = row else { return Ok(None) };
    let source = Tree::parse(&row).map_err(|e| unmapped(e.message))?;
    let digest = source.get("document").and_then(Tree::as_str);
    let digest = digest.ok_or_else(|| unmapped(format!("{id} is stored without its document")))?;
    let blob = |key: &str, limit: u64| scene::retained_blob(ledger, key, limit);
    let bytes = blob(digest, MAX_DOCUMENT_BYTES)?;
    let blob = |key: &str, limit: u64| blob(key, limit.max(MAX_FILE_BYTES));
    let mut opened = design::retained(&bytes, &blob)?;
    if let Some(digest) = cell.motors.strip_prefix("motors:") {
        opened.cards = scene::motor_cards(ledger, digest)?;
    }
    Ok(Some(opened))
}

/// The same refusal with the line of the plan that caused it.
fn at_line(line: usize, fault: HandlerFault) -> HandlerFault {
    match fault {
        HandlerFault::Refused { code, mut fields } => {
            fields.observed = format!("line {line}: {}", fields.observed);
            fields.pointer = "/cells".into();
            HandlerFault::Refused { code, fields }
        }
        HandlerFault::Unmapped(e) => HandlerFault::Unmapped(format!("line {line}: {e}")),
    }
}
