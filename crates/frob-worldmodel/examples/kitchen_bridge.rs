//! Headless NDJSON bridge binary driving `CommissaryFleetController` (`frob-lie` SE(3) + BADAS fusion).
//!
//! Speaks line-delimited JSON on stdin/stdout matching `tools/kitchen_demo/server.mjs`:
//! - `--site-metadata <path>` / `--scene3d <path>`
//! - `init`, `step`, `set_goal`, `toggle_hazard`, `select_focal`, `reset`, `quit`

use std::env;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_core::json::{Limits, Spanned, admit};
use frob_worldmodel::WorldModelError;
use frob_worldmodel::lie_control::{CommissaryFleetController, CommissaryMap, WmStepInput};

fn emit_line(out: &mut io::BufWriter<io::StdoutLock<'_>>, line: &str) {
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn emit_error(out: &mut io::BufWriter<io::StdoutLock<'_>>, cmd: &str, msg: &str) {
    let escaped = msg.replace('\\', "\\\\").replace('"', "\\\"");
    let _ = writeln!(
        out,
        "{{\"ok\":false,\"cmd\":\"{cmd}\",\"error\":\"{escaped}\"}}"
    );
    let _ = out.flush();
}

fn load_map_from_paths(meta_path: Option<PathBuf>, scene_path: Option<PathBuf>) -> CommissaryMap {
    match (meta_path, scene_path) {
        (Some(meta), Some(scene)) => CommissaryMap::from_files(&meta, &scene)
            .unwrap_or_else(|_| CommissaryMap::builtin_commissary()),
        _ => CommissaryMap::builtin_commissary(),
    }
}

fn f64_field(obj: &Spanned<'_>, key: &str) -> Option<f64> {
    obj.get(key)
        .and_then(|v| v.as_f64_lexeme().ok())
        .map(|(_, val)| val)
        .filter(|val| val.is_finite())
}

fn parse_wm_input(req: &Spanned<'_>) -> WmStepInput {
    let mut wm = WmStepInput::default();
    let Some(obj) = req.get("wm") else {
        return wm;
    };
    if let Some(risk) = f64_field(obj, "collision_risk") {
        wm.collision_risk = risk;
    }
    if let Some(steer) = f64_field(obj, "steering_rad") {
        wm.steering_rad = steer;
    }
    if let Some(accel) = f64_field(obj, "accel_mps2") {
        wm.accel_mps2 = accel;
    }
    if let Some(speed) = f64_field(obj, "speed_mps") {
        wm.speed_mps = speed;
    }
    if let Some(lat) = f64_field(obj, "latency_ms") {
        wm.latency_ms = lat;
    }
    if let Some(seq) = obj.get("frame_seq").and_then(|v| v.as_int53().ok())
        && seq >= 0
    {
        wm.frame_seq = u64::try_from(seq).unwrap_or(0);
    }
    if let Some(src) = obj.get("source").and_then(|v| v.as_str()) {
        src.clone_into(&mut wm.source);
    } else if let Some(src) = obj.get("model_source").and_then(|v| v.as_str()) {
        src.clone_into(&mut wm.source);
    }
    wm
}

fn parse_pos_m(val: &Spanned<'_>) -> Option<[f64; 3]> {
    let arr = val.as_array()?;
    if arr.len() != 2 && arr.len() != 3 {
        return None;
    }
    let x = arr[0].as_f64_lexeme().ok()?.1;
    let y = arr[1].as_f64_lexeme().ok()?.1;
    let z = if arr.len() == 3 {
        arr[2].as_f64_lexeme().ok()?.1
    } else {
        0.0
    };
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

fn step_line(
    fleet: &mut CommissaryFleetController,
    root: &Spanned<'_>,
) -> Result<String, WorldModelError> {
    let dt_s = f64_field(root, "dt_s").unwrap_or(1.0 / 30.0);
    if let Some(focal) = root.get("focal_robot").and_then(|v| v.as_str()) {
        let _ = fleet.set_focal_robot(focal);
    }
    fleet.step(dt_s, &parse_wm_input(root))?;
    Ok(fleet.to_json_line())
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let mut meta_path: Option<PathBuf> = None;
    let mut scene_path: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--site-metadata" => meta_path = args.next().map(PathBuf::from),
            "--scene3d" => scene_path = args.next().map(PathBuf::from),
            _ => {}
        }
    }

    let map = load_map_from_paths(meta_path, scene_path);
    let mut fleet = CommissaryFleetController::new(map);
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let init_line = format!(
        "{{\"ok\":true,\"cmd\":\"init\",\"scene_id\":\"{}\"}}",
        fleet.map.scene_id
    );
    emit_line(&mut out, &init_line);

    let stdin = io::stdin();
    for line_res in stdin.lock().lines() {
        let Ok(raw) = line_res else {
            break;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(admitted) = admit(trimmed.as_bytes(), &Limits::default()) else {
            emit_error(&mut out, "parse", "invalid JSON request");
            continue;
        };
        let root = admitted.root();
        let Some(cmd) = root.get("cmd").and_then(|v| v.as_str()) else {
            emit_error(&mut out, "parse", "missing `cmd` field");
            continue;
        };
        match cmd {
            "init" => {
                let mp = root
                    .get("site_metadata_path")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from);
                let sp = root
                    .get("scene3d_path")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from);
                if mp.is_some() && sp.is_some() {
                    fleet = CommissaryFleetController::new(load_map_from_paths(mp, sp));
                }
                let line = format!(
                    "{{\"ok\":true,\"cmd\":\"init\",\"scene_id\":\"{}\"}}",
                    fleet.map.scene_id
                );
                emit_line(&mut out, &line);
            }
            "step" => match step_line(&mut fleet, root) {
                Ok(line) => emit_line(&mut out, &line),
                Err(e) => emit_error(&mut out, "step", &e.to_string()),
            },
            "set_goal" => {
                let robot_id = root
                    .get("robot_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("ackermann-tug-01");
                if let Some(wp) = root.get("waypoint").and_then(|v| v.as_str()) {
                    match fleet.set_goal_waypoint(robot_id, wp) {
                        Ok(()) => emit_line(&mut out, &fleet.to_json_line()),
                        Err(e) => emit_error(&mut out, "set_goal", &e.to_string()),
                    }
                } else if let Some(pos) = root.get("pos_m").and_then(parse_pos_m) {
                    match fleet.set_goal_position(robot_id, pos) {
                        Ok(()) => emit_line(&mut out, &fleet.to_json_line()),
                        Err(e) => emit_error(&mut out, "set_goal", &e.to_string()),
                    }
                } else {
                    emit_error(&mut out, "set_goal", "missing `waypoint` or `pos_m`");
                }
            }
            "toggle_hazard" => {
                let hazard = root.get("hazard").and_then(|v| v.as_str()).unwrap_or("");
                let active = root
                    .get("active")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                match fleet.toggle_hazard(hazard, active) {
                    Ok(()) => emit_line(&mut out, &fleet.to_json_line()),
                    Err(e) => emit_error(&mut out, "toggle_hazard", &e.to_string()),
                }
            }
            "select_focal" => {
                let robot_id = root.get("robot_id").and_then(|v| v.as_str()).unwrap_or("");
                match fleet.set_focal_robot(robot_id) {
                    Ok(()) => emit_line(&mut out, &fleet.to_json_line()),
                    Err(e) => emit_error(&mut out, "select_focal", &e.to_string()),
                }
            }
            "reset" => {
                fleet.reset();
                emit_line(&mut out, &fleet.to_json_line());
            }
            "quit" => {
                emit_line(&mut out, "{\"ok\":true,\"cmd\":\"quit\"}");
                break;
            }
            other => emit_error(&mut out, other, "unknown command"),
        }
    }
    ExitCode::SUCCESS
}

