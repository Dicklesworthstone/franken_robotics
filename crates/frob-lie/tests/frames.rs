//! BD-047. Exercise the same library maps in the point and screw routes.
use frob_lie::frames::*;
use frob_lie::{Quat, Se3, So3, Twist, Vec3, Wrench};
use fs_math::det;
use fs_rand::StreamKey;
use std::{
    io::{self, Write},
    mem::{align_of, size_of},
    sync::OnceLock,
};

enum Base {}
enum Link {}
enum Tool {}
impl Frame for Base {}
impl Frame for Link {}
impl Frame for Tool {}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

#[test]
fn wrappers_are_zero_cost() {
    fn layout<T, U>() {
        assert_eq!(
            (size_of::<T>(), align_of::<T>()),
            (size_of::<U>(), align_of::<U>())
        );
    }
    layout::<Transform<Base, Link>, Se3>();
    layout::<TwistMap<Base, Link>, Se3>();
    layout::<WrenchPushforward<Base, Link>, Se3>();
    layout::<WrenchPullback<Base, Link>, Se3>();
    layout::<TwistIn<Link>, Twist>();
    layout::<WrenchIn<Base>, Wrench>();
    layout::<PointIn<Tool>, Vec3>();
}

fn two_link() -> (ScrewJacobian<Base>, PointIn<Base>, ForceIn<Base>) {
    let axis = v(0., 0., 1.);
    let screws = ScrewJacobian::new(vec![
        TwistIn::new(Twist::new(axis, Vec3::default())),
        TwistIn::new(Twist::new(axis, v(0., -0.4, 0.))),
    ])
    .unwrap();
    (
        screws,
        PointIn::new(v(0.4, 0.3, 0.)),
        ForceIn::new(v(10., 0., 0.)),
    )
}

#[test]
fn planar_2r_torques_and_power() {
    // Exact integer numerators. Lengths and rates are tenths, so
    // velocities and both powers have denominator 100.
    let (l1, l2, fx, fy, d1, d2) = (4_i64, 3_i64, 10_i64, 0_i64, 2_i64, -1_i64);
    let (vx, vy) = (-l2 * (d1 + d2), l1 * d1);
    let tau = [-l2 * fx + l1 * fy, -l2 * fx];
    assert_eq!(tau, [-3 * 10, -3 * 10]);
    assert_eq!((vx, vy), (-3, 8));
    assert_eq!(fx * vx + fy * vy, -30);
    assert_eq!(tau[0] * d1 + tau[1] * d2, -30);
    let (s, p, f) = two_link();
    let j = s.at(p).unwrap();
    assert_eq!(j.columns()[0].raw(), v(-0.3, 0.4, 0.));
    assert_eq!(j.columns()[1].raw(), v(-0.3, 0., 0.));
    let load = f.at(p);
    let a = s.transpose_apply(load).unwrap();
    let b = j.transpose_apply(f).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.as_slice(), [-3., -3.]);
    let rates = [0.2, -0.1];
    let linear = j.apply(&rates).unwrap();
    let motion = s.apply(&rates).unwrap();
    let at_tool = motion.at(p).raw();
    let u = linear.raw();
    for value in [u, at_tool] {
        assert!(ulps(value.x, -0.03, 0.) <= 4.);
        assert!(ulps(value.y, 0.08, 0.) <= 4.);
        assert_eq!(value.z, 0.);
    }
    let point = f.power(linear).value();
    let screw = pair(load, motion).value();
    let joint = a.power(&rates).unwrap().value();
    for value in [point, screw, joint] {
        assert!(ulps(value, -0.3, 0.) <= 4.);
    }
    writeln!(
        io::stdout().lock(),
        "planar_2r tau1={} tau2={} vx={} vy={} point={point} screw={screw} joint={joint}",
        a.as_slice()[0],
        a.as_slice()[1],
        u.x,
        u.y
    )
    .unwrap();
}

