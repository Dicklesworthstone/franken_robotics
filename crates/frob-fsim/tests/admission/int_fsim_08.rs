//! INT-FSIM-08. The support point gives the signed gap even in penetration.
//! A certified separation interval alone would not supply that sign.

use core::ops::ControlFlow;
use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use frob_core::planted;
use fs_contact::{ContactError, NarrowRoute, narrow_phase};
use fs_exec::{Cancelled, Cx, TileKernel, TilePlan, TilePool};
use fs_geom::{Point3, Vec3};
use fs_query::{ConvexOrientedBox, ConvexSupportMap};
use fs_scene::{BodyRole, SceneBody, StaticScene};

use crate::record::{Draw, Fact, Report, Source, Threshold, Worst, seed};

const QUERY: Source = Source {
    path: "../frankensim/crates/fs-query/src/convex.rs",
    text: include_str!("../../../../../frankensim/crates/fs-query/src/convex.rs"),
};
const ROUTE: Source = Source {
    path: "../frankensim/crates/fs-contact/src/lib.rs",
    text: include_str!("../../../../../frankensim/crates/fs-contact/src/lib.rs"),
};
const CASES: u32 = 1_000;
const EPS: f64 = 1e-12;
type Frame = [[f64; 3]; 3];
const ALIGNED: Frame = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const T: f64 = FRAC_1_SQRT_2;
const TILTED: Frame = [[1., 0., 0.], [0., T, T], [0., -T, T]];

#[derive(Clone, Copy)]
struct Block {
    center: [f64; 3],
    axes: Frame, // world coordinates of each local axis (columns)
    half: [f64; 3],
}

fn cube(z: f64, axes: Frame) -> Block {
    Block {
        center: [0., 0., z],
        axes,
        half: [0.5; 3],
    }
}

// Haar rotation from a uniform point on S^3. The two circles are independent.
fn sample(index: u32) -> Block {
    let mut draw = Draw::new(80, index);
    let u = draw.between(0., 1.);
    let (s, c) = draw.between(0., TAU).sin_cos();
    let (p, q) = draw.between(0., TAU).sin_cos();
    let (x, y, z, w) = (
        (1. - u).sqrt() * s,
        (1. - u).sqrt() * c,
        u.sqrt() * p,
        u.sqrt() * q,
    );
    Block {
        center: [draw.within(2.), draw.within(2.), draw.between(0., 3.)],
        axes: [
            [
                1. - 2. * (y * y + z * z),
                2. * (x * y + z * w),
                2. * (x * z - y * w),
            ],
            [
                2. * (x * y - z * w),
                1. - 2. * (x * x + z * z),
                2. * (y * z + x * w),
            ],
            [
                2. * (x * z + y * w),
                2. * (y * z - x * w),
                1. - 2. * (x * x + y * y),
            ],
        ],
        half: std::array::from_fn(|_| draw.between(0.01, 1.)),
    }
}

#[derive(Clone, Copy)]
enum Adapter {
    Normal,
    FullExtent,
    NoRotation,
}

fn adapter() -> Adapter {
    if planted!(frob_fsim::planted::CATALOG, "nc-2820") {
        Adapter::FullExtent
    } else if planted!(frob_fsim::planted::CATALOG, "nc-2821") {
        Adapter::NoRotation
    } else {
        Adapter::Normal
    }
}

fn support(b: Block, mode: Adapter) -> ConvexOrientedBox {
    let [x, y, z] = b.center;
    let axes = if matches!(mode, Adapter::NoRotation) {
        ALIGNED
    } else {
        b.axes
    };
    let [a, d, c] = if matches!(mode, Adapter::FullExtent) {
        b.half.map(|v| 2. * v)
    } else {
        b.half
    };
    ConvexOrientedBox::new(
        Point3::new(x, y, z),
        axes.map(|[x, y, z]| Vec3::new(x, y, z)),
        Vec3::new(a, d, c),
    )
    .expect("right-handed box")
}

struct Hit {
    gap: f64,
    normal: [f64; 3],
    witness: Point3,
}

