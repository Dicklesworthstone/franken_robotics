//! Native, offline exercises of the real supervisor and the persistent meter.
use super::*;
use frob_core::envelope::{class_in_force, utc};
use frob_core::envelope_escrow::EnvelopeClass;
use frob_core::refusal::RefusalCode;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

thread_local! {
    pub(super) static SPAWNS: Cell<usize> = const { Cell::new(0) };
}
const GATE: &str = "gate:GATE-SPARK-21";

fn meter() -> Meter {
    meter_at(now_us()).expect("create isolated launcher test directory")
}

fn meter_at(started_us: u64) -> io::Result<Meter> {
    // Concurrent tests can begin on the same clock tick. Never share a
    // ledger, even if a retained test directory predates this process.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    loop {
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("frob-launch-test-{pid}-{started_us}-{seq}"));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(Meter::at(dir.join("ledger.db"))),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

#[test]
fn equal_clock_ticks_use_distinct_launch_meters() -> io::Result<()> {
    let tick = now_us();
    let a = meter_at(tick)?;
    let b = meter_at(tick)?;
    assert_ne!(a.path(), b.path());
    let t = request(&a, demand(60), &Command::new("true")).unwrap();
    assert!(a.owns(t.permit()).unwrap());
    assert!(!b.owns(t.permit()).unwrap());
    a.append(&settle(
        t,
        Usage {
            outcome: Outcome::Cancelled,
            wall_us: 1,
            core_us: 0,
            peak_memory_bytes: 0,
        },
    ))
    .unwrap();
    assert_eq!(a.total(GATE).unwrap().rows, 1);
    assert_eq!(b.total(GATE).unwrap().rows, 0);
    Ok(())
}

fn demand(wall: u64) -> Demand {
    Demand {
        scope: GATE.into(),
        machine: frob_verbs::envelope_meter::machine(),
        memory_bytes: GIB,
        cores: 2,
        devices: vec![0],
        wall_s_upper: wall,
    }
}

fn request(m: &Meter, d: Demand, cmd: &Command) -> Result<Admitted, Error> {
    m.launch(d, &command_id(cmd), &ComputeRegistries::new(None), None)
}

fn launch(m: &Meter, seconds: u64, cmd: Command) -> (i32, Tree) {
    let token = request(m, demand(seconds), &cmd).unwrap();
    let id = token.permit().id.clone();
    let result = run_admitted(token, cmd, RunLimits { meter: m.clone() });
    assert!(result.diagnostic.is_none(), "{:?}", result.diagnostic);
    let row = result.row.unwrap();
    assert!(row.same_value(&Meter::at(m.path()).row(&id).unwrap().unwrap()));
    assert_eq!(row.get("scope").and_then(Tree::as_str), Some(GATE));
    assert_eq!(row.get("token").and_then(Tree::as_str), Some(id.as_str()));
    let started = row.get("started").unwrap().as_str().unwrap();
    let finished = row.get("finished").unwrap().as_str().unwrap();
    assert!(started.ends_with('Z') && started < finished);
    (result.exit_code, row)
}

fn amount(row: &Tree, key: &str) -> u64 {
    u64::try_from(row.get(key).unwrap().as_int53().unwrap()).unwrap()
}