#[test]
fn planar_2r_lower_rows_shortcut_is_wrong() {
    let (s, p, f) = two_link();
    let shortcut = s
        .columns()
        .iter()
        .map(|x| f.raw().dot(x.raw().linear))
        .collect::<Vec<_>>();
    assert_eq!(shortcut, [0., 0.]);
    let actual = if frob_core::planted!(frob_lie::planted::CATALOG, "cx-117") {
        shortcut
    } else {
        s.at(p)
            .unwrap()
            .transpose_apply(f)
            .unwrap()
            .as_slice()
            .to_vec()
    };
    assert_eq!(
        actual,
        [-3., -3.],
        "BD-047:cx-117 missing angular contribution"
    );
}

#[test]
fn wrench_pushforward_hand_check() {
    let g = Transform::<Base, Tool>::new(Se3::from_parts(So3::identity(), v(1., 0., 0.)).unwrap());
    let w = Wrench::new(Vec3::default(), v(0., 0., 1.));
    let actual = if frob_core::planted!(frob_lie::planted::CATALOG, "cx-099") {
        let y = g
            .twist_map()
            .apply(TwistIn::new(Twist::new(w.torque, w.force)))
            .raw();
        Wrench::new(y.angular, y.linear)
    } else {
        g.wrench_pushforward().apply(WrenchIn::new(w)).raw()
    };
    assert_eq!(
        actual.torque,
        v(0., -1., 0.),
        "BD-047:cx-099 lost moment arm"
    );
    assert_eq!(actual.force, w.force);
    let point = g.act(PointIn::new(Vec3::default())).unwrap();
    assert_eq!(point.raw(), v(1., 0., 0.));
    assert_eq!(ForceIn::new(w.force).at(point).raw(), actual);
}

#[test]
fn reject_truncated_rates_and_nonfinite_inputs() {
    let (s, p, f) = two_link();
    let j = s.at(p).unwrap();
    for values in [&[0.][..], &[1., 2., 3.][..]] {
        let e = FrameError::JointCount {
            expected: 2,
            found: values.len(),
        };
        assert_eq!(s.apply(values), Err(e));
        assert_eq!(j.apply(values), Err(e));
        assert_eq!(j.transpose_apply(f).unwrap().power(values), Err(e));
    }
    assert_eq!(j.apply(&[1., f64::NAN]), Err(FrameError::NonFinite));
    assert_eq!(s.apply(&[f64::MAX, f64::MAX]), Err(FrameError::NonFinite));
    assert_eq!(
        j.transpose_apply(ForceIn::new(v(f64::INFINITY, 0., 0.))),
        Err(FrameError::NonFinite)
    );
    assert!(s.at(PointIn::new(v(0., f64::NAN, 0.))).is_err());
}

#[test]
fn tagged_frames_checked() {
    let a = FrameTag(0);
    let b = FrameTag(1);
    let c = FrameTag(2);
    let g = TaggedTransform {
        a,
        b,
        motor: pose(31, 17),
    };
    let mismatch = FrameMismatch {
        expected: b,
        found: c,
    };
    assert_eq!(
        g.compose_checked(TaggedTransform { a: c, b, ..g }),
        Err(mismatch)
    );
    assert_eq!(g.act(c.with(Vec3::default())), Err(mismatch));
    assert_eq!(g.twist(c.with(Twist::zero())), Err(mismatch));
    let w = Wrench::new(v(1., 2., 3.), v(-1., 2., 0.));
    assert_eq!(g.pushforward(c.with(w)), Err(mismatch));
    assert_eq!(
        g.pullback(c.with(w)),
        Err(FrameMismatch {
            expected: a,
            found: c
        })
    );
    let static_g = Transform::<Base, Tool>::new(g.motor);
    let u = g.pushforward(b.with(w)).unwrap();
    assert_eq!(
        u,
        a.with(static_g.wrench_pushforward().apply(WrenchIn::new(w)).raw())
    );
    assert_eq!(
        g.pullback(u).unwrap(),
        b.with(
            static_g
                .wrench_pullback()
                .apply(WrenchIn::new(u.value))
                .unwrap()
                .raw()
        )
    );
    let mut raw = Se3::identity();
    let mut chain = TaggedTransform {
        a,
        b: a,
        motor: raw,
    };
    for i in 0..50 {
        let next = pose(i, 29);
        raw = raw.compose(next).unwrap();
        chain = chain
            .compose_checked(TaggedTransform {
                a: FrameTag(i),
                b: FrameTag(i + 1),
                motor: next,
            })
            .unwrap();
    }
    assert_eq!((chain.a, chain.b), (a, FrameTag(50)));
    assert_eq!(
        raw.as_motor().0.0.map(f64::to_bits),
        chain.motor.as_motor().0.0.map(f64::to_bits)
    );
}

