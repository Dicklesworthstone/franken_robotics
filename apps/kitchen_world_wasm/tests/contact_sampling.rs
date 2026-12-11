//! The world's bumper (`World::take_bumper`): a per-reading maximum of the total force between two bodies, over every
//! substep since the last reading, and the contact impulse. The page used to read the strongest single contact point
//! after a tick, which saw one substep of the eight in a tick, and never a light touch spread over four points.

use std::collections::BTreeMap;

use fs_contact::multiccd::ColliderShape;
use frob_kitchen_world::{Bumper, CONTROL_DT, Controller, Shape, World, box_inertia, step_controlled};

const G: f64 = 9.80665;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];
/// The page's collision threshold [N] (`web/src/kitchen/safety_labels.ts` `COLLISION_N`).
const COLLISION_N: f64 = 20.0;
/// The world-safety recorder's tick [s] (`OPTICAL_STEP_S`).
const TICK: f64 = 1.0 / 32.0;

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

/// The page's old reading of a body (`world_fleet.ts` before the bumper): after a tick, the strongest single contact
/// point on its links in the last substep, skipping the floor and what it stands on, and (as the collision label does)
/// its own links.
fn last_point_reading(w: &mut World, id: &str) -> f64 {
    let range = w.owner_links(id).expect("links");
    let names = w.link_names().expect("names");
    let mut best = 0.0f64;
    for c in w.contacts() {
        let a_in = c.link_a >= 0 && range.contains(&(c.link_a as usize));
        let b_in = c.link_b >= 0 && range.contains(&(c.link_b as usize));
        let (mine, other) = if b_in { (c.link_b, c.link_a) } else if a_in { (c.link_a, c.link_b) } else { continue };
        let name = &names[mine as usize];
        let foot = ["ankle", "toe", "foot", "shank", "sole"].iter().any(|k| name.contains(k));
        if (other < 0 && c.normal[2].abs() > 0.7 && (foot || c.point[2] < 0.05))
            || (other >= 0 && range.contains(&(other as usize)))
        {
            continue;
        }
        best = best.max((c.force[0].powi(2) + c.force[1].powi(2) + c.force[2].powi(2)).sqrt());
    }
    best
}

/// A wall (its face at x = 0.45) and a 0.2 m box prop of `mass` whose face is `gap` short of it, moving at `v0` toward it,
/// in substeps of `h`, under `gravity`.
fn box_and_wall(h: f64, gravity: [f64; 3], mass: f64, gap: f64, v0: f64) -> World {
    let mut w = World::new(h, gravity);
    w.add_static_box([0.05, 0.5, 0.5], [0.5, 0.0, 0.5], UP, 0.5).expect("wall");
    let half = [0.1, 0.1, 0.1];
    w.add_prop("box", mass, [0.0; 3], box_inertia(mass, half), Shape::Prim(ColliderShape::Box { half_extents: half }),
        [0.45 - half[0] - gap, 0.0, 0.5], UP, 0.5)
        .expect("box");
    w.set_owner_velocity("box", &[v0, 0.0, 0.0, 0.0, 0.0, 0.0]).expect("launch");
    w
}

