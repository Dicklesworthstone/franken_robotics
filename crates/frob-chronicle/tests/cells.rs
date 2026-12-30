//! Cells in the ledger (RC2-11): written once, found again by another process, and killed at any moment.

use frob_arena::cells::{Cell, CellId, CellStore, Done, Fault, Limits, Record, Status, cross, run};
use frob_chronicle::{
    cells::{ChronicleCells, StoreError},
    m0,
};
use frob_core::{fork::WorldAddr, id::hash_blob};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

fn folder(name: &str) -> PathBuf {
    let trace = m0::new_trace(m0::unix_ms()).unwrap();
    let folder = std::env::temp_dir().join(format!("frob-cells-{name}-{trace}"));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn plan(n: u64) -> Vec<Cell> {
    let profile = hash_blob(b"profile");
    let design = |name: &str| {
        let address = WorldAddr::new(1, 0, 0);
        Cell::new(name, "s:a", address, (100, (1, 1_000)), profile, "engine")
    };
    let worlds: Vec<_> = (0..n)
        .map(|w| ("s:a".to_owned(), WorldAddr::new(1, w, 0)))
        .collect();
    cross(&[design("d:a"), design("d:b")], &worlds)
}

fn id(cell: &Cell) -> CellId {
    cell.id().unwrap()
}

fn episode(cell: &Cell) -> Record {
    let digest = hash_blob(id(cell).to_string().as_bytes()).to_hex();
    Record {
        status: Status::Completed,
        failure: None,
        ticks: 100,
        measures: BTreeMap::from([("gone_m".into(), f64::from(digest.as_bytes()[0]) / 7.)]),
        margins: Vec::new(),
        start_digest: "start".into(),
        final_digest: digest,
        trace_digest: None,
    }
}

const FOUR: Limits = Limits {
    workers: 4,
    cells: None,
    until: None,
};

fn run_all(cells: &[Cell], path: &Path, pause: Duration) -> (usize, usize) {
    let mut store = ChronicleCells::open(path).unwrap();
    let one = |i: usize, _: &(dyn Fn() -> bool + Sync)| {
        std::thread::sleep(pause);
        Ok::<_, String>(Some(episode(&cells[i])))
    };
    let progress = run(cells, |_| 1, &mut store, &FOUR, one, || false).unwrap();
    assert!(progress.complete());
    (progress.found, progress.ran)
}

fn stored(cells: &[Cell], path: &Path) -> Vec<Vec<Record>> {
    let store = ChronicleCells::open_existing(path).unwrap();
    let all = |cell| store.results(&id(cell)).unwrap();
    cells.iter().map(all).collect()
}

#[test]
fn a_cell_is_written_once_and_read_back_whole() {
    let path = folder("once").join("ledger.db");
    assert!(matches!(
        ChronicleCells::open_existing(&path),
        Err(StoreError::Ledger(_))
    ));
    let cells = plan(5);
    assert_eq!(run_all(&cells, &path, Duration::ZERO), (0, 10));
    let before = m0::open_existing(&path)
        .unwrap()
        .latest_commit_seq()
        .unwrap();
    assert_eq!(run_all(&cells, &path, Duration::ZERO), (10, 0));
    let after = m0::open_existing(&path)
        .unwrap()
        .latest_commit_seq()
        .unwrap();
    assert_eq!(before, after, "a plan with nothing to do wrote something");

    let store = ChronicleCells::open_existing(&path).unwrap();
    for cell in &cells {
        assert_eq!(store.cell(&id(cell)).unwrap().as_ref(), Some(cell));
        assert_eq!(store.results(&id(cell)).unwrap(), [episode(cell)]);
    }
    let unknown = id(&plan(6)[11]);
    assert_eq!(store.cell(&unknown).unwrap(), None);
    assert_eq!(store.record(&unknown).unwrap(), None);
}

#[test]
fn a_second_result_is_kept_beside_the_first() {
    let path = folder("two").join("ledger.db");
    let cell = plan(1).remove(0);
    let first = episode(&cell);
    let second = Record {
        final_digest: "another".into(),
        ..first.clone()
    };
    let done = |record: &Record| Done {
        id: id(&cell),
        cell: cell.clone(),
        record: record.clone(),
    };
    let mut store = ChronicleCells::open(&path).unwrap();
    assert_eq!(store.insert(&[done(&first)]), Ok(vec![]));
    assert_eq!(store.insert(&[done(&first)]), Ok(vec![]));
    assert_eq!(store.insert(&[done(&second)]), Ok(vec![0]));
    assert_eq!(store.insert(&[done(&second)]), Ok(vec![0]));
    drop(store);
    let store = ChronicleCells::open_existing(&path).unwrap();
    assert_eq!(store.record(&id(&cell)).unwrap(), Some(first.clone()));
    assert_eq!(store.results(&id(&cell)).unwrap(), [first, second]);

    // A plan that looks the cell up is told. One that looked before the second result came meets it when it stores.
    assert!(store.contested(&id(&cell)).unwrap());
    struct Blind(ChronicleCells);
    impl CellStore for Blind {
        type Error = StoreError;
        fn record(&self, _: &CellId) -> Result<Option<Record>, StoreError> {
            Ok(None)
        }
        fn contested(&self, _: &CellId) -> Result<bool, StoreError> {
            Ok(false)
        }
        fn insert(&mut self, done: &[Done]) -> Result<Vec<usize>, StoreError> {
            self.0.insert(done)
        }
    }
    let mut store = Blind(store);
    let third = |_: usize, _: &(dyn Fn() -> bool + Sync)| {
        Ok::<_, String>(Some(Record {
            final_digest: "a third".into(),
            ..episode(&cell)
        }))
    };
    let cells = [cell.clone()];
    match run(&cells, |_| 1, &mut store, &FOUR, third, || false) {
        Err(Fault::TwoResults(which)) => assert_eq!(which, id(&cell)),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.0.results(&id(&cell)).unwrap().len(), 3);
}

#[test]
fn an_input_has_one_content() {
    let path = folder("inputs").join("ledger.db");
    let mut store = ChronicleCells::open(&path).unwrap();
    store
        .keep(|inputs| {
            inputs.put("s:a", b"a world")?;
            inputs.put("s:b", b"another")
        })
        .unwrap();
    store.keep(|inputs| inputs.put("s:a", b"a world")).unwrap();
    // The whole transaction goes with the input that does not fit.
    let failed = store.keep(|inputs| {
        inputs.put("s:c", b"a third")?;
        inputs.put("s:a", b"edited")
    });
    assert!(matches!(failed, Err(StoreError::Input(why)) if why.contains("s:a")));
    assert_eq!(
        store.input("s:a").unwrap().as_deref(),
        Some(&b"a world"[..])
    );
    assert_eq!(store.input("s:c").unwrap(), None);
}

const LEDGER: &str = "FROB_TEST_CELLS_LEDGER";
const CELLS: u64 = 60;

/// Not a test of its own: the program that the next test kills.
#[test]
#[ignore = "started by a_killed_plan_goes_on_where_it_was"]
fn a_plan_that_gets_killed() {
    if let Ok(path) = std::env::var(LEDGER) {
        run_all(&plan(CELLS), Path::new(&path), Duration::from_millis(5));
    }
}

/// Killed at three moments and finished, a plan leaves the records of an uninterrupted run, each cell once.
#[test]
#[allow(clippy::print_stdout)] // How far the plan had come, for the reader of the log.
fn a_killed_plan_goes_on_where_it_was() {
    let folder = folder("killed");
    let (whole, killed) = (folder.join("whole.db"), folder.join("killed.db"));
    let cells = plan(CELLS);
    run_all(&cells, &whole, Duration::ZERO);

    // A ledger that is being made cannot be read yet.
    let known = |path: &Path| {
        let store = ChronicleCells::open_existing(path).ok()?;
        let one = |cell| store.record(&id(cell)).is_ok_and(|r| r.is_some());
        Some(cells.iter().filter(|cell| one(cell)).count())
    };
    let mut before = 0;
    for _ in 0..3 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "a_plan_that_gets_killed"])
            .env(LEDGER, &killed)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        while known(&killed).unwrap_or(0) <= before
            && child.try_wait().unwrap().is_none()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(2));
        }
        // SIGKILL: no destructor runs and nothing is flushed. It may have ended by itself on a slow machine.
        let _ = child.kill();
        child.wait().unwrap();
        let now = stored(&cells, &killed);
        assert!(now.iter().all(|all| all.len() <= 1));
        let left = now.iter().filter(|all| !all.is_empty()).count();
        assert!(left >= before, "of {before} stored cells {left} are left");
        before = left;
    }
    println!(
        "{before} of {} cells were stored when the last kill came",
        cells.len()
    );
    let (found, ran) = run_all(&cells, &killed, Duration::ZERO);
    assert_eq!((found, found + ran), (before, cells.len()));
    assert_eq!(stored(&cells, &killed), stored(&cells, &whole));
}
