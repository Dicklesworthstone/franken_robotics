//! The generated worlds (RC2-15): what they promise about edges, clear ground and repeatability.
#![forbid(unsafe_code)]

use frob_core::id::hash_blob;
use frob_scene::terrain::{Family, GENERATOR, Geometry, SCHEMA, Solid, World};

const PLAIN: [Family; 8] = [
    Family::Flat,
    Family::Slope,
    Family::Lip,
    Family::Stairs,
    Family::Rough,
    Family::Rubble,
    Family::Gaps,
    Family::Patches,
];

fn world(family: Family, seed: u64, set: &[(&str, &str)]) -> World {
    World::new(family, seed, set, &[]).unwrap()
}

/// All families with their defaults, the rough one small enough for many seeds, and a course of them.
fn any(family: Family, seed: u64) -> World {
    match family {
        Family::Course => {
            let short = |f| {
                if f == Family::Rough {
                    vec![("length", "1m")]
                } else {
                    vec![]
                }
            };
            let list = PLAIN.map(|f| (f, short(f)));
            World::new(family, seed, &[], &list).unwrap()
        }
        Family::Rough => world(family, seed, &[("length", "1m"), ("width", "1m")]),
        _ => world(family, seed, &[]),
    }
}

/// The vector in the frame of a body with this turn.
fn turned_back([w, x, y, z]: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let axis = [-x, -y, -z];
    let once = cross(axis, v);
    let twice = cross(axis, once);
    [0, 1, 2].map(|i| v[i] + 2. * (w * once[i] + twice[i]))
}

