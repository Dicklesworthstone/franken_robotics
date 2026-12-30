//! Addresses, records, resuming and ranking of cells (RC2-11), with a store in memory and an episode that is a hash.
//! The ledger's store is tested in `frob-chronicle`, real episodes in `frob-verbs`.

use frob_arena::cells::{
    Answer, Cell, CellError, CellId, CellStore, Counts, Done, Edit, Fault, Limits, Margin,
    Progress, Record, Status, cross, neighbour, rank, run,
};
use frob_core::{fork::WorldAddr, id::hash_blob};
use std::{
    collections::{BTreeMap, HashMap},
    sync::atomic::{AtomicUsize, Ordering},
};

fn cell() -> Cell {
    let address = WorldAddr::new(7, 3, 0);
    let profile = hash_blob(b"profile");
    Cell::new("d:a", "s:a", address, (5_000, (1, 1_000)), profile, "e1")
}

fn id(cell: &Cell) -> CellId {
    cell.id().expect("a sound cell")
}

fn record(status: Status, final_digest: &str) -> Record {
    Record {
        status,
        failure: (status != Status::Completed).then(|| (17, "fell".into())),
        ticks: 17,
        measures: BTreeMap::from([("gone_m".into(), 0.1), ("worst_tilt_rad".into(), 1e-9)]),
        margins: vec![
            Margin {
                requirement: "speed".into(),
                truth: "violated".into(),
                margin: Some(-2.5),
                decided: Some((12, -0.25)),
                unit: "m/s".into(),
                basis: "run".into(),
            },
            Margin {
                requirement: "charge".into(),
                truth: "unknown".into(),
                margin: None,
                decided: None,
                unit: "1".into(),
                basis: "not judged: no battery".into(),
            },
        ],
        start_digest: "start".into(),
        final_digest: final_digest.into(),
        trace_digest: None,
    }
}

/// The episode of a cell: what comes out depends on its address alone.
fn episode(cell: &Cell) -> Record {
    let id = id(cell).to_string();
    let hash = hash_blob(id.as_bytes());
    let status = Status::ALL[usize::from(hash.as_bytes()[0]) % Status::ALL.len()];
    record(status, &hash.to_hex())
}

/// Keeps records as a ledger does, and counts what is asked of it.
#[derive(Default)]
struct Memory {
    records: HashMap<CellId, Vec<Record>>,
    broken: bool,
}

impl CellStore for Memory {
    type Error = &'static str;

    fn record(&self, id: &CellId) -> Result<Option<Record>, Self::Error> {
        Ok(self.records.get(id).map(|all| all[0].clone()))
    }

    fn contested(&self, id: &CellId) -> Result<bool, Self::Error> {
        Ok(self.records.get(id).is_some_and(|all| all.len() > 1))
    }

    fn insert(&mut self, done: &[Done]) -> Result<Vec<usize>, Self::Error> {
        if self.broken {
            return Err("disk full");
        }
        let mut others = Vec::new();
        for (i, new) in done.iter().enumerate() {
            assert_eq!(new.id, id(&new.cell));
            let all = self.records.entry(new.id).or_default();
            if !all.contains(&new.record) {
                all.push(new.record.clone());
            }
            if all.len() > 1 {
                others.push(i);
            }
        }
        Ok(others)
    }
}

const ALL: Limits = Limits {
    workers: 4,
    cells: None,
    until: None,
};

type Outcome = Result<Progress, Fault<&'static str, String>>;

fn run_all(cells: &[Cell], store: &mut Memory, limits: &Limits) -> Outcome {
    let one = |i: usize, _: &(dyn Fn() -> bool + Sync)| Ok(Some(episode(&cells[i])));
    run(cells, |_| 1, store, limits, one, || false)
}

fn worlds(n: u64) -> Vec<(String, WorldAddr)> {
    (0..n)
        .map(|w| ("s:stairs".to_owned(), WorldAddr::new(1, w, 0)))
        .collect()
}

fn plan(designs: usize, n: u64) -> Vec<Cell> {
    let designs: Vec<_> = (0..designs)
        .map(|d| Cell {
            design: format!("d:{d}"),
            ..cell()
        })
        .collect();
    cross(&designs, &worlds(n))
}