#[test]
fn long_opposing_arms_preserve_the_remaining_offset() {
    let rotation = So3::try_from_quat(Quat {
        w: 0.5,
        x: -0.5,
        y: 0.5,
        z: 0.5,
    })
    .unwrap();
    let p = v(8.3e5, -3.1e5, 4.2e5);
    let g = Transform::<Base, Link>::new(Se3::from_parts(rotation, p).unwrap());
    for delta in [Vec3::default(), v(0.125, 0.5, -0.25)] {
        let h = Transform::<Link, Tool>::new(
            Se3::from_parts(
                rotation.inverse(),
                rotation.inverse().rotate(delta - p).unwrap(),
            )
            .unwrap(),
        );
        let product = g.compose(h).unwrap();
        let a = FrameTag(13);
        let b = FrameTag(21);
        let tagged = TaggedTransform {
            a,
            b,
            motor: g.raw(),
        }
        .compose_checked(TaggedTransform {
            a: b,
            b: FrameTag(34),
            motor: h.raw(),
        })
        .unwrap();
        assert_eq!(tagged.motor, product.raw());
        assert_eq!(product.raw().translation(), delta);
        assert_eq!(product.raw().rotation(), So3::identity());
    }

    // Include non-dyadic rotations and cancellation at different scales.
    for i in 21..149 {
        let r = pose(i, 117).rotation();
        let g = Transform::<Base, Link>::new(Se3::from_parts(r, p).unwrap());
        let closed = g.compose(g.inverse().unwrap()).unwrap().raw();
        assert!(ulps(arm(closed), 0., 1. + arm(g.raw())) <= 64.);
        let d = v(0.125, -0.5, 0.25);
        let h = Transform::<Link, Tool>::new(
            Se3::from_parts(r.inverse(), r.inverse().rotate(d - p).unwrap()).unwrap(),
        );
        let remainder = g.compose(h).unwrap().raw().translation();
        assert!(ulps((remainder - d).norm(), 0., 1. + arm(g.raw())) <= 64.);
    }
}

// A separate addressed Philox stream per pose. The exact rotations include
// identity, coordinate half-turns, signed zeroes and both quaternion signs.
fn pose(i: u32, seed: u64) -> Se3 {
    let mut rng = StreamKey {
        seed,
        kernel: u32::from_le_bytes(*b"FRAM"),
        tile: i,
    }
    .stream();
    let q = match i {
        0..=2 => [1., 0., 0., 0.],
        3..=8 => {
            let mut q = [-0.; 4];
            q[((i - 3) / 2 + 1) as usize] = if i.is_multiple_of(2) { 1. } else { -1. };
            q
        }
        9 => [0., 1., 1., 1.],
        10..=12 => {
            let t = [2_f64.powi(-26), 2_f64.powi(-40), 2_f64.powi(-52)][(i - 10) as usize];
            [det::cos(t / 2.), det::sin(t / 2.), 0., 0.]
        }
        13..=20 => {
            let gap = 2_f64.powi(-[4, 10, 20, 30][((i - 13) / 2) as usize]);
            let angle = std::f64::consts::PI + if i.is_multiple_of(2) { gap } else { -gap };
            [det::cos(angle / 2.), 0., det::sin(angle / 2.), 0.]
        }
        _ => std::array::from_fn(|_| rng.next_normal()),
    };
    let norm = det::sqrt(q.iter().map(|x| x * x).sum());
    let [w, x, y, z] = q.map(|c| c / norm);
    let rotation = So3::try_from_quat(Quat { w, x, y, z }).unwrap();
    let p = match i {
        0 => Vec3::default(),
        1 => v(1e6, 0., 0.),
        2 => v(0., 33., 0.),
        _ => {
            let direction = v(rng.next_normal(), rng.next_normal(), rng.next_normal());
            direction.scale(det::exp((2. * rng.next_f64() - 1.) * det::ln(1e6)) / direction.norm())
        }
    };
    Se3::from_parts(rotation, p).unwrap()
}

