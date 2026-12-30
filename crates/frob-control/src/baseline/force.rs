//! Contact forces that carry a wanted load (RC2-14, step 4).
//!
//! Each foot can push within its friction cone and only up. Among those forces, find the ones whose sum and moment come
//! closest to the wanted load, and which are small. This is a convex program in three numbers per foot; accelerated
//! projected gradients settle it, because the nearest point of a cone has a closed form.
use super::{cross, dot};
use frob_core::model::{Point, add};

const ROUNDS: usize = 400;
/// Cost of the forces themselves, against that of a missed load.
const SMALL: f64 = 1e-4;

/// A load on the body: force, and moment about the mass centre.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Load {
    pub force: Point,
    pub moment: Point,
}

/// The nearest force with an upward part and a sideways part of at most `friction` times that.
fn within_cone(f: Point, friction: f64) -> Point {
    let side = f[0].hypot(f[1]);
    if side <= friction * f[2] {
        return f;
    }
    // On the surface, or in the tip where even the surface is farther away.
    let up = (f[2] + friction * side) / (1. + friction * friction);
    if up <= 0. {
        return [0.; 3];
    }
    let share = friction * up / side;
    [f[0] * share, f[1] * share, up]
}

fn load_of(feet: &[Point], forces: &[Point]) -> Load {
    let mut sum = Load::default();
    for (&at, &f) in feet.iter().zip(forces) {
        sum.force = add(sum.force, f);
        sum.moment = add(sum.moment, cross(at, f));
    }
    sum
}

/// Forces of the ground on each foot. `feet` are measured from the mass centre and `length` weighs moments against
/// forces.
pub fn share_load(feet: &[Point], want: Load, friction: f64, length: f64) -> Vec<Point> {
    let n = feet.len();
    if n == 0 {
        return Vec::new();
    }
    let moment = 1. / (length * length);
    // An upper bound of the curvature: the squared size of the map from forces to loads.
    let reach = feet.iter().map(|&p| 1. + dot(p, p) * moment).sum::<f64>();
    let step = 1. / (reach + SMALL);
    let mut now = vec![[0., 0., want.force[2] / n as f64]; n];
    let (mut ahead, mut t) = (now.clone(), 1_f64);
    for _ in 0..ROUNDS {
        let got = load_of(feet, &ahead);
        let miss: Point = std::array::from_fn(|i| got.force[i] - want.force[i]);
        let twist: Point = std::array::from_fn(|i| (got.moment[i] - want.moment[i]) * moment);
        let next: Vec<Point> = feet
            .iter()
            .zip(&ahead)
            .map(|(&p, &f)| {
                let lever = cross(twist, p); // the gradient of `twist . (p x f)` along `f`
                within_cone(
                    std::array::from_fn(|i| f[i] - step * (miss[i] + lever[i] + SMALL * f[i])),
                    friction,
                )
            })
            .collect();
        let s = (1. + 4_f64.mul_add(t * t, 1.).sqrt()) / 2.;
        ahead = next
            .iter()
            .zip(&now)
            .map(|(a, b)| std::array::from_fn(|i| a[i] + (t - 1.) / s * (a[i] - b[i])))
            .collect();
        (now, t) = (next, s);
    }
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: [Point; 4] = [
        [0.2, 0.1, -0.3],
        [0.2, -0.1, -0.3],
        [-0.2, 0.1, -0.3],
        [-0.2, -0.1, -0.3],
    ];

    /// By symmetry each foot of a square stance carries a quarter, and a moment about y shifts it by `M / (4 a)`.
    #[test]
    fn a_symmetric_stance_is_shared_as_by_hand() {
        let want = Load {
            force: [0., 0., 80.],
            moment: [0.; 3],
        };
        for f in share_load(&SQUARE, want, 0.6, 0.3) {
            assert!(
                (f[2] - 20.).abs() < 0.01 && f[0].abs() < 0.01 && f[1].abs() < 0.01,
                "{f:?}"
            );
        }
        let want = Load {
            force: [0., 0., 80.],
            moment: [0., 4., 0.],
        };
        let f = share_load(&SQUARE, want, 0.6, 0.3);
        assert!(
            (f[0][2] - 15.).abs() < 0.05 && (f[2][2] - 25.).abs() < 0.05,
            "{f:?}"
        );
    }

    #[test]
    fn no_foot_pulls_and_none_leaves_its_cone() {
        let want = Load {
            force: [60., 0., 40.],
            moment: [5., -30., 2.],
        };
        for f in share_load(&SQUARE, want, 0.5, 0.3) {
            assert!(f[2] >= 0. && f[0].hypot(f[1]) <= 0.5 * f[2] + 1e-9, "{f:?}");
        }
    }

    #[test]
    fn the_nearest_point_of_a_cone() {
        assert_eq!(within_cone([0.1, 0., 1.], 0.5), [0.1, 0., 1.]);
        assert_eq!(within_cone([0.1, 0., -1.], 0.5), [0.; 3]);
        let [x, _, z] = within_cone([1., 0., 1.], 0.5);
        assert!((x - 0.6).abs() < 1e-12 && (z - 1.2).abs() < 1e-12);
        // What is left points straight away from the surface.
        assert!(((1. - x) * 0.5 + (1. - z)).abs() < 1e-12);
    }
}