/// A 2 kg box meets a wall at 1 m/s (no gravity, 4 ms substeps), 20 mm away (five substeps' travel, so the contact
/// meets it at a substep's end): the contact stops it within one substep (a spike of about 500 N in that substep and
/// under a newton after). Ticks of eight substeps start at each of the eight offsets
/// against the impact. The bumper sees the spike in whichever substep of its tick it falls; a reading after the tick
/// sees it only when it is the tick's last substep. Where the readings fall changes nothing in the motion.
#[test]
fn a_one_substep_impact_is_read_at_every_phase_of_a_tick() {
    let h = 0.004;
    let (mut seen_bumper, mut seen_after) = (0, 0);
    let mut finals: Vec<Vec<u64>> = Vec::new();
    let mut spike_substeps = Vec::new();
    for offset in 0..8 {
        let mut w = box_and_wall(h, [0.0; 3], 2.0, 0.02, 1.0);
        let (mut hit_bumper, mut hit_after, mut spikes, mut substeps) = (false, false, 0, 0);
        // A first, shorter tick of `offset` substeps, then ticks of eight: 0.6 s in all.
        let mut left = if offset == 0 { 8 } else { offset };
        for _ in 0..150 {
            w.step(h).expect("step");
            substeps += 1;
            let f: f64 = w.contacts().iter().map(|c| c.force[0]).sum();
            if f >= COLLISION_N {
                spikes += 1;
            }
            left -= 1;
            if left == 0 {
                let b = w.take_bumper("box").expect("bumper");
                assert_eq!(b.substeps, if substeps <= 8 && offset > 0 { offset } else { 8 }, "a tick's substeps");
                hit_bumper |= b.peak_n >= COLLISION_N;
                hit_after |= last_point_reading(&mut w, "box") >= COLLISION_N;
                left = 8;
            }
        }
        let (q, v) = w.owner_state("box").expect("state");
        finals.push(q.iter().chain(&v).map(|x| x.to_bits()).collect());
        spike_substeps.push(spikes);
        println!("one-substep impact, tick offset {offset}: substeps of >= 20 N {spikes}; bumper read it {hit_bumper}, \
                  after-tick point read it {hit_after}");
        seen_bumper += usize::from(hit_bumper);
        seen_after += usize::from(hit_after);
    }
    println!("one-substep impact: read at {seen_bumper}/8 tick offsets by the bumper, {seen_after}/8 after the tick");
    assert!(spike_substeps.iter().all(|&s| s == 1), "the impact is one substep of >= 20 N: {spike_substeps:?}");
    assert_eq!(seen_bumper, 8, "the bumper reads the impact at every offset");
    assert_eq!(seen_after, 1, "a read after the tick sees the impact at one offset in eight");
    assert!(finals.windows(2).all(|p| p[0] == p[1]), "reading the bumper changed the motion");
}

/// A 2 kg box pressed flat on a wall by 1.5 g (29.4 N), its face on four contact points of some 7 N each, read in
/// ticks of eight 4 ms substeps before it sleeps: the bumper reads the pair's total force, at or above the 20 N of a
/// collision; the strongest single point stays under it.
#[test]
fn a_box_pressed_flat_on_a_wall_is_read_by_its_total_force() {
    let h = 0.004;
    let mut w = box_and_wall(h, [1.5 * G, 0.0, 0.0], 2.0, 0.0005, 0.0);
    let want = 2.0 * 1.5 * G;
    let mut checked = 0;
    for tick in 0..6 {
        for _ in 0..8 {
            w.step(h).expect("step");
        }
        let points = w.contacts().len();
        let single = last_point_reading(&mut w, "box");
        let b = w.take_bumper("box").expect("bumper");
        println!("pressed box tick {tick}: {points} contact points, bumper {:.2} N (last substep {:.2} N, impulse \
                  {:.4} N s over {:.3} s), strongest single point {single:.2} N",
            b.peak_n, b.last_n, b.impulse_ns, b.span_s);
        // From the second tick the impact is over and the box rests on the wall.
        if tick >= 1 && points == 4 {
            assert!((b.last_n - want).abs() < 0.02 * want, "pair force {:.3} N, pressed by {want:.3} N", b.last_n);
            assert!(b.peak_n >= COLLISION_N, "the pair's total force reads as a collision");
            assert!(single < COLLISION_N, "no single point reaches 20 N ({single:.2} N)");
            assert_eq!(b.other, -1, "the wall is the static world");
            checked += 1;
        }
    }
    assert!(checked >= 3, "the box rested flat on the wall for {checked} ticks only");
}