#[test]
fn everything_that_changes_a_run_changes_the_id() {
    let base = cell();
    let push = Edit {
        at_tick: 200,
        field: "push_x_ns".into(),
        value: 1.5,
    };
    let text = |v: &str| v.to_owned();
    let mut half = base.clone();
    half.step = (1, 2_000);
    assert!(
        id(&base) != id(&half),
        "RC2-11 a profile at its step and at half of it shares an id"
    );
    let changed = [
        base.clone(),
        half,
        Cell {
            design: text("d:b"),
            ..base.clone()
        },
        Cell {
            world: text("s:b"),
            ..base.clone()
        },
        Cell {
            controller: text("auto:1"),
            ..base.clone()
        },
        Cell {
            mission: text("task:1"),
            ..base.clone()
        },
        Cell {
            sensing: text("card"),
            ..base.clone()
        },
        Cell {
            battery: text("half"),
            ..base.clone()
        },
        Cell {
            motors: text("motors:1"),
            ..base.clone()
        },
        Cell {
            winding: text("hot"),
            ..base.clone()
        },
        Cell {
            start: text("cell:1/200"),
            ..base.clone()
        },
        Cell {
            address: WorldAddr::new(8, 3, 0),
            ..base.clone()
        },
        Cell {
            address: WorldAddr::new(7, 4, 0),
            ..base.clone()
        },
        Cell {
            address: WorldAddr::new(7, 3, 1),
            ..base.clone()
        },
        Cell {
            ticks: 5_001,
            ..base.clone()
        },
        Cell {
            profile: hash_blob(b"other"),
            ..base.clone()
        },
        Cell {
            engine: text("e2"),
            ..base.clone()
        },
        Cell {
            runner: base.runner + 1,
            ..base.clone()
        },
        base.clone().with_edits([push.clone()]),
        base.clone().with_edits([Edit {
            at_tick: 201,
            ..push.clone()
        }]),
        base.clone().with_edits([Edit { value: 1.6, ..push }]),
    ];
    let mut ids: Vec<_> = changed.iter().map(id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), changed.len());
    for cell in &changed {
        let bytes = cell.canonical_bytes().unwrap();
        let read = Cell::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!((&read, id(&read)), (cell, id(cell)));
        assert_eq!(id(cell).to_string().parse(), Ok(id(cell)));
    }
}

/// What nobody asked for stands in the address too, so that another default gives another id.
#[test]
fn defaults_are_written_out() {
    let bytes = cell().canonical_bytes().unwrap();
    let text = String::from_utf8(bytes.as_bytes().to_vec()).unwrap();
    for default in [
        r#""controller":"none""#,
        r#""mission":"none""#,
        r#""sensing":"ideal""#,
        r#""motors":"ideal""#,
        r#""battery":"none""#,
        r#""winding":"none""#,
        r#""start":"none""#,
        r#""edits":[]"#,
        r#""step":"1/1000""#,
    ] {
        assert!(text.contains(default), "{default} is missing in {text}");
    }
}

#[test]
fn every_draw_from_a_scene_is_a_cell() {
    let mut ids: Vec<_> = plan(1, 64).iter().map(id).collect();
    ids.sort();
    ids.dedup();
    assert!(
        ids.len() == 64,
        "RC2-11 64 draws from one scene do not have 64 ids"
    );
}

#[test]
fn two_missions_make_two_cells_of_one_run() {
    let with = |mission: &str| Cell {
        mission: mission.into(),
        ..cell()
    };
    assert!(
        id(&with("task:walk")) != id(&with("task:climb")),
        "RC2-11 two missions share an id"
    );
}

#[test]
fn an_episode_has_one_spelling() {
    let address = WorldAddr::new(7, 3, 0);
    let profile = hash_blob(b"profile");
    let same = Cell::new("d:a", "s:a", address, (5_000, (2, 2_000)), profile, "e1");
    assert_eq!(id(&same), id(&cell()));
    let edit = |at_tick, field: &str| Edit {
        at_tick,
        field: field.into(),
        value: 1.,
    };
    let there = cell().with_edits([edit(5, "a"), edit(2, "b"), edit(2, "a")]);
    let back = cell().with_edits([edit(2, "a"), edit(2, "b"), edit(5, "a")]);
    assert_eq!(id(&there), id(&back));

    let field = |cell: Cell| cell.id().expect_err("no address").field;
    let mut unsorted = there;
    unsorted.edits.reverse();
    assert_eq!(field(unsorted), "edits/1");
    assert_eq!(
        field(cell().with_edits([edit(1, "a"), edit(1, "a")])),
        "edits/1"
    );
    let endless = Edit {
        value: f64::NAN,
        ..edit(1, "a")
    };
    assert_eq!(field(cell().with_edits([endless])), "edits/0");
    assert_eq!(
        field(Cell {
            step: (2, 2_000),
            ..cell()
        }),
        "step"
    );
    assert_eq!(
        field(Cell {
            step: (0, 1),
            ..cell()
        }),
        "step"
    );
    assert_eq!(field(Cell { ticks: 0, ..cell() }), "ticks");
    assert_eq!(
        field(Cell {
            mission: String::new(),
            ..cell()
        }),
        "mission"
    );
    assert_eq!(
        field(Cell {
            design: "d: a".into(),
            ..cell()
        }),
        "design"
    );
    assert!("cell:12".parse::<CellId>().is_err());
}