#[test]
fn bridge_reports_mirrored_courier_feedforward() {
    let id = "omni-courier-01";
    let limits = Limits::default();
    for side in [-1.0, 1.0] {
        let lateral = |speed: f64| {
            let mut map = CommissaryMap::builtin_commissary();
            map.static_aabbs.clear();
            let mut fleet = CommissaryFleetController::new(map);
            // The courier starts facing world +Y, so body left is world -X.
            let goal = [5.75 - side * 0.25, 5.2 + 3.0_f64.sqrt() / 4.0, 0.0];
            fleet.set_goal_position(id, goal).expect("courier goal");
            let request = format!(
                r#"{{"cmd":"step","focal_robot":"{id}","wm":{{"source":"badas3-mps","speed_mps":{speed}}}}}"#
            );
            let parsed = admit(request.as_bytes(), &limits).expect("step request");
            let line = step_line(&mut fleet, parsed.root()).expect("bridge step");
            let reply = admit(line.as_bytes(), &limits).expect("fleet state");
            let robot = reply
                .root()
                .get("robots")
                .and_then(|v| v.as_array())
                .expect("robots")
                .iter()
                .find(|r| r.get("id").and_then(|v| v.as_str()) == Some(id))
                .expect("courier");
            let v = robot
                .get("velocity")
                .and_then(|v| v.get("linear_mps"))
                .and_then(parse_pos_m)
                .expect("velocity");
            let pose = robot.get("pose_blender_m").expect("position");
            let x = f64_field(pose, "x").expect("x");
            let y = f64_field(pose, "y").expect("y");
            let shield = robot
                .get("wm_fusion")
                .and_then(|v| v.get("shield_active"))
                .and_then(|v| v.as_bool())
                .expect("shield");
            let saturated = v[0].abs() >= 1.0 || v[1].abs() >= 0.65;
            writeln!(
                io::stdout().lock(),
                "robot={id} yaw_deg=90 turn_deg={} reference_mps={speed} shield={shield} saturated={saturated} body_mps={v:?} x_m={x} y_m={y}",
                side * 30.0
            )
            .expect("bridge test log");
            assert!(
                !shield && !saturated,
                "side={side} reference={speed} shield={shield} body={v:?}"
            );
            assert!(
                side * (5.75 - x) > 0.0 && y > 5.2,
                "side={side} x={x} y={y}"
            );
            v[1]
        };
        let delta = lateral(0.18) - lateral(0.10);
        // Two independently rounded four-decimal velocity readings.
        assert!(
            (delta - side * 0.01).abs() <= 0.000_101,
            "side={side} delta={delta}"
        );
    }
}