fn query(b: Block, mode: Adapter) -> Hit {
    let plane = SceneBody::ground_plane(0.);
    let SceneBody::HalfSpace {
        normal_m: [x, y, z],
        ..
    } = plane
    else {
        unreachable!("ground plane")
    };
    let witness = support(b, mode).support_point(Vec3::new(-x, -y, -z));
    let gap = plane.signed_distance_m(&[witness.x, witness.y, witness.z]);
    Hit {
        gap,
        normal: [x, y, z],
        witness,
    }
}

fn closed(b: Block) -> f64 {
    b.center[2]
        - b.axes
            .iter()
            .zip(b.half)
            .map(|(r, h)| h * r[2].abs())
            .sum::<f64>()
}

fn family() -> (Worst, f64, usize) {
    let mut normal_max = 0.0_f64;
    let mut penetrations = 0;
    let mut worst = Worst { error: 0., case: 0 };
    for index in 0..CASES {
        let mut b = sample(index);
        let hit = query(b, adapter());
        let want = closed(b);
        let err = (hit.gap - want).abs();
        let normal_err = hit.normal[0].hypot(hit.normal[1]).hypot(hit.normal[2] - 1.);
        assert!(
            err <= EPS && normal_err <= EPS && (want >= 0. || hit.gap < 0.),
            "case_index={index} gap={} expected={want} normal={:?}",
            hit.gap,
            hit.normal
        );
        if err > worst.error {
            worst = Worst {
                error: err,
                case: index,
            };
        }
        if want < 0. {
            penetrations += 1;
        }
        normal_max = normal_max.max(normal_err);
        b.center[0] += 17.;
        b.center[1] -= 5.;
        let moved = query(b, adapter()).gap;
        assert!(
            (moved - hit.gap).abs() <= EPS,
            "case_index={index} moved={moved} original={}",
            hit.gap
        );
    }
    assert!(penetrations > 0 && penetrations < CASES as usize);
    (worst, normal_max, penetrations)
}

#[test]
fn fsim08_cube_gap_hand_cases() {
    let aligned = query(cube(0.51, ALIGNED), adapter()).gap;
    assert!(
        (aligned - 0.01).abs() <= EPS,
        "fsim08 aligned cube gap {aligned:.2} m, expected 0.01 m"
    );
    let tilted = query(cube(1., TILTED), adapter());
    assert!(
        (tilted.gap - (1. - T)).abs() <= EPS,
        "fsim08 tilted cube gap {:.2} m, expected 1 - sqrt(2)/2 m",
        tilted.gap
    );
    let edge = tilted.witness;
    assert!(
        edge.x.abs() <= 0.5 + EPS && edge.y.abs() <= EPS && (edge.z - (1. - T)).abs() <= EPS,
        "witness off the lower edge: {edge:?}"
    );
}

#[test]
fn fsim08_boxes_1000_vs_closed_form() {
    let (worst, normal, penetrations) = family();
    assert_eq!((worst, normal, penetrations), family(), "seed {}", seed());
    let b = sample(worst.case);
    let report = Report {
        gate: "int-fsim-08",
        measured: vec![
            Threshold::at_most("support_gap_err_max_m", worst.error, EPS, "m"),
            Threshold::at_most("normal_err_max", normal, EPS, "1"),
            Threshold::count("boxes", CASES as usize, "==", 1000, "boxes"),
            Threshold::count("penetrations", penetrations, ">=", 1, "boxes"),
        ],
        facts: vec![
            Fact {
                fact: "support",
                path: QUERY.at("pub struct ConvexOrientedBox"),
                value: format!(
                    "seed={} case_index={} gap={} expected={}. First test at M0, re-run at first production use (BD-079).",
                    seed(),
                    worst.case,
                    query(b, adapter()).gap,
                    closed(b)
                ),
            },
            Fact {
                fact: "interior_limit",
                path: ROUTE.at("pub fn narrow_phase("),
                value: format!("{LIMIT} Upstream reason {}", refusals()),
            },
        ],
    };
    report.print();
}