fn ulps(lhs: f64, rhs: f64, floor: f64) -> f64 {
    assert!(lhs.is_finite() && rhs.is_finite() && floor.is_finite());
    let s = lhs.abs().max(rhs.abs()).max(floor);
    (lhs - rhs).abs() / (s.next_up() - s)
}

fn arm(g: Se3) -> f64 {
    let p = g.translation();
    p.x.abs().max(p.y.abs()).max(p.z.abs())
}

const LAWS: [&str; 4] = [
    "pairing_invariant",
    "pushforward_pullback_inverse",
    "twist_map_functor",
    "transform_loop_identity",
];

// One trajectory through the production kernels, with separate maxima
// for the four laws. For cancellations use the same input scales as C-02.
fn run_law(which: usize) {
    static PEAKS: OnceLock<([f64; 4], u32, u64)> = OnceLock::new();
    let (peaks,n,seed)=PEAKS.get_or_init(||{
        let n=std::env::var("MARROW_LAW_CASES").map_or(1_000_000,|s|s.parse::<u32>().unwrap());
        assert!((21..=1_000_000).contains(&n));
        let seed=std::env::var("FROB_TEST_SEED").map_or(0,|s|s.parse::<u64>().unwrap());
        let mut peaks=[0.0_f64;4];
        for i in 0..n{
            let g=Transform::<Base,Link>::new(pose(i,seed));
            let h=Transform::<Link,Tool>::new(pose(i+3,seed^0x8e33));
            let mut rng=StreamKey{seed,kernel:u32::from_le_bytes(*b"LOAD"),tile:i}.stream();
            let mut draw=||v(2.*rng.next_f64()-1.,2.*rng.next_f64()-1.,2.*rng.next_f64()-1.);
            let x=TwistIn::<Tool>::new(Twist::new(draw(),draw()));
            let w=WrenchIn::<Tool>::new(Wrench::new(draw(),draw()));
            let gh=(g*h).unwrap();
            let v0=h.twist_map().apply(x);
            let w0=h.wrench_pushforward().apply(w);
            let recovered=h.wrench_pullback().apply(w0).unwrap();
            let mut check=|law:usize,a:f64,b:f64,s:f64|{
                let d=ulps(a,b,s);
                assert!(d<=64.,"{} seed={seed} case={i} ulp={d} lhs={a} rhs={b} floor={s} g={g:?} h={h:?} x={x:?} w={w:?}",LAWS[law]);
                peaks[law]=peaks[law].max(d);
            };
            let scale=1.+arm(h.raw());
            check(0,pair(w0,v0).value(),pair(w,x).value(),scale);
            for (got,want) in recovered.raw().to_array().into_iter().zip(w.raw().to_array()){
                check(1,got,want,scale);
            }
            let scale=scale+arm(g.raw());
            let direct=gh.twist_map().apply(x).raw();
            let staged=g.twist_map().apply(v0).raw();
            for (got,want) in direct.to_array().into_iter().zip(staged.to_array()){
                check(2,got,want,scale);
            }
            let closed=(gh*gh.inverse().unwrap()).unwrap().raw();
            for (j,value) in closed.rotation().matrix().m.into_iter().enumerate(){
                check(3,value,if j%4==0{1.}else{0.},1.);
            }
            check(3,arm(closed),0.,scale);
        }
        (peaks,n,seed)
    });
    writeln!(
        io::stdout().lock(),
        "frame_law id={} cases={n} boundary=21 seed={seed} worst_ulp={} tol=64",
        LAWS[which],
        peaks[which]
    )
    .unwrap();
}

#[test]
fn pairing_invariant() {
    run_law(0)
}
#[test]
fn pushforward_pullback_inverse() {
    run_law(1)
}
#[test]
fn twist_map_functor() {
    run_law(2)
}
#[test]
fn transform_loop_identity() {
    run_law(3)
}