#[test]
fn launch_measures_occupancy() {
    let m = meter();
    let before = SPAWNS.with(Cell::get);
    let mut cmd = Command::new("sleep");
    cmd.arg("2");
    let outer_start = Instant::now();
    let token = request(&m, demand(60), &cmd).unwrap();
    let mut permit = token.permit().clone();
    let result = run_admitted(token, cmd, RunLimits { meter: m.clone() });
    let outer_us = u64::try_from(outer_start.elapsed().as_micros()).unwrap_or(u64::MAX);
    let row = result.row.unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(row.get("outcome").and_then(Tree::as_str), Some("completed"));
    let wall = amount(&row, "wall_us");
    let upper_us = outer_us.saturating_add(250_000).min(15_000_000);
    assert!(
        (2_000_000..=upper_us).contains(&wall),
        "wall_us={wall} outside [2_000_000, {upper_us}] (outer_us={outer_us})"
    );
    assert_eq!(amount(&row, "device_us"), wall);
    assert_eq!(m.total(GATE).unwrap().device_us, wall);
    assert!(amount(&row, "peak_memory_bytes") > 0);
    assert_eq!(SPAWNS.with(Cell::get), before + 1);
    // E0 permits one real device. Check the multi-device accounting rule
    // against the same measured duration without allocating more devices.
    permit.demand.devices = vec![0, 1, 2];
    let three = frob_core::envelope::Settlement {
        permit,
        usage: Usage {
            wall_us: wall,
            core_us: amount(&row, "core_us"),
            peak_memory_bytes: amount(&row, "peak_memory_bytes"),
            outcome: Outcome::Completed,
        },
    };
    assert_eq!(three.device_us(), wall * 3);
    assert!(
        (6_000_000..=upper_us.saturating_mul(3)).contains(&three.device_us()),
        "three.device_us()={} outside [6_000_000, {}]",
        three.device_us(),
        upper_us.saturating_mul(3)
    );
}

#[test]
fn launch_refused_starts_nothing() {
    let m = meter();
    let sentinel = m.path().with_file_name("forbidden");
    let mut cmd = Command::new("touch");
    cmd.arg(&sentinel);
    let before = SPAWNS.with(Cell::get);
    for (pointer, d) in [
        (
            "devices",
            Demand {
                devices: vec![0, 1],
                ..demand(60)
            },
        ),
        ("wall", demand(4200)),
        (
            "memory",
            Demand {
                memory_bytes: 20 * GIB,
                ..demand(60)
            },
        ),
        (
            "cores",
            Demand {
                cores: 24,
                ..demand(60)
            },
        ),
    ] {
        let Error::Refused(r) = request(&m, d, &cmd).unwrap_err() else {
            unreachable!("expected a registered refusal")
        };
        assert_eq!(r.code, RefusalCode::FrobRef761);
        assert_eq!(r.pointer, pointer);
        assert!(r.observed.contains("needed=E1"));
        assert_eq!(r.repairs.len(), 4);
    }
    assert_eq!(before, SPAWNS.with(Cell::get));
    assert!(!sentinel.exists());
    assert_eq!(m.total(GATE).unwrap().rows, 0);
}

#[test]
fn launch_kills_group_on_timeout() {
    let m = meter();
    let pid_path = m.path().with_file_name("background");
    let mut cmd = Command::new("sh");
    cmd.args(["-c", r#"sleep 60 & printf '%s\n' "$!" > "$1"; wait"#, "arm"])
        .arg(&pid_path);
    let start = Instant::now();
    let (code, row) = launch(&m, 5, cmd);
    let outer = start.elapsed();
    let outer_us = u64::try_from(outer.as_micros()).unwrap_or(u64::MAX);
    assert!(
        outer >= Duration::from_millis(4_900) && outer < Duration::from_secs(30),
        "timeout must end near the 5 s limit and well before the 60 s sleep ({outer:?})"
    );
    assert_eq!(code, 124);
    assert_eq!(row.get("outcome").and_then(Tree::as_str), Some("timed-out"));
    let measured_us = amount(&row, "device_us");
    assert!(
        measured_us > 0 && measured_us <= outer_us.saturating_add(250_000),
        "measured device_us {measured_us} must stay positive and within outer wall time {outer_us}"
    );
    let pid = std::fs::read_to_string(pid_path).unwrap();
    let pid = pid.trim().parse::<u32>().unwrap();
    let ps = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8(ps.stdout).unwrap();
    // In a container a killed orphan can await collection by PID 1.
    assert!(
        state.trim().is_empty() || state.trim().starts_with('Z'),
        "{pid}: {state}"
    );
}

#[test]
fn timeout_publishes_nothing() {
    let m = meter();
    let target = m.path().with_file_name("result");
    let mut cmd = Command::new("sh");
    cmd.args(["-c", r#"sleep 60 && echo complete > "$1""#, "arm"])
        .arg(&target);
    let (code, row) = launch(&m, 5, cmd);
    assert_eq!(code, 124);
    assert!(!target.exists());
    assert_eq!(m.total(GATE).unwrap().device_us, amount(&row, "wall_us"));
}

#[test]
fn launch_declares_devices_for_children_and_meters_failure() {
    let m = meter();
    let file = m.path().with_file_name("visible");
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        r#"printf "%s %s" "$CUDA_VISIBLE_DEVICES" "$FROB_ENVELOPE_TOKEN" > "$1"; exit 7"#,
        "arm",
    ])
    .arg(&file);
    let (code, row) = launch(&m, 60, cmd);
    assert_eq!(code, 7);
    assert_eq!(row.get("outcome").and_then(Tree::as_str), Some("failed"));
    let id = row.get("token").and_then(Tree::as_str).unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), format!("0 {id}"));
    assert_eq!(m.total(GATE).unwrap().rows, 1);
}

