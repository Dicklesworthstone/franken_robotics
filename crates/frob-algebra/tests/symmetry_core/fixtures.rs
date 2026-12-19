use super::*;

pub fn q(v: i64) -> Q {
    v.into()
}

pub fn body<T: Clone>(parent: Option<usize>, tag: &[u8], zero: T, one: T) -> BodyRec<T> {
    let digest = hash_blob(tag);
    let inertia = from_fn(|r| from_fn(|c| if r == c { one.clone() } else { zero.clone() }));
    BodyRec {
        parent,
        cards: Cards {
            region: digest,
            fill: digest,
            material: digest,
            contact: digest,
            interface: digest,
        },
        inertia,
        directions: vec![],
        axial: false,
    }
}

fn coordinate(axis: usize, sign: i64, active: bool) -> Coordinate<Q> {
    Coordinate {
        screw: Screw {
            angular: from_fn(|i| q(if i == axis { sign } else { 0 })),
            linear: [0; 3].map(q),
        },
        limits: [-1, 1].map(q),
        drive: active.then(|| Drive {
            kind: hash_blob(b"gear"),
            actuator: hash_blob(b"motor"),
            ratio: q(17),
            orientation: 1,
        }),
    }
}

pub fn shift<F: Geometry>(f: &mut F, point: Vector<F::Element>) -> Iso<F::Element> {
    let identity = Iso::identity(f);
    Iso::new(f, identity.linear().clone(), point).unwrap()
}

pub fn diagonal(signs: [i64; 3]) -> Iso<Q> {
    Iso::new(
        &mut Budget::default(),
        from_fn(|i| from_fn(|j| q(if i == j { signs[i] } else { 0 }))),
        [0; 3].map(q),
    )
    .unwrap()
}

pub fn empty<F: Geometry>(f: &F) -> SymmetryInput<F::Element> {
    let mut root = body(None, b"torso", f.zero(), f.one());
    root.directions.push([f.zero(), f.zero(), f.one()]);
    SymmetryInput {
        bodies: vec![root],
        joints: vec![],
        bus: BTreeSet::new(),
        constraints: BTreeSet::new(),
        reference: vec![Iso::identity(f)],
        principal_frame: Iso::identity(f),
        constructors: vec![],
        base: Base::Free,
        source: Source::Exact,
    }
}

pub fn legs(quad: bool, mirrored: bool) -> SymmetryInput<Q> {
    let mut f = Budget::default();
    let mut t = empty(&f);
    let xs = if quad {
        vec![3, -3]
    } else {
        t.bodies[0].directions.push([1, 0, 0].map(q));
        vec![0]
    };
    for x in xs {
        for y in [2, -2] {
            let mount = [x, y, 0].map(q);
            let child = t.bodies.len();
            t.bodies.push(body(Some(0), b"leg", q(0), q(1)));
            t.reference.push(shift(&mut f, mount.clone()));
            let mut basis = vec![];
            for axis in 0..3 {
                // The sagittal mirror preserves +y. A forward/back
                // change uses a reversed knee convention so that the
                // asymmetric range still permits a physical reflection.
                let sign = if (axis == 1 && x < 0) || (axis != 1 && mirrored && y < 0) {
                    -1
                } else {
                    1
                };
                let mut c = coordinate(axis, sign, true);
                if axis == 1 {
                    c.limits = [-1, 2].map(q)
                }
                let pose = shift(&mut f, mount.clone());
                c.screw = transform_screw(&mut f, &pose, &c.screw).unwrap();
                basis.push(c);
            }
            t.joints.push(JointRec {
                child,
                class: hash_blob(b"ball"),
                pitch: q(0),
                mount,
                basis,
            });
            t.bus.insert((0, child));
        }
    }
    t
}

pub fn chain(n: usize, root: usize) -> SymmetryInput<Q> {
    let mut f = Budget::default();
    let mut t = empty(&f);
    t.bodies.clear();
    t.reference.clear();
    // Every station has the same up mark. Pitch-free joints lie exactly
    // half way between neighbours, independently of the directed root.
    for i in 0..n {
        let parent = if i < root {
            Some(i + 1)
        } else if i > root {
            Some(i - 1)
        } else {
            None
        };
        let mut b = body(parent, b"cart", q(0), q(1));
        b.directions.push([0, 0, 1].map(q));
        t.bodies.push(b);
        t.reference
            .push(shift(&mut f, [2 * i as i64 + 1 - n as i64, 0, 0].map(q)));
    }
    for i in 0..n - 1 {
        let child = if i < root { i } else { i + 1 };
        let mount = [if i < root { -1 } else { 1 }, 0, 0].map(q);
        let mut c = coordinate(2, 1, false);
        let pose = shift(&mut f, mount.clone());
        c.screw = transform_screw(&mut f, &pose, &c.screw).unwrap();
        t.joints.push(JointRec {
            child,
            class: hash_blob(b"revolute"),
            pitch: q(0),
            mount,
            basis: vec![c],
        });
        t.bus.insert((i, i + 1));
    }
    t
}

pub fn radial<const M: u32>(
    n: u32,
    handed: bool,
    f: &mut CyclotomicField<M>,
) -> SymmetryInput<Cyclotomic<M>> {
    let mut tree = empty(f);
    let z = f.zero();
    let one = f.one();
    let p = f.rotation_z(n).unwrap();
    let turn = Iso::new(f, p, from_fn(|_| z.clone())).unwrap();
    let mut pose = Iso::identity(f);
    for child in 1..=n as usize {
        let mut b = body(Some(0), b"leg", z.clone(), one.clone());
        b.directions.push([one.clone(), z.clone(), z.clone()]);
        if handed {
            b.directions.push([z.clone(), one.clone(), z.clone()])
        }
        let mount = pose.polar(f, &b.directions[0]).unwrap();
        tree.bodies.push(b);
        let axis = [z.clone(), z.clone(), one.clone()];
        let screw = Screw {
            angular: axis,
            linear: from_fn(|_| z.clone()),
        };
        let translation = shift(f, mount.clone());
        let screw = transform_screw(f, &translation, &screw).unwrap();
        let lo = f.sub(&z, &one).unwrap();
        tree.joints.push(JointRec {
            child,
            class: hash_blob(b"yaw"),
            pitch: z.clone(),
            mount: mount.clone(),
            basis: vec![Coordinate {
                screw,
                limits: [lo, one.clone()],
                drive: None,
            }],
        });
        tree.reference.push(translation.compose(f, &pose).unwrap());
        pose = turn.compose(f, &pose).unwrap();
    }
    assert_eq!(pose, Iso::identity(f));
    tree
}