/// A 2 kg box moving at 0.15 m/s meets the wall (no gravity, 4 ms): its face stops on four points. The bumper reads the
/// pair's total of about 50 N; the strongest point reads about 12 N, under the collision threshold, in every substep.
#[test]
fn a_light_flat_impact_is_read_by_its_total_force() {
    let h = 0.004;
    let mut w = box_and_wall(h, [0.0; 3], 2.0, 0.02, 0.15);
    let (mut peak, mut point_peak, mut impulse) = (0.0f64, 0.0f64, 0.0);
    for _ in 0..100 {
        w.step(h).expect("step");
        point_peak = point_peak.max(last_point_reading(&mut w, "box"));
        let b = w.take_bumper("box").expect("bumper");
        peak = peak.max(b.peak_n);
        impulse += b.impulse_ns;
    }
    println!("light flat impact at 0.15 m/s: bumper peak {peak:.2} N, strongest single point {point_peak:.2} N, \
              impulse {impulse:.4} N s (m v0 0.3000)");
    assert!(peak >= COLLISION_N, "the pair's total force reads as a collision ({peak:.2} N)");
    assert!(point_peak < COLLISION_N, "no single point reaches 20 N ({point_peak:.2} N)");
    assert!((impulse - 0.3).abs() < 0.05 * 0.3, "impulse {impulse:.4} N s against m v0 = 0.3 N s");
}

/// A 2 kg box meets the wall at 1 m/s (no gravity) in substeps of 4, 2 and 1 ms: the peak force scales as 1/h (the
/// contact stops it within one substep) but the impulse the bumper sums is the same, m·v0, at every substep.
#[test]
fn a_wall_impact_reads_the_same_impulse_at_every_substep() {
    let mut impulses = Vec::new();
    for h in [0.004, 0.002, 0.001] {
        let mut w = box_and_wall(h, [0.0; 3], 2.0, 0.02, 1.0);
        let per_tick = (TICK / h).round() as usize;
        let (mut peak, mut impulse, mut peak_h) = (0.0f64, 0.0, 0.0);
        for k in 0..(0.6 / h).round() as usize {
            w.step(h).expect("step");
            if (k + 1) % per_tick == 0 {
                let b = w.take_bumper("box").expect("bumper");
                if b.peak_n > peak {
                    peak = b.peak_n;
                    peak_h = b.substep_s;
                }
                impulse += b.impulse_ns;
            }
        }
        impulse += w.take_bumper("box").expect("bumper").impulse_ns;
        println!("box wall impact h = {:.0} ms: peak {peak:.1} N (read in a {:.0} ms substep; h-dependent), impulse \
                  {impulse:.4} N s (m v0 = 2.0000)", h * 1e3, peak_h * 1e3);
        assert!((peak_h - h).abs() < 1e-12, "the peak's substep");
        impulses.push(impulse);
    }
    let (lo, hi) = impulses.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    assert!(hi - lo < 0.05 * lo, "impulses {impulses:?} differ by more than 5 %");
    assert!((impulses[0] - 2.0).abs() < 0.05 * 2.0, "impulse {} against m v0 = 2 N s", impulses[0]);
}