#[test]
fn a_record_comes_back_as_it_was() {
    for status in Status::ALL {
        let mut one = record(status, "end");
        let digest = one.digest().unwrap();
        let bytes = one.canonical_bytes().unwrap();
        assert_eq!(Record::from_bytes(bytes.as_bytes()), Ok(one.clone()));
        one.trace_digest = Some("trace".into());
        let bytes = one.canonical_bytes().unwrap();
        assert_eq!(Record::from_bytes(bytes.as_bytes()), Ok(one.clone()));
        assert_ne!(one.digest(), Ok(digest));
    }
    let mut bad = record(Status::Completed, "end");
    bad.measures.insert("peak_n".into(), f64::INFINITY);
    let error: CellError = bad.digest().unwrap_err();
    assert_eq!(error.field, "record");
}

#[test]
fn every_status_is_in_the_denominator() {
    let mut records: Vec<_> = Status::ALL.map(|s| Some(record(s, "end"))).to_vec();
    records.push(Some(record(Status::Completed, "end")));
    records.push(None);
    let counts: Counts = records.iter().map(Option::as_ref).collect();
    assert_eq!(counts.of(Status::Completed), 2);
    assert_eq!(counts.of(Status::Quarantined), 1);
    assert_eq!(counts.not_run, 1);
    assert!(
        counts.ran() == 6,
        "RC2-11 a quarantined cell is missing in the denominator"
    );
    assert_eq!(counts.success(), Some(2. / 6.));
    assert_eq!(Counts::default().success(), None);
}

fn mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Requests that compare equal designs must not name one of them as better, at more than the stated level. The leader is
/// the best of all of them, and with a level that forgets this one request in eight would.
#[test]
#[allow(clippy::print_stdout)] // The measured share, for the reader of the log.
fn equal_designs_rarely_have_a_better_leader() {
    const REQUESTS: u32 = 500;
    let mut state = 11;
    let mut wrong = 0;
    for _ in 0..REQUESTS {
        let designs: Vec<Vec<_>> = (0..100)
            .map(|_| {
                let words = [(); 4].map(|()| mix(&mut state));
                let bit = |w: u64| move |i: u32| Some(w >> i & 1 == 1);
                words.iter().flat_map(|&w| (0..64).map(bit(w))).collect()
            })
            .collect();
        let ranking = rank(&designs, 0.05).unwrap();
        let better = |d: &frob_arena::cells::Duel| d.answer == Answer::LeaderBetter;
        wrong += u32::from(ranking.duels.iter().any(better));
    }
    let share = f64::from(wrong) / f64::from(REQUESTS);
    let most = 0.05 + 3. * (0.05 * 0.95 / f64::from(REQUESTS)).sqrt();
    println!("a better leader in {share} of the requests, at most {most} allowed");
    assert!(
        share <= most,
        "RC2-11 equal designs have a better leader too often"
    );
}

#[test]
fn a_better_design_wins_over_the_worlds_that_all_have_run() {
    let good = vec![Some(true); 64];
    let mut fair: Vec<_> = (0..64).map(|w| Some(w % 2 == 0)).collect();
    let none = vec![Some(false); 64];
    let ranking = rank(&[none.clone(), fair.clone(), good.clone()], 0.05).unwrap();
    assert_eq!(ranking.order, [2, 1, 0]);
    assert_eq!(ranking.successes, [0, 32, 64]);
    assert!(ranking.leader_better_than_all());
    assert!((ranking.level - 0.05 / 3.).abs() < 1e-15);
    assert_eq!(
        (ranking.duels[0].leader_only, ranking.duels[0].other_only),
        (32, 0)
    );

    // Nothing behind the first gap counts, whatever has been run there.
    fair[4] = None;
    let ranking = rank(&[none, fair, good.clone()], 0.05).unwrap();
    assert_eq!((ranking.worlds, ranking.leader()), (4, 2));
    assert!(!ranking.leader_better_than_all());
    assert_eq!(ranking.duels[0].answer, Answer::Inconclusive);

    assert_eq!(rank(std::slice::from_ref(&good), 0.05), None);
    assert_eq!(rank(&[good, vec![Some(true)]], 0.05), None);
}