#[test]
fn launch_does_not_substitute_commands_or_disclose_arguments() {
    let m = meter();
    let mut a = Command::new("true");
    a.args(["one two", "private"]);
    let mut b = Command::new("true");
    b.args(["one", "two private"]);
    assert_ne!(command_id(&a), command_id(&b));
    let token = request(&m, demand(60), &a).unwrap();
    let result = run_admitted(token, b, RunLimits { meter: m.clone() });
    assert_eq!(result.exit_code, 125);
    assert!(result.diagnostic.is_some());
    let row = result.row.unwrap();
    assert_eq!(row.get("outcome").and_then(Tree::as_str), Some("failed"));
    assert!(!row.to_canonical().unwrap().as_str().contains("private"));
    assert_eq!(m.total(GATE).unwrap().rows, 1);
}

#[test]
fn launch_accepts_only_the_registered_cpu_arms_and_seeds() {
    let before = SPAWNS.with(Cell::get);
    fn command(arm: &str, seed: &str) -> Command {
        let mut cmd = Command::new("uv");
        cmd.args([
            "run",
            "--offline",
            "--isolated",
            "--no-project",
            "--no-build",
            "--python",
            "3.12",
            "--with",
            "numpy==2.2.6",
            "--with",
            "mujoco==3.2.7",
            "--",
            "python",
            "-I",
            "-B",
            "tools/pilots/cortex_equiv/pilot.py",
            "run",
            arm,
            seed,
        ]);
        cmd
    }
    let mut count = 0;
    for arm in [
        "raw",
        "augment",
        "equivariant",
        "oversized",
        "potency",
        "nulls",
        "other",
    ] {
        for seed in ["40217", "57139", "68351", "78433", "91463", "1"] {
            let mut cmd = command(arm, seed);
            let accepted = pilot::command_matches(&cmd);
            assert_eq!(
                accepted,
                match arm {
                    "potency" | "nulls" => seed == "40217",
                    "other" => false,
                    _ => seed != "1",
                }
            );
            count += usize::from(accepted);
            if accepted {
                assert_eq!(
                    command_id(&cmd),
                    format!(
                        "uv run --offline --isolated --no-project --no-build --python 3.12 --with numpy==2.2.6 --with mujoco==3.2.7 -- python -I -B tools/pilots/cortex_equiv/pilot.py run {arm} {seed}"
                    )
                );
            }
            cmd.arg("extra");
            assert!(!pilot::command_matches(&cmd));
            assert!(command_id(&cmd).starts_with("command:"));
        }
    }
    assert_eq!(count, 22);
    let omitted = admit_command(
        demand(1200),
        &command("raw", "40217"),
        None,
        &ComputeRegistries::new(None),
    );
    assert!(matches!(omitted,Err(Error::Refused(r)) if r.pointer=="request"));
    let mut wrong = demand(1200);
    wrong.cores = 3;
    wrong.memory_bytes = 5 * GIB;
    wrong.scope = "gate:KILL-EQUIV".into();
    wrong.devices = vec![1];
    let refused = admit_command(
        wrong,
        &command("raw", "40217"),
        Some("R15"),
        &ComputeRegistries::new(None),
    );
    assert!(
        matches!(refused,Err(Error::Refused(r)) if r.code==RefusalCode::FrobRef761 && r.pointer=="request")
    );
    assert_eq!(SPAWNS.with(Cell::get), before);
}

