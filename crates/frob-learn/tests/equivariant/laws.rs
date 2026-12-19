use super::{GROUPS, fixtures::*};
use frob_algebra::FiniteGroup;
use frob_control::symmetry::fixtures::{LatchEvent, latch_mirror};
use frob_core::addr::{WorldAddr, block};
use frob_core::streams::{ACTION_SAMPLING, key};
use frob_learn::policy::equivariant::{Architecture, Error};
use std::io::{self, Write};

const N: u32 = 100_000;

// At each observation compare every independent marginal and one
// mixed projection. The DKW triangle bound for two independent empirical
// CDFs of size n is 4 exp(-n D²/2). Taking the maximum only at fixed bin
// edges is conservative and avoids allocating millions of samples.
const BINS: usize = 257;
type Histogram = [i32; BINS];

fn bin(value: f64) -> usize {
    assert!(value.is_finite());
    ((value * 32. + 128.).floor().clamp(0., 256.)) as usize
}

fn observe(hist: &mut [Histogram], values: &[f64], direction: i32) {
    let mut sum = 0.;
    for (bins, &x) in hist.iter_mut().zip(values) {
        bins[bin(x)] += direction;
        sum += x;
    }
    hist[values.len()][bin(sum / (values.len() as f64).sqrt())] += direction;
}

fn statistic(hist: &[Histogram]) -> f64 {
    let mut largest = 0;
    for bins in hist {
        let mut count = 0_i32;
        for x in bins {
            count += x;
            largest = largest.max(count.abs());
        }
        assert_eq!(count, 0);
    }
    f64::from(largest) / f64::from(N)
}

fn bound(num_tests: usize) -> f64 {
    let alpha = 0.01 / (20 * num_tests) as f64;
    (2. * (4. / alpha).ln() / f64::from(N)).sqrt()
}

#[test]
fn equiv_in_law_two_sample() {
    for group in GROUPS {
        let obs = fixture(group);
        let shape = net(&obs, &[4, 3]);
        let model = shape
            .expand(&vector(shape.manifest().free_parameters, 8))
            .unwrap();
        let ids = obs.elements().elements();
        let mut worst = 0.0_f64;
        let mut saturated = [0_u64; 2];
        for j in 0..20_u32 {
            let g = ids[1 + (j as usize % (ids.len() - 1))];
            let (p, u) = obs.channels(g).unwrap();
            let limits = axes(u.perm.len());
            let x = vector(p.perm.len(), u64::from(j) + 127);
            let first = model.policy(&x).unwrap();
            let second = model.policy(&act(p, &x)).unwrap();
            let a = WorldAddr::recorded(171, j, 0);
            let b = WorldAddr::recorded(171, j, 1);
            let mut hist = vec![[0; BINS]; u.perm.len() + 1];
            let mut transformed = vec![0.; u.perm.len()];
            for tick in 0..u64::from(N) {
                let sample_a = first.sample(a, tick).unwrap();
                let sample_b = second.sample(b, tick).unwrap();
                for (src, &dst) in u.perm.iter().enumerate() {
                    let sign = f64::from(u.signs[src]);
                    transformed[dst] = sign * sample_a.latent[src];
                    let clamp = |x: f64| x.clamp(limits[dst].lower, limits[dst].upper);
                    assert_eq!(sign * sample_a.limited[src], clamp(transformed[dst]));
                    assert_eq!(sample_b.limited[dst], clamp(sample_b.latent[dst]));
                    saturated[0] += u64::from(sample_a.latent[src] != sample_a.limited[src]);
                    saturated[1] += u64::from(sample_b.latent[dst] != sample_b.limited[dst]);
                }
                observe(&mut hist, &transformed, 1);
                observe(&mut hist, &sample_b.latent, -1);
            }
            let distance = statistic(&hist);
            worst = worst.max(distance);
            assert!(
                distance < bound(hist.len()),
                "{group:?} g={g} case={j} D={distance}"
            );
        }
        assert!(saturated.into_iter().all(|n| n > 0));
        writeln!(io::stdout().lock(),
            "in_law group={group:?} observations=20 draws_per_sample={N} saturated={saturated:?} worst_D={worst} threshold={}",
            bound(obs.key().actuators.len() + 1)
        ).unwrap();
    }
}

