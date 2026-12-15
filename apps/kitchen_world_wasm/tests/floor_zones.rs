//! Friction zones on the floor (`World::set_floor_zones`): a zone's friction is what a block slides on inside it,
//! whatever the block's own; without zones nothing changes, bit for bit; and a humanoid that walks over a wet patch slips
//! in it, as the slip readback (`World::set_slip_readback`, `Telemetry::stances`) records stance by stance.

use std::collections::BTreeMap;

use fs_contact::multiccd::ColliderShape;
use frob_kitchen_world::{Controller, FloorZone, Shape, Stance, World, box_inertia, step_controlled};

const G: f64 = 9.80665;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];
/// The kitchen's dry floor (`world_fleet.ts` `FLOOR_MU`).
const DRY: f64 = 0.78;
/// A stance that slipped farther than this counts as a slip [m]: about where slip-and-fall studies put the line between
/// a micro-slip and a slip the walker notices (usually credited to Leamon and Li 1990, taken here from later papers that
/// cite it).
const SLIP_M: f64 = 0.03;

/// A zone with the planar wet floor's straight edge: 0.35 m outside to 0.2 m inside.
fn zone(bounds: [f64; 4], mu: f64) -> FloorZone {
    FloorZone { bounds, mu, outer: 0.35, width: 0.55, smooth: false }
}