/// However often it is stopped, by however many workers and in whatever order it is run, a plan leaves the same store, and
/// a cell in it runs once.
#[test]
fn a_plan_leaves_the_same_store_however_it_is_run() {
    let cells = plan(3, 40);
    let mut whole = Memory::default();
    let progress = run_all(&cells, &mut whole, &ALL).unwrap();
    assert_eq!((progress.found, progress.ran), (0, 120));
    assert!(progress.complete());
    for (cell, record) in cells.iter().zip(&progress.records) {
        assert_eq!(record.as_ref(), Some(&episode(cell)));
    }

    // The same plan again runs nothing.
    let again = run_all(&cells, &mut whole, &ALL).unwrap();
    assert_eq!((again.found, again.ran), (120, 0));
    assert_eq!(again.records, progress.records);

    for workers in [1, 4, 8] {
        let mut shuffled = cells.clone();
        let mut state = workers as u64;
        shuffled.sort_by_cached_key(|_| mix(&mut state));
        let mut other = Memory::default();
        run_all(&shuffled, &mut other, &Limits { workers, ..ALL }).unwrap();
        assert_eq!(other.records, whole.records);
    }

    // Stopped three times. The cells in flight then have no record, and only they start twice.
    let starts: Vec<_> = cells.iter().map(|_| AtomicUsize::new(0)).collect();
    let mut resumed = Memory::default();
    for stop_after in [25, 60, 90, usize::MAX] {
        let ended = AtomicUsize::new(resumed.records.len());
        let stopped = || ended.load(Ordering::Relaxed) >= stop_after;
        let one = |i: usize, stop: &(dyn Fn() -> bool + Sync)| {
            starts[i].fetch_add(1, Ordering::Relaxed);
            std::thread::yield_now();
            if stop() {
                return Ok::<_, String>(None);
            }
            ended.fetch_add(1, Ordering::Relaxed);
            Ok(Some(episode(&cells[i])))
        };
        let progress = run(&cells, |_| 1, &mut resumed, &ALL, one, stopped).unwrap();
        let known = progress.records.iter().flatten().count();
        assert_eq!(known, progress.found + progress.ran);
        assert_eq!(known, resumed.records.len());
        assert_eq!(progress.complete(), stop_after == usize::MAX);
    }
    assert_eq!(resumed.records, whole.records);
    let twice = starts
        .iter()
        .map(|n| n.load(Ordering::Relaxed) - 1)
        .sum::<usize>();
    assert!(twice <= 3 * ALL.workers, "{twice} cells started twice");
}

#[test]
fn a_cell_that_stands_twice_in_a_plan_runs_once() {
    let mut cells = plan(2, 3);
    cells.extend(plan(2, 4));
    let mut store = Memory::default();
    let progress = run_all(&cells, &mut store, &ALL).unwrap();
    assert_eq!((progress.ran, store.records.len()), (8, 8));
    assert_eq!(progress.records[..6], progress.records[6..12]);
    assert!(progress.complete());
    let places: Vec<_> = progress.distinct().collect();
    assert_eq!(places, [0, 1, 2, 3, 4, 5, 12, 13]);
    let again = run_all(&cells, &mut store, &ALL).unwrap();
    assert_eq!((again.found, again.ran), (8, 0));
}

/// A limit cuts off the end of a plan, never the partner of a pair, and the next request goes on there.
#[test]
fn a_limited_plan_runs_from_its_beginning() {
    let cells = plan(2, 10);
    let mut store = Memory::default();
    let some = Limits {
        cells: Some(6),
        ..ALL
    };
    let cost = |i| i as u64;
    let one = |i: usize, _: &(dyn Fn() -> bool + Sync)| Ok::<_, String>(Some(episode(&cells[i])));
    let progress = run(&cells, cost, &mut store, &some, one, || false).unwrap();
    let there: Vec<_> = progress.records.iter().map(Option::is_some).collect();
    assert_eq!(there, (0..20).map(|i| i < 6).collect::<Vec<_>>());
    let counts: Counts = progress.records.iter().map(Option::as_ref).collect();
    assert_eq!((counts.ran(), counts.not_run), (6, 14));

    let late = Limits {
        until: Some(std::time::Instant::now()),
        ..ALL
    };
    let progress = run(&cells, cost, &mut store, &late, one, || false).unwrap();
    assert_eq!((progress.found, progress.ran), (6, 0));
    let progress = run(&cells, cost, &mut store, &ALL, one, || false).unwrap();
    assert_eq!((progress.found, progress.ran), (6, 14));
    assert!(progress.complete());
}