/// A controlled G1 walks at 0.3 m/s into a wall 0.5 m ahead (a body that never sleeps), ticked as the world-safety
/// recorder ticks it (1/32 s), in substeps of 4, 2 and 1 ms. Its wall impulse is the same within 5 % at every substep;
/// the peak force is not. At 4 ms it also counts the ticks read as collisions by the bumper and by the old after-tick
/// point read, and the first of each.
#[test]
fn a_g1_walking_into_a_wall_reads_the_same_impulse_at_every_substep() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/g1.urdf")).expect("urdf");
    let json = std::fs::read_to_string(format!("{dir}/tests/fixtures/g1.hulls.json")).expect("hulls");
    let mut impulses = Vec::new();
    for h in [0.004, 0.002, 0.001] {
        let mut w = World::new(h, [0.0, 0.0, -G]);
        w.add_floor(0.0, 0.8);
        w.add_static_box([0.05, 1.0, 1.0], [0.55, 0.0, 1.0], UP, 0.5).expect("wall");
        w.add_robot_urdf("g1", &xml, &hulls(&json), [0.0, 0.0, 1.5], UP, 0.9).expect("import");
        w.place_on("g1", 0.0, 0.001).expect("place");
        let mut c = Controller::new(&mut w, "g1").expect("controller");
        step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).expect("settle");
        let _ = w.take_bumper("g1").expect("bumper");
        c.set_base_command(0.3, 0.0, 0.0);
        let (mut impulse, mut window, mut peak, mut ticks_bumper, mut ticks_after) = (0.0, 0.0, 0.0f64, 0, 0);
        let (mut first_bumper, mut first_after, mut first_touch) = (None, None, None);
        for tick in 0..128 {
            step_controlled(&mut w, std::slice::from_mut(&mut c), TICK).expect("step");
            let after = last_point_reading(&mut w, "g1");
            let b: Bumper = w.take_bumper("g1").expect("bumper");
            assert!((b.span_s - TICK).abs() < CONTROL_DT, "a tick's reading spans the tick ({} s)", b.span_s);
            impulse += b.impulse_ns;
            if b.impulse_ns > 0.0 {
                first_touch.get_or_insert(tick);
            }
            // The impact: its first 0.25 s (eight ticks).
            if first_touch.is_some_and(|t0| tick < t0 + 8) {
                window += b.impulse_ns;
            }
            peak = peak.max(b.peak_n);
            if b.peak_n >= COLLISION_N {
                ticks_bumper += 1;
                first_bumper.get_or_insert(tick);
            }
            if after >= COLLISION_N {
                ticks_after += 1;
                first_after.get_or_insert(tick);
            }
        }
        let (q, _) = w.owner_state("g1").expect("state");
        println!("g1 into a wall h = {:.0} ms: impulse {impulse:.3} N s in all, {window:.3} N s over the impact's first \
                  0.25 s (from tick {first_touch:?}), bumper peak {peak:.1} N (h-dependent); ticks read as collisions: \
                  bumper {ticks_bumper} (first {first_bumper:?}), after-tick point {ticks_after} (first {first_after:?}); \
                  base z at end {:.3} m", h * 1e3, q[2]);
        assert!(impulse > 5.0, "the G1 met the wall ({impulse:.3} N s)");
        assert!(ticks_bumper >= ticks_after, "the bumper reads every tick the after-tick read does");
        impulses.push(window);
    }
    let (lo, hi) = impulses.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    assert!(hi - lo < 0.05 * lo, "G1 wall impulses {impulses:?} differ by more than 5 %");
}

/// Two robots' links bearing on each other credit both robots, each with its own link and the other's.
#[test]
fn a_bumper_between_two_bodies_is_credited_to_both() {
    let h = 0.004;
    let mut w = World::new(h, [0.0; 3]);
    let half = [0.1, 0.1, 0.1];
    for (id, x, v) in [("a", 0.0, 0.5), ("b", 0.25, -0.5)] {
        w.add_prop(id, 2.0, [0.0; 3], box_inertia(2.0, half), Shape::Prim(ColliderShape::Box { half_extents: half }),
            [x, 0.0, 0.5], UP, 0.5)
            .expect("box");
        w.set_owner_velocity(id, &[v, 0.0, 0.0, 0.0, 0.0, 0.0]).expect("launch");
    }
    let (la, lb) = (w.owner_links("a").expect("a").start as i64, w.owner_links("b").expect("b").start as i64);
    for _ in 0..50 {
        w.step(h).expect("step");
    }
    let (a, b) = (w.take_bumper("a").expect("a"), w.take_bumper("b").expect("b"));
    println!("two boxes meeting at 1 m/s: a reads {:.1} N ({:.4} N s), b reads {:.1} N ({:.4} N s)", a.peak_n,
        a.impulse_ns, b.peak_n, b.impulse_ns);
    assert!(a.peak_n >= COLLISION_N && (a.peak_n - b.peak_n).abs() < 1e-9 * a.peak_n);
    assert!((a.impulse_ns - b.impulse_ns).abs() < 1e-12 && (a.impulse_ns - 1.0).abs() < 0.05, "impulse m·Δv/2 = 1 N s");
    assert_eq!((a.link, a.other, b.link, b.other), (la, lb, lb, la));
    // Taken, the readings start afresh.
    assert_eq!(w.take_bumper("a").expect("a").substeps, 0);
}