/// FNV-1a over the bits of every link pose and every contact, as `tests/control.rs` `golden` digests them.
fn digest(w: &mut World) -> u64 {
    let mut d: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |x: f64| {
        for b in x.to_bits().to_le_bytes() {
            d = (d ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for x in w.link_poses().expect("poses") {
        eat(x);
    }
    for c in w.contacts() {
        c.point.iter().chain(&c.normal).chain(&c.force).for_each(|&x| eat(x));
        eat(c.distance);
    }
    d
}

/// A pan of friction `pan_mu` (a 0.32 × 0.26 × 0.06 m box of 2 kg) at rest at `(x, y)` on a floor of friction [`DRY`].
fn pan(x: f64, y: f64, pan_mu: f64) -> World {
    let mut w = World::new(0.004, [0.0, 0.0, -G]);
    w.add_floor(0.0, DRY);
    let half = [0.16, 0.13, 0.03];
    w.add_prop("pan", 2.0, [0.0; 3], box_inertia(2.0, half), Shape::Prim(ColliderShape::Box { half_extents: half }),
        [x, y, 0.031], UP, pan_mu)
        .expect("pan");
    w
}

/// Launch the pan at 1 m/s in direction `angle` [deg]; how far it slid.
fn slide(w: &mut World, angle: f64) -> f64 {
    w.step(1.0).expect("settle");
    let (q0, _) = w.owner_state("pan").expect("state");
    let a = angle.to_radians();
    w.set_owner_velocity("pan", &[a.cos(), a.sin(), 0.0, 0.0, 0.0, 0.0]).expect("launch");
    w.step(2.0).expect("slide");
    let (q1, v) = w.owner_state("pan").expect("state");
    assert!(v[0].hypot(v[1]) < 1e-3, "still sliding");
    (q1[0] - q0[0]).hypot(q1[1] - q0[1])
}

/// Launched inside each zone of the friction sweep, along an axis and at 45°, a pan slides v²/(2μg) of the zone's
/// friction within 10 %, though its own friction is the dry floor's (the pair rule would hold it at 0.78); outside every
/// zone it slides on the dry floor's.
#[test]
fn a_block_slides_the_known_distance_on_each_zones_friction() {
    // Range, sink and dish in SHIFT_FLOOR_ZONES, then the G1 stress patch.
    let mus = [0.71, 0.28, 0.24, 0.14];
    let zones: Vec<FloorZone> = mus
        .iter()
        .enumerate()
        .map(|(k, &mu)| {
            let x = 4.0 * k as f64;
            zone([x - 1.5, -1.5, x + 1.5, 1.5], mu)
        })
        .collect();
    for angle in [0.0, 45.0] {
        for (k, mu) in mus.into_iter().chain([DRY]).enumerate() {
            let x = 4.0 * k as f64;
            let mut w = pan(x, 0.0, DRY);
            w.set_floor_zones(&zones).expect("zones");
            let (d, expect) = (slide(&mut w, angle), 1.0 / (2.0 * mu * G));
            println!("pan at x = {x} on friction {mu}, launched at {angle}°: slid {d:.4} m = {:.3} x v²/(2μg)", d / expect);
            assert!((d / expect - 1.0).abs() < 0.10, "slid {:.3} x the known answer on friction {mu}", d / expect);
        }
    }
}

/// Exercise the public force path. Setting velocity directly recompiles the
/// world and would hide a sleeping prop that never resumes floor contacts.
#[test]
fn a_push_wakes_a_settled_pan_on_the_wet_floor() {
    let mu = 0.24;
    let mut w = pan(0.0, 0.0, DRY);
    w.set_floor_zones(&[zone([-1.5, -1.5, 1.5, 1.5], mu)])
        .expect("dish zone");
    w.step(1.0).expect("settle");
    w.set_feedforward("pan", &[0.0; 6]).expect("zero command");
    w.step(0.1).expect("remain supported");
    let (rest, _) = w.owner_state("pan").expect("rest");
    assert!((rest[2] - 0.03).abs() < 1e-3);

    // Push for one substep. Measure the actual launch velocity after friction.
    w.set_feedforward("pan", &[500.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        .expect("push");
    w.step(0.004).expect("launch");
    w.set_feedforward("pan", &[0.0; 6]).expect("release");
    let (q0, v0) = w.owner_state("pan").expect("launch state");
    assert!(v0[0] > 0.9 && v0[0] <= 1.0);
    w.step(2.0).expect("slide");
    let (q, v) = w.owner_state("pan").expect("stopped");
    let expected = v0[0].powi(2) / (2.0 * mu * G);
    assert!(((q[0] - q0[0]) / expected - 1.0).abs() < 0.10);
    assert!(v[0].hypot(v[1]) < 1e-3);
    assert!((q[2] - 0.03).abs() < 1e-3);
}

#[test]
fn a_load_on_a_sleeping_pan_keeps_its_floor_support() {
    for link_load in [true, false] {
        let mut w = pan(0.0, 0.0, DRY);
        w.step(1.0).expect("settle");
        if link_load {
            w.set_link_load("pan", "pan", [0.0; 3], 1.0).expect("load");
        } else {
            w.set_feedforward("pan", &[0.0, 0.0, -G, 0.0, 0.0, 0.0])
                .expect("downward force");
        }
        // Beyond another sleep interval the floor must still carry all 3 kg.
        w.step(1.0).expect("loaded");
        let (q, v) = w.owner_state("pan").expect("loaded state");
        assert!((q[2] - 0.03).abs() < 1e-3);
        assert!(v[2].abs() < 1e-3);
        let normal: f64 = w.contacts().iter().map(|c| c.force[0]).sum();
        assert!((normal / (3.0 * G) - 1.0).abs() < 0.01, "{normal} N");
    }
}

/// The edge is the planar mechanics' (`frankensim_physics.ts` `surfaceFrictionAt`): straight from the dry value 0.35 m
/// outside the rectangle to the zone's 0.2 m inside it. Zones overlap at their lowest friction, and the patrol's spill is
/// a zone: the same rectangle and edge slide the pan to the same bits either way.
#[test]
fn zone_edges_overlaps_and_the_spill_are_one_rule() {
    let z = zone([8.6, 15.2, 11.2, 18.4], 0.24);
    for (x, want) in [(8.25, DRY), (8.6, DRY + (0.24 - DRY) * 0.35 / 0.55), (8.8, 0.24), (9.9, 0.24)] {
        assert!((z.mu_at(x, 16.8, DRY) - want).abs() < 1e-12, "friction at x = {x}: {} for {want}", z.mu_at(x, 16.8, DRY));
    }
    let at = |set: &dyn Fn(&mut World)| {
        let mut w = pan(0.4, 0.1, DRY);
        set(&mut w);
        let d = slide(&mut w, 20.0);
        (d, digest(&mut w))
    };
    let bounds = [-0.8, -1.5, 0.8, 1.5];
    let spill = at(&|w| w.set_floor_spill(bounds, 0.14).expect("spill"));
    let same = FloorZone { bounds, mu: 0.14, outer: 0.45, width: 0.70, smooth: true };
    let as_zone = at(&|w| w.set_floor_zones(&[same]).expect("zone"));
    let overlapped = at(&|w| w.set_floor_zones(&[FloorZone { mu: 0.5, ..same }, same]).expect("zones"));
    let dry = at(&|_| ());
    println!("spill {spill:x?}, as a zone {as_zone:x?}, under a drier zone {overlapped:x?}, no zone {dry:x?}");
    assert_eq!(spill, as_zone);
    assert_eq!(spill, overlapped);
    assert!(dry.0 < spill.0);
    let mut w = pan(0.0, 0.0, DRY);
    assert!(w.set_floor_zones(&[FloorZone { bounds: [1.0, 0.0, 0.0, 1.0], ..same }]).is_err(), "an empty rectangle");
    assert!(w.set_floor_zones(&[FloorZone { mu: f64::NAN, ..same }]).is_err(), "no friction");
    assert!(w.set_floor_zones(&[FloorZone { width: 0.0, ..same }]).is_err(), "an edge of no width");
}

/// The generated hull file: `{"mesh": [[x,y,z], ...], ...}`.
fn hulls(json: &str) -> BTreeMap<String, Vec<[f64; 3]>> {
    let mut out = BTreeMap::new();
    let mut rest = json.trim();
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let end = after.find('"').expect("name end");
        let name = after[..end].to_owned();
        let body = &after[end..];
        let open = body.find("[[").expect("points");
        let close = body.find("]]").expect("points end");
        let pts = body[open + 2..close]
            .split("],[")
            .map(|t| {
                let v: Vec<f64> = t.split(',').map(|x| x.trim().parse().expect("number")).collect();
                [v[0], v[1], v[2]]
            })
            .collect();
        out.insert(name, pts);
        rest = &body[close + 2..];
    }
    out
}

/// The G1 standing still at the origin, heading +x, on the kitchen's dry floor.
fn g1() -> (World, Controller) {
    let mut w = World::new(0.004, [0.0, 0.0, -G]);
    w.add_floor(0.0, DRY);
    let dir = format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let urdf = std::fs::read_to_string(format!("{dir}/g1.urdf")).expect("urdf");
    let hulls = hulls(&std::fs::read_to_string(format!("{dir}/g1.hulls.json")).expect("hulls"));
    w.add_robot_urdf("g1", &urdf, &hulls, [0.0, 0.0, 1.5], UP, DRY).expect("robot");
    w.place_on("g1", 0.0, 0.001).expect("place");
    let mut c = Controller::new(&mut w, "g1").expect("controller");
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
    (w, c)
}

/// Every stance so far, the present ones last.
fn stances(c: &Controller) -> Vec<Stance> {
    c.telemetry.stances.iter().chain(c.telemetry.stance_now.iter().flatten()).copied().collect()
}

/// With no zones, and with zones nobody reaches, the G1 walks the same bits; and reading the feet's floor contacts back
/// changes none of them.
#[test]
fn zones_off_and_the_slip_readback_leave_the_walk_bit_for_bit() {
    let walk = |set: &dyn Fn(&mut World)| {
        let (mut w, mut c) = g1();
        set(&mut w);
        c.set_base_command(0.3, 0.0, 0.2);
        step_controlled(&mut w, std::slice::from_mut(&mut c), 2.0).expect("walk");
        (digest(&mut w), stances(&c).len())
    };
    let plain = walk(&|_| ());
    let empty = walk(&|w| w.set_floor_zones(&[]).expect("zones"));
    let far = walk(&|w| w.set_floor_zones(&[zone([5.0, 5.0, 6.0, 6.0], 0.14)]).expect("zones"));
    let read = walk(&|w| w.set_slip_readback(true));
    println!("g1 walking 2 s: digest {:016x}; no zones {:016x}; a zone 5 m off {:016x}; slip readback {:016x} ({} stances)",
        plain.0, empty.0, far.0, read.0, read.1);
    assert_eq!((plain.0, 0), (empty.0, empty.1));
    assert_eq!(plain.0, far.0);
    assert_eq!(plain.0, read.0);
    assert_eq!(plain.1, 0);
    assert!(read.1 > 2, "{} stances read", read.1);
}

/// The G1 walks 2 m straight at 0.5 m/s across a patch 1.2 m long, of friction `mu`, or of the dry floor's: every stance
/// that began in the patch, the world after it, and whether the robot was still up.
fn crossing(mu: Option<f64>) -> (Vec<Stance>, bool, usize) {
    let (mut w, mut c) = g1();
    let patch = [0.6, -1.0, 1.8, 1.0];
    if let Some(mu) = mu {
        w.set_floor_zones(&[FloorZone { bounds: patch, mu, outer: 0.05, width: 0.1, smooth: false }]).expect("zones");
    }
    w.set_slip_readback(true);
    c.set_base_command(0.5, 0.0, 0.0);
    let mut up = true;
    for _ in 0..120 {
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.05).expect("walk");
        let (q, _) = w.owner_state("g1").expect("state");
        up &= q[2] > 0.5;
        if !up || q[0] > 2.4 {
            break;
        }
    }
    let inside = |s: &Stance| s.at[0] > patch[0] && s.at[0] < patch[2];
    (stances(&c).into_iter().filter(inside).collect(), up, c.telemetry.qp_failures)
}

/// The kitchen's grease patch (μ 0.14) makes the G1 slip: some stance in it moves more than [`SLIP_M`] from where it was
/// planted and uses all the friction there is. On the dry floor, the same walk's stances in the same place stay under it
/// with friction to spare. The controller does not know the floor's friction either way.
#[test]
fn the_g1_slips_crossing_a_wet_patch_and_not_on_the_dry_floor() {
    let mut worst = [(0.0f64, 0.0f64); 2];
    for (k, mu) in [None, Some(0.14)].into_iter().enumerate() {
        let (all, up, qp) = crossing(mu);
        let name = mu.map_or("dry floor 0.78".to_owned(), |m| format!("patch of {m}"));
        for s in &all {
            println!("g1 at 0.5 m/s, {name}: foot {} planted {:.2}-{:.2} s at ({:.2}, {:+.2}): slipped {:5.1} mm, slid {:5.1} mm in {:.2} s, \
                      friction use {:.2} of {:.2}", s.foot, s.from, s.to, s.at[0], s.at[1], s.slip_m * 1e3, s.floor.slide_m * 1e3,
                s.floor.slide_s, s.floor.peak_use, s.floor.mu_min);
            worst[k] = (worst[k].0.max(s.slip_m), worst[k].1.max(s.floor.peak_use));
        }
        println!("g1 at 0.5 m/s, {name}: {} stances, worst slip {:.1} mm, peak friction use {:.2}, up {up}, QP failures {qp}",
            all.len(), worst[k].0 * 1e3, worst[k].1);
        assert!(all.len() >= 3, "only {} stances in the patch", all.len());
        // A foot near an edge can straddle the transition. At least one
        // loaded stance must actually reach the requested friction.
        let target = mu.unwrap_or(DRY);
        assert!(all.iter().all(|s| {
            s.floor.loaded_s > 0.0 && (target - 1e-12..=DRY + 1e-12).contains(&s.floor.mu_min)
        }));
        let lowest = all.iter().map(|s| s.floor.mu_min).fold(DRY, f64::min);
        assert!((lowest - target).abs() < 1e-12, "{name}: lowest μ {lowest}");
        if mu.is_none() {
            assert!(up, "the G1 fell on the dry floor");
        }
    }
    let [dry, wet] = worst;
    assert!(dry.0 < SLIP_M && dry.1 < 1.0, "dry: slipped {:.1} mm using {:.2} of the friction", dry.0 * 1e3, dry.1);
    assert!(wet.0 > SLIP_M && wet.1 > 0.95, "wet: slipped {:.1} mm using {:.2} of the friction", wet.0 * 1e3, wet.1);
}