#[test]
fn a_second_result_for_a_cell_is_an_error_and_both_stay() {
    let cells = plan(1, 5);
    let mut store = Memory::default();
    // Another process stored this cell while ours was running it.
    let raced = id(&cells[2]);
    let other = record(Status::Completed, "another machine");
    store.records.insert(raced, vec![other.clone()]);
    struct Late(Memory);
    impl CellStore for Late {
        type Error = &'static str;
        fn record(&self, _: &CellId) -> Result<Option<Record>, Self::Error> {
            Ok(None)
        }
        fn contested(&self, _: &CellId) -> Result<bool, Self::Error> {
            Ok(false)
        }
        fn insert(&mut self, done: &[Done]) -> Result<Vec<usize>, Self::Error> {
            self.0.insert(done)
        }
    }
    let mut store = Late(store);
    let one = |i: usize, _: &(dyn Fn() -> bool + Sync)| Ok::<_, String>(Some(episode(&cells[i])));
    let one_worker = Limits { workers: 1, ..ALL };
    match run(&cells, |_| 1, &mut store, &one_worker, one, || false) {
        Err(Fault::TwoResults(id)) => assert_eq!(id, raced),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.0.records[&raced], [other, episode(&cells[2])]);
    // No later plan takes the first result as if nothing had happened.
    match run_all(&cells, &mut store.0, &ALL) {
        Err(Fault::TwoResults(id)) => assert_eq!(id, raced),
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_ended_before_a_fault_is_kept() {
    let cells = plan(1, 30);
    let mut store = Memory::default();
    let one = |i: usize, _: &(dyn Fn() -> bool + Sync)| {
        if i >= 20 {
            return Err(format!("no mesh for cell {i}"));
        }
        Ok(Some(episode(&cells[i])))
    };
    let one_worker = Limits { workers: 1, ..ALL };
    match run(&cells, |_| 1, &mut store, &one_worker, one, || false) {
        Err(Fault::Run(20, why)) => assert_eq!(why, "no mesh for cell 20"),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.records.len(), 20);

    store.broken = true;
    let two: Outcome = run_all(&plan(2, 30), &mut store, &ALL);
    assert!(matches!(two, Err(Fault::Store("disk full"))), "{two:?}");
    let nameless = Cell {
        design: String::new(),
        ..cell()
    };
    let none: Outcome = run_all(&[nameless], &mut store, &ALL);
    assert!(matches!(none, Err(Fault::Address(_))), "{none:?}");
}

/// Every repair that is tried on a failed cell meets the same small changes of start and friction.
#[test]
fn the_neighbours_belong_to_the_cell_under_study() {
    let failed = id(&cell());
    let first = neighbour(&failed, 0).unwrap();
    assert_eq!(first, neighbour(&failed, 0).unwrap());
    assert_ne!(first, neighbour(&failed, 1).unwrap());
    let other = Cell {
        design: "d:b".into(),
        ..cell()
    };
    assert_ne!(first, neighbour(&id(&other), 0).unwrap());
    // Two repairs: another design each, at the same address and with the same changes.
    let repaired = |design: &str| {
        Cell {
            design: design.into(),
            ..cell()
        }
        .with_edits(first.clone())
    };
    let (a, b) = (repaired("d:c"), repaired("d:e"));
    assert_ne!(id(&a), id(&b));
    assert_eq!((&a.edits, a.address), (&b.edits, b.address));

    let mut seen = [[f64::MAX, f64::MIN]; 4];
    for index in 0..200 {
        let edits = neighbour(&failed, index).unwrap();
        assert_eq!(
            cell().with_edits(edits.clone()).edits,
            edits,
            "not in order"
        );
        for (range, edit) in seen.iter_mut().zip(&edits) {
            *range = [range[0].min(edit.value), range[1].max(edit.value)];
        }
    }
    for (range, (middle, most)) in
        seen.iter()
            .zip([(1., 0.03), (0., 0.01), (0., 0.01), (0., 0.035)])
    {
        let [low, high] = range.map(|v| (v - middle) / most);
        assert!(
            (-1. ..-0.9).contains(&low) && (0.9..1.).contains(&high),
            "{low} to {high}"
        );
    }
}

#[test]
fn designs_meet_the_same_worlds_in_pairs() {
    let cells = plan(3, 4);
    assert_eq!(cells.len(), 12);
    for (i, cell) in cells.iter().enumerate() {
        assert_eq!(cell.design, format!("d:{}", i % 3));
        assert_eq!(cell.address, WorldAddr::new(1, i as u64 / 3, 0));
        assert_eq!(cell.world, "s:stairs");
    }
}