#[test]
fn envelope_guard_and_admission_agree() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let file = root.join("fixtures/envelope-guard/compute_envelope.toml");
    let regs = ComputeRegistries::new(Some(&std::fs::read_to_string(&file).unwrap()));
    let today = utc(now_us());
    for (id, class, scope, expected) in [
        ("test-gate", "E1", GATE, true),
        ("test-campaign", "E2", "campaign:study", true),
        ("test-requested", "E1", "gate:GATE-SPARK-20", false),
        ("test-proposed", "E3", "pretrain:test", false),
        ("test-expired", "E1", "gate:expired", false),
    ] {
        let active = class_in_force(scope, regs.decision(), &today[..10]);
        let status=Command::new("sh").current_dir(&root)
            .env("FROB_REPO_ROOT",&root)
            .args(["-c",r#". ./scripts/lib/envelope.sh
frob_envelope_run --registry "$1" --class "$2" --approval "$3" --cores 1 --mem-gib 1 --wall-s 5 -- true"#,
                   "envelope_guard"]).arg(&file).args([class,id]).status().unwrap();
        assert_eq!(status.code(), Some(if expected { 0 } else { 4 }), "{id}");
        assert_eq!(active.row.map(|r| r.id.as_str()), expected.then_some(id));
        assert_eq!(active.class != EnvelopeClass::E0, status.success(), "{id}");
    }
}

#[test]
fn launch_expired_admission_settles_as_timed_out_without_spawning() {
    let m = meter();
    let sentinel = m.path().with_file_name("never-created");
    let mut cmd = Command::new("touch");
    cmd.arg(&sentinel);
    let token = request(&m, demand(1), &cmd).unwrap();
    std::thread::sleep(Duration::from_millis(1050));

    let before = SPAWNS.with(Cell::get);
    let result = run_admitted(token, cmd, RunLimits { meter: m.clone() });
    assert_eq!(SPAWNS.with(Cell::get), before);
    assert!(!sentinel.exists());
    assert_eq!(result.exit_code, 124);
    assert!(result.diagnostic.is_none(), "{:?}", result.diagnostic);
    let row = result.row.unwrap();
    assert_eq!(row.get("outcome").and_then(Tree::as_str), Some("timed-out"));
    assert_eq!(amount(&row, "core_us"), 0);
    assert_eq!(amount(&row, "peak_memory_bytes"), 0);
    let wall_us = amount(&row, "wall_us");
    assert!(wall_us >= 1_000_000, "wall_us={wall_us} < 1_000_000");
    assert_eq!(amount(&row, "device_us"), wall_us);
    assert_eq!(m.total(GATE).unwrap().rows, 1);
    assert_eq!(m.total(GATE).unwrap().device_us, wall_us);
}

#[test]
fn launch_expired_wrong_command_still_fails_with_125() {
    let m = meter();
    let mut admitted = Command::new("true");
    admitted.arg("admitted");
    let mut substituted = Command::new("true");
    substituted.arg("substituted");
    let token = request(&m, demand(1), &admitted).unwrap();
    std::thread::sleep(Duration::from_millis(1050));

    let before = SPAWNS.with(Cell::get);
    let result = run_admitted(token, substituted, RunLimits { meter: m.clone() });
    assert_eq!(SPAWNS.with(Cell::get), before);
    assert_eq!(result.exit_code, 125);
    assert!(result.diagnostic.is_some());
    let row = result.row.unwrap();
    assert_eq!(row.get("outcome").and_then(Tree::as_str), Some("failed"));
    assert_eq!(m.total(GATE).unwrap().rows, 1);
}

#[test]
fn launch_wrong_meter_refuses_with_125_without_spawning() {
    let a = meter();
    let b = meter();
    let cmd = Command::new("true");
    let token = request(&a, demand(60), &cmd).unwrap();
    let before = SPAWNS.with(Cell::get);
    let result = run_admitted(token, cmd, RunLimits { meter: b.clone() });
    assert_eq!(SPAWNS.with(Cell::get), before);
    assert_eq!(result.exit_code, 125);
    assert!(result.diagnostic.is_some());
    assert!(result.row.is_err());
    assert_eq!(b.total(GATE).unwrap().rows, 0);
}