/// How far a point is from a body: negative inside.
fn distance(g: &Geometry, p: [f64; 3]) -> f64 {
    let from = |c: [f64; 3]| [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    match g {
        Geometry::Below(z) => p[2] - z,
        Geometry::Box { centre, turn, half } => {
            let v = turned_back(*turn, from(*centre));
            let out = [0, 1, 2].map(|i| v[i].abs() - half[i]);
            let deepest = out[0].max(out[1]).max(out[2]);
            length(out.map(|d| d.max(0.))) + deepest.min(0.)
        }
        Geometry::Rod { ends, radius } => {
            let along = [0, 1, 2].map(|i| ends[1][i] - ends[0][i]);
            let v = from(ends[0]);
            let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let t = (dot(v, along) / dot(along, along)).clamp(0., 1.);
            length([0, 1, 2].map(|i| v[i] - t * along[i])) - radius
        }
        // Good enough beside the field, which is all that the tests ask.
        Geometry::Grid { centre, half, .. } => {
            let beside = [0, 1].map(|i| ((p[i] - centre[i]).abs() - half[i]).max(0.));
            length([beside[0], beside[1], 0.])
        }
    }
}

fn nearest(solids: &[Solid], p: [f64; 3]) -> f64 {
    let all = solids.iter().map(|s| distance(&s.geometry, p));
    all.fold(f64::INFINITY, f64::min)
}

/// The height at which a point that comes down from above meets the world.
fn surface(solids: &[Solid], x: f64, y: f64) -> f64 {
    let free = |z: f64| nearest(solids, [x, y, z]);
    let [mut above, mut met] = [10.; 2];
    while free(met) >= 1e-12 {
        assert!(met > -10., "no ground at {x}, {y}");
        above = met;
        // Close beside a wall the free distance is tiny all the way down.
        met -= free(met).max(1e-4);
    }
    // The ground is between the last two heights.
    for _ in 0..60 {
        let middle = f64::midpoint(above, met);
        if free(middle) < 1e-12 {
            met = middle;
        } else {
            above = middle;
        }
    }
    met
}

#[test]
fn every_family_reads_its_own_file() {
    for family in Family::ALL {
        let w = any(family, 7);
        let bytes = w.canonical_bytes().unwrap();
        let again = World::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!(again, w, "{}", family.name());
        assert_eq!(again.id(), w.id());
        assert_eq!(
            w.difficulties().len(),
            if family == Family::Course { 8 } else { 1 }
        );
    }
}

#[test]
fn a_file_that_was_changed_or_comes_from_another_generator_is_refused() {
    let w = any(Family::Stairs, 7);
    let text = w.canonical_bytes().unwrap().as_str().to_owned();
    let refused = |from: &str, to: &str| {
        assert!(text.contains(from), "{from}");
        World::from_bytes(text.replacen(from, to, 1).as_bytes()).unwrap_err()
    };
    let digest = w.shapes_digest().to_hex();
    assert_eq!(refused(&digest, &"0".repeat(64)).field, "shapes_digest");
    assert_eq!(refused("\"170mm\"", "\"171mm\"").field, "shapes_digest");
    assert_eq!(
        refused("\"seed\":\"7\"", "\"seed\":\"8\"").field,
        "shapes_digest"
    );
    assert_eq!(refused(GENERATOR, "frob.terrain/2").field, "generator");
    assert_eq!(refused(SCHEMA, "frob.scene/2").field, "schema");
    assert_eq!(refused(":false", ":true").field, "execution_authorized");
    assert_eq!(refused("\"schema\"", "\"scheme\"").field, "scheme");
    // A parameter that is not stated has its default, and the world stays the same.
    let less = text.replacen("\"count\":\"5\",", "", 1);
    assert_eq!(World::from_bytes(less.as_bytes()).unwrap(), w);
}

#[test]
fn what_makes_no_world_is_refused_by_name() {
    let field = |family, set: &[(&str, &str)]| World::new(family, 0, set, &[]).unwrap_err().field;
    for (family, set, name) in [
        (Family::Lip, ("edge_radius", "0mm"), "edge_radius"),
        (Family::Lip, ("edge_radius", "20mm"), "edge_radius"),
        (Family::Lip, ("height", "2mm"), "edge_radius"),
        (Family::Lip, ("ramp_length", "10mm"), "ramp_length"),
        (Family::Stairs, ("nosing_radius", "0mm"), "nosing_radius"),
        (Family::Stairs, ("rise", "170"), "rise"),
        (Family::Stairs, ("rise", "2m"), "rise"),
        (Family::Stairs, ("height", "20mm"), "height"),
        (Family::Stairs, ("rise_spread", "100mm"), ""),
        (Family::Gaps, ("depth", "2mm"), "edge_radius"),
        (Family::Gaps, ("gap", "20mm"), "gap_spread"),
        (Family::Rubble, ("size", "121mm"), "size"),
        (Family::Rubble, ("height", "4mm"), "edge_radius"),
        (Family::Rough, ("width", "900mm"), "width"),
        (Family::Rough, ("longest", "100mm"), "shortest"),
        (Family::Rough, ("rms", "30mm"), ""),
        (Family::Patches, ("patch_spread", "0.3"), "patch_spread"),
        (Family::Flat, ("approach", "200mm"), "approach"),
        (Family::Flat, ("body", "3m"), "approach"),
        (Family::Course, ("between", "1m"), "segments"),
    ] {
        if name.is_empty() {
            assert!(World::new(family, 0, &[set], &[]).is_ok(), "{set:?}");
        } else {
            assert_eq!(field(family, &[set]), name, "{set:?}");
        }
    }
    let twice = [("rise", "170mm"), ("rise", "170mm")];
    assert_eq!(field(Family::Stairs, &twice), "rise");
    let soil = Family::parse("soil", "family").unwrap_err();
    assert!(soil.required.contains("soft ground is not modelled"));
    let long = vec![("length", "20m"), ("share", "1"), ("height", "9mm")];
    let list = vec![(Family::Rubble, long); 4];
    let wide = [("width", "10m")];
    let e = World::new(Family::Course, 0, &wide, &list).unwrap_err();
    assert_eq!(e.field, "segments/0/length");
    let bad = [(Family::Lip, vec![("height", "1mm")])];
    let e = World::new(Family::Course, 0, &[], &bad).unwrap_err();
    assert_eq!(e.field, "segments/0/edge_radius");
    // The width belongs to the course, not to the segment that needs it, and a segment does not take what is common.
    let narrow = [("width", "900mm")];
    let e = World::new(Family::Course, 0, &narrow, &[(Family::Rough, vec![])]).unwrap_err();
    assert_eq!(e.field, "width");
    let common = [(Family::Flat, vec![("friction", "0.3")])];
    let e = World::new(Family::Course, 0, &[], &common).unwrap_err();
    assert_eq!(
        (e.field.as_str(), e.required.as_str()),
        ("segments/0/friction", "one of length")
    );
    let steep = [("rms", "50mm"), ("shortest", "60mm"), ("waviness", "0")];
    for seed in 0..5 {
        let e = World::new(Family::Rough, seed, &steep, &[]).unwrap_err();
        assert_eq!(e.field, "rms", "RC2-15 a rough field has a knife edge");
    }
}

/// Edges of 50 mm on level ground of 100 mm leave no level ground at all, but a floor without a hole.
#[test]
fn two_rounded_edges_can_meet() {
    let gaps = [("spacing", "100mm"), ("edge_radius", "50mm")];
    let list = vec![(Family::Gaps, vec![("count", "1"), ("edge_radius", "50mm")]); 2];
    for approach in ["1m", "1.1m", "1.3m", "0.7m"] {
        let plain = [&gaps[..], &[("approach", approach)]].concat();
        let between = [("between", "100mm"), ("approach", approach)];
        for w in [
            world(Family::Gaps, 4, &plain),
            World::new(Family::Course, 4, &between, &list).unwrap(),
        ] {
            let solids = w.solids();
            for solid in &solids {
                if let Geometry::Box { half, .. } = solid.geometry {
                    assert!(half.iter().all(|h| *h > 1e-9), "{approach}: {half:?}");
                }
            }
            let steps = w.steps().unwrap();
            assert!((steps[2].0 - steps[1].0 - 0.1).abs() < 1e-9);
            let ridge = steps[1].0 + 0.05;
            assert!(surface(&solids, ridge, 0.).abs() < 1e-9);
            let beside = 0.05 - (0.05_f64.powi(2) - 0.03_f64.powi(2)).sqrt();
            for x in [ridge - 0.03, ridge + 0.03] {
                assert!((surface(&solids, x, 0.) + beside).abs() < 1e-9);
            }
        }
    }
}

/// With the least approach and runout and the widest edges, start and goal are level to the last corner of the body.
#[test]
fn a_rounded_edge_is_no_part_of_start_and_goal() {
    // Half of the body, a thousandth of a millimetre short of the face of a step.
    let half = 0.3 - 1e-6;
    for (family, edge) in [
        (Family::Gaps, "edge_radius"),
        (Family::Stairs, "nosing_radius"),
        (Family::Lip, "edge_radius"),
    ] {
        let mut own = vec![(edge, "50mm"), ("approach", "300mm"), ("runout", "600mm")];
        if family == Family::Lip {
            own.extend([("height", "60mm"), ("length", "200mm")]);
        }
        let mut own: Vec<_> = own.iter().map(|(n, v)| (*n, (*v).to_owned())).collect();
        let mut told = Vec::new();
        // Each refusal names the length that is enough.
        let w = loop {
            let set: Vec<_> = own.iter().map(|(n, v)| (*n, v.as_str())).collect();
            let e = match World::new(family, 1, &set, &[]) {
                Ok(w) => break w,
                Err(e) => e,
            };
            let least = e.required.strip_prefix("at least ").unwrap();
            let least = least.split(',').next().unwrap().to_owned();
            assert!(told.len() < 2, "{e:?}");
            let one = own.iter_mut().find(|(n, _)| *n == e.field).unwrap();
            one.1.clone_from(&least);
            told.push((one.0, least));
        };
        let expected = match family {
            Family::Gaps => vec![("approach", "350mm"), ("runout", "700mm")],
            Family::Stairs => vec![("runout", "700mm")],
            _ => vec![],
        };
        let told: Vec<_> = told.iter().map(|(n, v)| (*n, v.as_str())).collect();
        assert_eq!(told, expected, "{}", family.name());
        let solids = w.solids();
        for middle in [0., w.goal_m()] {
            let height = surface(&solids, middle, 0.);
            for x in [middle - half, middle + half] {
                let z = surface(&solids, x, 0.);
                assert!((z - height).abs() < 1e-9, "{} at {x}: {z}", family.name());
            }
        }
    }
}

/// Acceptance 1: 1,000 seeds of every family. The digest over all of them is the same on every machine.
#[test]
fn a_thousand_seeds_leave_start_and_goal_free_and_give_the_recorded_worlds() {
    let mut all = Vec::new();
    for family in Family::ALL {
        for seed in 0..1_000 {
            let w = any(family, seed);
            all.extend(w.shapes_digest().as_bytes());
            assert!(w.edges_m().is_none_or(|[least, _]| least >= 0.002));
            // Everything between start and goal belongs to a segment.
            assert!(w.difficulties()[0].from_m >= 0.3);
            assert!(w.goal_m() - 0.3 >= w.difficulties().last().unwrap().to_m);
            if seed % 100 != 0 {
                continue;
            }
            let solids = w.solids();
            for (x, height) in [(0., 0.), (w.goal_m(), surface(&solids, w.goal_m(), 0.))] {
                for (dx, dy) in [(0., 0.), (0.3, 0.3), (-0.3, 0.3), (0.3, -0.3), (-0.3, -0.3)] {
                    let z = surface(&solids, x + dx, dy);
                    assert!((z - height).abs() < 1e-9, "{} {seed}", family.name());
                }
            }
        }
    }
    assert_eq!(hash_blob(&all).to_hex(), RECORDED);
}

/// Over the digests of the worlds of the test above, as this generator first gave them.
const RECORDED: &str = "c5ba6baed9bac763223d97c8660d1ed1695d681f4d14e93e6ebbb1bfd3f11e71";

/// Where two upright faces would meet in a sharp edge, the rounding has taken at least (√2 - 1) of its radius away.
#[test]
fn every_edge_is_rounded() {
    let gone = (2_f64.sqrt() - 1.) * 0.002 - 1e-9;
    for family in [Family::Lip, Family::Stairs, Family::Gaps] {
        for seed in 0..20 {
            let w = any(family, seed);
            let solids = w.solids();
            let mut before = 0.;
            for (x, height) in w.steps().unwrap() {
                let top = f64::max(before, height);
                let d = nearest(&solids, [x, 0.1, top]);
                assert!(
                    d >= gone,
                    "RC2-15 an edge of a generated world is sharp\n{} at {x} m: {d}",
                    family.name()
                );
                // A little below its surface the edge is solid.
                let inwards = if height > before { 0.002 } else { -0.002 };
                assert!(nearest(&solids, [x + inwards, 0.1, top - 0.002]) < -0.0019);
                before = height;
            }
            assert!(before.abs() < 1e-12 || family == Family::Stairs);
        }
    }
    // The crest of a slope is less sharp: there the rounding takes (1/cos(α/2) - 1) of its radius.
    let steep = [("slope", "40deg"), ("edge_radius", "50mm")];
    let w = world(Family::Slope, 0, &steep);
    let solids = w.solids();
    let rise = 2. * 40_f64.to_radians().tan();
    let expected = 0.05 * (1. / 20_f64.to_radians().cos() - 1.);
    for x in [3., 4.] {
        let d = nearest(&solids, [x, 0., rise]);
        assert!((d - expected).abs() < 1e-5, "{d} {expected}");
    }
}

#[test]
fn a_slope_has_the_length_and_the_angle_asked_for() {
    for (angle, text) in [(5_f64, "5deg"), (12.5, "12.5deg"), (30., "30deg")] {
        let w = world(Family::Slope, 0, &[("slope", text), ("length", "3m")]);
        let solids = w.solids();
        let tangent = angle.to_radians().tan();
        for (x, z) in [
            (0.5, 0.),
            (1., 0.),
            (1.5, 0.5 * tangent),
            (3.9, 2.9 * tangent),
            (4.5, 3. * tangent),
            (6.5, 1.5 * tangent),
            (8.5, 0.),
        ] {
            let found = surface(&solids, x, 0.3);
            assert!((found - z).abs() < 2e-6, "{text} at {x}: {found}, not {z}");
        }
        assert_eq!(w.difficulties()[0].value, angle);
        assert_eq!(w.steps(), None);
    }
}

/// The sill of `frob-fsim`'s `SillWorld`: the ground, two boxes and two rods.
#[test]
fn the_way_up_lies_on_the_ground() {
    let slope = world(Family::Slope, 0, &[("slope", "12deg"), ("length", "3m")]);
    let segments = [
        (Family::Lip, vec![]),
        (Family::Slope, vec![("slope", "8deg"), ("length", "2m")]),
        (Family::Slope, vec![("slope", "20deg")]),
    ];
    let course = World::new(Family::Course, 5, &[], &segments).unwrap();
    for (w, i, degrees, length) in [
        (&slope, 0, 12_f64, 3.),
        (&course, 1, 8., 2.),
        (&course, 2, 20., 2.),
    ] {
        let [[x0, z0], [x1, z1]] = w.way_up(i).unwrap();
        assert!((x1 - x0 - length).abs() < 1e-9, "{degrees} degrees");
        let angle = (z1 - z0).atan2(x1 - x0).to_degrees();
        assert!((angle - degrees).abs() < 1e-4, "{angle} degrees");
        let from = w.difficulties()[i].from_m;
        assert!(from <= x0 && x1 < w.difficulties()[i].to_m);
        for t in [0.25, 0.5, 0.75] {
            let (x, z) = (x0 + t * (x1 - x0), z0 + t * (z1 - z0));
            let found = surface(&w.solids(), x, 0.1);
            assert!((found - z).abs() < 1e-5, "{found} at {x}, not {z}");
        }
    }
    assert_eq!(course.way_up(0), None, "a lip is no slope");
    assert_eq!(course.way_up(3), None);
}

#[test]
fn a_lip_is_a_sill() {
    let w = world(Family::Lip, 0, &[("height", "15mm")]);
    let solids = w.solids();
    assert_eq!(solids.len(), 5);
    assert_eq!(solids[0].geometry, Geometry::Below(0.));
    for (x, z) in [
        (0.999, 0.),
        (1.002, 0.015),
        (1.05, 0.015),
        (1.098, 0.015),
        (1.101, 0.),
    ] {
        assert!((surface(&solids, x, -1.) - z).abs() < 1e-9, "{x}");
    }
    assert_eq!(w.steps(), Some(vec![(1., 0.015), (1.1, 0.)]));
    let ramp = world(
        Family::Lip,
        0,
        &[("height", "15mm"), ("ramp_length", "300mm")],
    );
    let solids = ramp.solids();
    for (x, z) in [(1.05, 0.015), (1.25, 0.0075), (1.4, 0.), (1.5, 0.)] {
        assert!((surface(&solids, x, 0.) - z).abs() < 1e-9, "{x}");
    }
}

#[test]
fn steps_lie_where_the_floor_says() {
    let w = world(Family::Stairs, 3, &[("count", "12")]);
    let solids = w.solids();
    let steps = w.steps().unwrap();
    assert_eq!(steps.len(), 12);
    let mut before = 0.;
    let mut highest: f64 = 0.;
    for (i, &(x, z)) in steps.iter().enumerate() {
        assert!((surface(&solids, x - 0.01, 0.) - before).abs() < 1e-9);
        assert!((surface(&solids, x + 0.01, 0.) - z).abs() < 1e-9);
        assert!((z - before - 0.17).abs() < 0.003 + 1e-9);
        highest = highest.max(z - before);
        if i > 0 {
            assert!((x - steps[i - 1].0 - 0.28).abs() < 0.005 + 1e-9);
        }
        before = z;
    }
    assert!((w.difficulties()[0].value - highest).abs() < 1e-12);
    assert!((surface(&solids, w.goal_m(), 0.) - before).abs() < 1e-9);
}

#[test]
fn patches_cover_exactly_their_stretch() {
    let set = [
        ("count", "2"),
        ("patch_length", "400mm"),
        ("friction", "0.7"),
    ];
    let w = world(Family::Patches, 5, &set);
    let solids = w.solids();
    // What carries a foot at x: the bodies whose top is there.
    let friction = |x: f64| {
        let under = |s: &&Solid| distance(&s.geometry, [x, 0., 0.]) <= 0.;
        let found: Vec<_> = solids.iter().filter(under).map(|s| s.friction).collect();
        assert_eq!(found.len(), 1, "at {x}");
        found[0]
    };
    for x in [0., 0.99999, 1.40001, 1.89999, 2.30001] {
        assert_eq!(friction(x), 0.7);
    }
    let own = [friction(1.00001), friction(1.90001)];
    assert_eq!(own, [friction(1.39999), friction(2.29999)]);
    assert!(own[0] != own[1] && own.iter().all(|f| (0.2..=0.4).contains(f)));
    let slipperiest = own[0].min(own[1]);
    assert_eq!(w.difficulties()[0].value, 1. / slipperiest);
}

/// Middle, half sizes and turn.
type Upright = ([f64; 3], [f64; 3], [f64; 4]);

fn blocks(w: &World) -> Vec<Upright> {
    let upright = w.solids().into_iter().filter_map(|s| match s.geometry {
        Geometry::Box { centre, turn, half } => Some((centre, half, turn)),
        _ => None,
    });
    upright.collect()
}

/// In the default field: 13 columns, of 9 and 8 places in turn.
const PLACES: usize = 7 * 9 + 6 * 8;

#[test]
fn rubble_never_touches_and_stands_where_it_stood() {
    let set = |size, height| {
        let all = [("share", "1"), ("size", size), ("height", height)];
        world(Family::Rubble, 11, &all)
    };
    let largest = blocks(&set("120mm", "200mm"));
    // Three boxes to a block.
    assert_eq!(largest.len(), 3 * PLACES);
    let reach = |half: [f64; 3]| (half[0] * half[0] + half[1] * half[1]).sqrt();
    for i in (0..largest.len()).step_by(3) {
        // The longer of the two lower boxes with the width of the other one is the block.
        let size = |i: usize| [largest[i + 1].1[0], largest[i + 2].1[1], 0.];
        let ([x, y, _], ..) = largest[i];
        assert!(x - reach(size(i)) >= 1. && x + reach(size(i)) <= 4.);
        assert!(y.abs() + reach(size(i)) <= 1., "over the side of the floor");
        for j in (0..i).step_by(3) {
            let ([u, v, _], ..) = largest[j];
            let apart = ((x - u).powi(2) + (y - v).powi(2)).sqrt();
            assert!(apart > reach(size(i)) + reach(size(j)), "{i} {j}");
        }
    }
    let smaller = blocks(&set("60mm", "100mm"));
    assert_eq!(smaller.len(), largest.len());
    let place = |b: &Upright| (b.0[0], b.0[1], b.2);
    for (a, b) in largest.iter().zip(&smaller) {
        assert!(
            place(a) == place(b),
            "RC2-15 another block size moves the blocks\n{a:?}\n{b:?}"
        );
    }
    // Fewer blocks are some of the same, and a longer field continues the shorter one.
    let some = blocks(&world(Family::Rubble, 11, &[("share", "0.3")]));
    let more = blocks(&world(Family::Rubble, 11, &[("share", "0.6")]));
    assert!(some.len() < more.len() && some.iter().all(|b| more.contains(b)));
    let long = blocks(&world(Family::Rubble, 11, &[("length", "4m")]));
    assert!(more.iter().all(|b| long.contains(b)));
}

/// Rubble in straight rows left a lane from start to goal for wheels 240 mm apart, the track of the cart template.
#[test]
fn no_track_runs_between_the_blocks() {
    for seed in 0..40 {
        let set = [("share", "1"), ("length", "6m")];
        let all = blocks(&world(Family::Rubble, seed, &set));
        for track_mm in (100..=600).step_by(20) {
            let half = f64::from(track_mm) / 2000.;
            // A wheel 30 mm wide meets what is inside the block at any turn.
            let meets =
                |([_, y, _], [a, b, _], _): &Upright| (y.abs() - half).abs() < a.min(*b) + 0.015;
            assert!(
                all.iter().step_by(3).any(meets),
                "RC2-15 wheels {track_mm} mm apart cross rubble {seed} and touch no block"
            );
        }
    }
}

/// Every turn is as likely, so rubble favours neither side.
#[test]
fn blocks_turn_evenly() {
    let (mut all, mut thirds) = (0, [0; 3]);
    for seed in 0..60 {
        let w = world(Family::Rubble, seed, &[("share", "1")]);
        for (_, _, [c, _, _, s]) in blocks(&w).into_iter().step_by(3) {
            assert!((c * c + s * s - 1.).abs() < 1e-12);
            let degrees = 2. * s.atan2(c).to_degrees();
            assert!((-1e-9..=90. + 1e-9).contains(&degrees), "{degrees}");
            thirds[((degrees / 30.) as usize).min(2)] += 1;
            all += 1;
        }
    }
    assert_eq!(all, 60 * PLACES as u32);
    // Four standard deviations of the share are 0.023.
    for n in thirds {
        let share = f64::from(n) / f64::from(all);
        assert!((share - 1. / 3.).abs() < 0.023, "{thirds:?}");
    }
}

#[test]
fn a_block_is_a_box_with_round_edges() {
    let set = [("share", "1"), ("edge_radius", "10mm"), ("size", "120mm")];
    let w = world(Family::Rubble, 2, &set);
    // The ground and the first block.
    let solids = &w.solids()[..12];
    let list = blocks(&w);
    let ([x, y, _], [_, w1, _], turn) = list[1];
    let ([_, _, z], [_, _, h], _) = list[0];
    let (a, b, top) = (list[1].1[0], list[2].1[1], z + h);
    assert!((b - w1 - 0.01).abs() < 1e-12);
    let back = [turn[0], 0., 0., -turn[3]];
    let at = |u: f64, v: f64, z: f64| {
        let p = turned_back(back, [u, v, 0.]);
        nearest(solids, [x + p[0], y + p[1], z])
    };
    // On the faces, and as far as the rounding goes from every kind of edge and from a corner.
    let r = 0.01;
    for (d, expected) in [
        (at(0., 0., top), 0.),
        (at(a, 0., top / 2.), 0.),
        (at(0., -b, top / 2.), 0.),
        (at(a, 0., top), (2_f64.sqrt() - 1.) * r),
        (at(0., b, top), (2_f64.sqrt() - 1.) * r),
        (at(-a, b, top / 2.), (2_f64.sqrt() - 1.) * r),
        (at(-a, -b, top), (3_f64.sqrt() - 1.) * r),
    ] {
        assert!((d - expected).abs() < 1e-9, "{d} {expected}");
    }
}

#[test]
fn difficulty_grows_with_its_parameter() {
    let value = |family, name, text: &str| {
        let w = world(family, 4, &[(name, text)]);
        w.difficulties()[0].value
    };
    for (family, name, texts) in [
        (Family::Slope, "slope", ["3deg", "9deg", "30deg"]),
        (Family::Lip, "height", ["5mm", "20mm", "100mm"]),
        (Family::Stairs, "rise", ["100mm", "101mm", "250mm"]),
        (Family::Rough, "rms", ["2mm", "10mm", "30mm"]),
        (Family::Rubble, "height", ["10mm", "11mm", "100mm"]),
        (Family::Gaps, "gap", ["50mm", "51mm", "400mm"]),
        (Family::Patches, "patch_friction", ["0.9", "0.5", "0.2"]),
    ] {
        let [a, b, c] = texts.map(|t| value(family, name, t));
        assert!(a < b && b < c, "{}: {a} {b} {c}", family.name());
    }
}

/// A rise of 171 mm keeps the irregularities of the staircase with 170 mm.
#[test]
fn a_parameter_changes_one_thing() {
    let steps = |rise| world(Family::Stairs, 9, &[("rise", rise)]).steps().unwrap();
    let (a, b) = (steps("170mm"), steps("171mm"));
    for (i, (p, q)) in a.iter().zip(&b).enumerate() {
        assert_eq!(p.0, q.0);
        assert!((q.1 - p.1 - 0.001 * (i + 1) as f64).abs() < 1e-9);
    }
    // Another seed, another place in a course and another family have draws of their own.
    let other = world(Family::Stairs, 10, &[]).steps().unwrap();
    assert_ne!(a, other);
    let list = vec![(Family::Stairs, Vec::new()); 2];
    let two = World::new(Family::Course, 9, &[], &list).unwrap();
    let steps = two.steps().unwrap();
    assert_eq!(steps[..5], a[..]);
    let rises = |s: &[(f64, f64)]| -> Vec<f64> { s.windows(2).map(|w| w[1].1 - w[0].1).collect() };
    assert_ne!(rises(&steps[..5]), rises(&steps[5..]));
}