#[test]
fn fsim08_penetrating_box_negative_gap() {
    let got = query(cube(0.25, ALIGNED), adapter()).gap;
    assert!((got + 0.25).abs() <= EPS, "gap={got} expected=-0.25");
}

#[test]
fn fsim08_role_tags_round_trip() {
    let mut scene = StaticScene::new();
    for (i, role) in [BodyRole::KeepOut, BodyRole::Support]
        .into_iter()
        .enumerate()
    {
        let body = SceneBody::Box {
            center_m: [i as f64, 0., 0.5],
            half_extents_m: [0.25, 0.75, 0.5],
            yaw_rad: 0.3,
        };
        let index = scene.push(body, role, 0.).expect("admit tagged box");
        let got = &scene.entries()[index];
        assert_eq!((index, got.role, got.body), (i, role, body));
        let bottom = got
            .body
            .convex_support_map()
            .expect("box support")
            .support_point(Vec3::new(0., 0., -1.));
        assert!(bottom.z.abs() <= EPS);
    }
}

// This is deliberately the frozen convex route. Other contact routes (in
// particular the upstream heightfield narrow phase) have different domains.
const LIMIT: &str = "Primitive convex support only. Mesh-backed interiors, signed-distance pairs and heightfields are not admitted by this test.";
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Interior {
    Mesh,
    SignedDistancePair,
    Heightfield,
}

#[derive(Debug, PartialEq, Eq)]
struct UnsupportedInterior {
    kind: Interior,
    pair: (usize, usize),
    reason: &'static str,
}

struct RouteProbe;
impl TileKernel for RouteProbe {
    type Out = Vec<UnsupportedInterior>;
    fn tiles(&self) -> TilePlan {
        TilePlan::new("fsim08-undeclared-interior", 3)
    }
    fn run(&self, tile: u64, cx: &Cx<'_>) -> ControlFlow<Cancelled, Self::Out> {
        let index = usize::try_from(tile).expect("three tiles");
        let kind = [
            Interior::Mesh,
            Interior::SignedDistancePair,
            Interior::Heightfield,
        ][index];
        let shape = support(cube(1., ALIGNED), Adapter::Normal);
        let first = match kind {
            Interior::Mesh | Interior::Heightfield => NarrowRoute::Convex(&shape),
            Interior::SignedDistancePair => NarrowRoute::Undeclared,
        };
        let pair = (0, index + 1);
        let result = narrow_phase(pair, &first, &NarrowRoute::Undeclared, 32, cx);
        let Err(ContactError::MissingCapability {
            body_a,
            body_b,
            capability,
        }) = result
        else {
            unreachable!("expected a missing primitive support route for {kind:?}, got {result:?}")
        };
        ControlFlow::Continue(vec![UnsupportedInterior {
            kind,
            pair: (body_a, body_b),
            reason: capability,
        }])
    }
}

fn refusals() -> &'static str {
    let mut actual = TilePool::for_host(1, seed())
        .run(&RouteProbe)
        .expect("frozen contact route");
    actual.sort_by_key(|r| r.pair);
    assert_eq!(actual.len(), 3);
    for (index, kind) in [
        Interior::Mesh,
        Interior::SignedDistancePair,
        Interior::Heightfield,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            actual[index],
            UnsupportedInterior {
                kind,
                pair: (0, index + 1),
                reason: "convex-support-map"
            }
        );
    }
    actual[0].reason
}

#[test]
fn fsim08_mesh_interior_refused_typed() {
    assert_eq!(refusals(), "convex-support-map");
}

#[test]
fn fsim08_mutants_caught() {
    for (cube, mode, wrong) in [
        (cube(0.51, ALIGNED), Adapter::FullExtent, -0.49),
        (cube(1., TILTED), Adapter::NoRotation, 0.5),
    ] {
        let got = query(cube, mode).gap;
        assert!(
            (got - wrong).abs() <= EPS && (got - closed(cube)).abs() > EPS,
            "observed {got} instead of planted {wrong}"
        );
    }
}