#[test]
fn log_std_shared_within_orbits() {
    let obs = fixture(FiniteGroup::C2);
    let shape = net(&obs, &[3]);
    let model = shape
        .expand(&vec![0.; shape.manifest().free_parameters])
        .unwrap();
    let law = model.policy(&[0., 0.]).unwrap();
    assert_eq!(shape.log_sigmas(), [0.32_f64.ln()]);
    assert_eq!(law.log_sigma(0), law.log_sigma(1));
    let mut invalid = axes(2);
    invalid[1].sigma *= 2.;
    assert!(matches!(
        Architecture::new(&obs, &obs, &invalid, &[3]),
        Err(Error::ActionLaw { .. })
    ));
    // Deliberately ignore admission, doubling just one scale. The
    // reflected and direct laws now disagree in the very same CDF test.
    let mut hist = [[0; BINS]; 3];
    let mut tied = [[0; BINS]; 3];
    for tick in 0..u64::from(N) {
        let a = law.sample(WorldAddr::recorded(81, 1, 0), tick).unwrap();
        let b = law.sample(WorldAddr::recorded(81, 1, 1), tick).unwrap();
        observe(&mut hist, &[2. * a.latent[1], a.latent[0]], 1);
        observe(&mut hist, &[b.latent[0], 2. * b.latent[1]], -1);
        observe(&mut tied, &[a.latent[0], a.latent[0]], 1);
        observe(&mut tied, &b.latent, -1);
    }
    assert!(statistic(&hist) > bound(hist.len()));
    assert!(statistic(&tied) > bound(tied.len()));
}

#[test]
fn equiv_fixed_point_keeps_randomness() {
    for group in GROUPS {
        let obs = fixture(group);
        let shape = net(&obs, &[5]);
        let model = shape
            .expand(&vector(shape.manifest().free_parameters, 612))
            .unwrap();
        let g = obs.elements().elements()[1];
        let (p, u) = obs.channels(g).unwrap();
        let law = model.policy(&vec![0.; p.perm.len()]).unwrap();
        assert!(defect(law.mean(), &act(u, law.mean())) < 1e-14);
        let mut different = 0;
        for tick in 0..1000 {
            let world = WorldAddr::recorded(7, 0, 0);
            let draw = law.sample(world, tick).unwrap();
            assert_eq!(draw, law.sample(world, tick).unwrap());
            different += u32::from(defect(&draw.latent, &act(u, &draw.latent)) > 1e-12);
        }
        assert_eq!(different, 1000);
    }
}

#[test]
fn two_latch_stochastic_passes_tied_deterministic_fails() {
    let obs = fixture(FiniteGroup::C2);
    assert_eq!(&latch_mirror().unwrap(), obs.channels(1).unwrap().1);
    // One regular pair makes the final sum order-independent even
    // before rounding to binary latch commands.
    let shape = net(&obs, &[1]);
    let model = shape
        .expand(&vector(shape.manifest().free_parameters, 439))
        .unwrap();
    let head = model.policy(&[0.; 2]).unwrap();
    // A binary interlock compares the two latent requests. Equal
    // requests leave both latches open. No index wins a tie.
    let race = |x: &[f64]| [x[0] > x[1], x[1] > x[0]];
    let world = WorldAddr::recorded(13, 0, 0);
    let deterministic = LatchEvent {
        world,
        command: race(head.mean()),
        draws: vec![],
    };
    assert!(!deterministic.success());
    let mut left = 0;
    for tick in 0..u64::from(N) {
        let draw = head.sample(world, tick).unwrap();
        let address = key::by_engine(world, ACTION_SAMPLING, 0, tick).unwrap();
        let draws = (0..2)
            .map(|i| {
                let p = address.part(i).unwrap();
                (p, block(p)[0])
            })
            .collect();
        let event = LatchEvent {
            world,
            command: race(&draw.latent),
            draws,
        };
        assert!(event.success());
        left += u32::from(event.command[0]);
        let tied = [draw.latent[0]; 2];
        assert_eq!(tied, act(obs.channels(1).unwrap().1, &tied).as_slice());
        assert_eq!(race(&tied), [false, false]);
    }
    assert!((f64::from(left) / f64::from(N) - 0.5).abs() < 0.01);
    writeln!(
        io::stdout().lock(),
        "two_latch draws={N} left={left} right={} rejected_class=tied-deterministic-only",
        N - left
    )
    .unwrap();
}
