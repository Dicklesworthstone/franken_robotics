//! The floor as a walker is told about it: level pieces that change height along one direction, as a staircase does.
//!
//! The controller does not measure the floor. Whoever builds the world hands it over, and an answer that rests on it says
//! `terrain: known`.

/// Level pieces of floor, one after the other.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ground {
    /// Distances are counted from here, along `along`, a unit vector in the floor.
    pub from: [f64; 2],
    pub along: [f64; 2],
    /// Where the floor changes its height, in this order, and its height from there on. In front of the first edge it
    /// is 0, the height of the floor on which the robot stands at the start.
    pub edges: Vec<(f64, f64)>,
    /// A foot is set down at least this far from an edge. Not less than the radius of the foot.
    pub margin_m: f64,
}

impl Ground {
    fn distance(&self, at: [f64; 2]) -> f64 {
        (at[0] - self.from[0]) * self.along[0] + (at[1] - self.from[1]) * self.along[1]
    }

    /// The level pieces that reach into `low..=high`, as start, end and height.
    fn pieces(&self, low: f64, high: f64) -> impl Iterator<Item = (f64, f64, f64)> + '_ {
        let start = |i: usize| {
            i.checked_sub(1)
                .map_or((f64::NEG_INFINITY, 0.), |k| self.edges[k])
        };
        (0..=self.edges.len()).filter_map(move |i| {
            let (begin, height) = start(i);
            let end = self.edges.get(i).map_or(f64::INFINITY, |e| e.0);
            (begin <= high && end > low).then_some((begin, end, height))
        })
    }

    #[must_use]
    pub fn height(&self, at: [f64; 2]) -> f64 {
        let d = self.distance(at);
        self.pieces(d, d).last().map_or(0., |p| p.2)
    }

    /// The height on which something at height `z` stands. Next to an edge that is the nearer of the two.
    #[must_use]
    pub fn height_near(&self, at: [f64; 2], z: f64) -> f64 {
        let d = self.distance(at);
        self.pieces(d - self.margin_m, d + self.margin_m)
            .map(|p| p.2)
            .min_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs()))
            .unwrap_or(0.)
    }

    /// The greatest height between two places.
    #[must_use]
    pub fn highest_between(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        let (a, b) = (self.distance(a), self.distance(b));
        self.pieces(a.min(b), a.max(b))
            .map(|p| p.2)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// `at`, moved along the path until it is `margin_m` away from every edge. On a piece too narrow for that it is the
    /// middle.
    #[must_use]
    pub fn beside_edges(&self, at: [f64; 2]) -> [f64; 2] {
        let d = self.distance(at);
        let best = self
            .pieces(d - self.margin_m, d + self.margin_m)
            .map(|(begin, end, _)| {
                if end - begin < 2. * self.margin_m {
                    (begin + end) / 2.
                } else {
                    d.clamp(begin + self.margin_m, end - self.margin_m)
                }
            })
            .min_by(|a, b| (a - d).abs().total_cmp(&(b - d).abs()))
            .unwrap_or(d);
        std::array::from_fn(|i| at[i] + (best - d) * self.along[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two steps up and one down, along the diagonal.
    fn steps() -> Ground {
        let r = std::f64::consts::FRAC_1_SQRT_2;
        Ground {
            from: [1., 1.],
            along: [r, r],
            edges: vec![(0.5, 0.1), (0.8, 0.2), (0.84, 0.05)],
            margin_m: 0.03,
        }
    }

    fn at(d: f64) -> [f64; 2] {
        let r = std::f64::consts::FRAC_1_SQRT_2;
        // Off the path: the distance counts along it only.
        [1. + d * r - 0.3 * r, 1. + d * r + 0.3 * r]
    }

    #[test]
    fn heights_follow_the_pieces() {
        let g = steps();
        for (d, height) in [
            (-4., 0.),
            (0.49, 0.),
            (0.51, 0.1),
            (0.81, 0.2),
            (0.85, 0.05),
            (9., 0.05),
        ] {
            assert_eq!(g.height(at(d)), height, "{d}");
        }
        assert_eq!(g.height_near(at(0.49), 0.09), 0.1);
        assert_eq!(g.height_near(at(0.49), 0.02), 0.);
        // Farther from the edge than a foot is wide there is nothing to choose.
        assert_eq!(g.height_near(at(0.4), 0.09), 0.);
        assert_eq!(g.highest_between(at(0.4), at(0.9)), 0.2);
        assert_eq!(g.highest_between(at(0.9), at(0.4)), 0.2);
        assert_eq!(g.highest_between(at(0.1), at(0.4)), 0.);
        assert_eq!(Ground::default().height([3., -2.]), 0.);
        assert_eq!(Ground::default().beside_edges([3., -2.]), [3., -2.]);
    }

    #[test]
    fn feet_keep_away_from_edges() {
        let g = steps();
        for (d, want) in [
            (0.2, 0.2),
            (0.48, 0.47),
            (0.505, 0.53),
            (0.76, 0.76),
            (0.79, 0.77),
            // 40 mm are too narrow for 30 mm on both sides.
            (0.815, 0.82),
            (0.86, 0.87),
        ] {
            let moved = g.beside_edges(at(d));
            assert!((g.distance(moved) - want).abs() < 1e-12, "{d}: {moved:?}");
            // Only along the path.
            let across = |p: [f64; 2]| p[0] - p[1];
            assert!((across(moved) - across(at(d))).abs() < 1e-12);
        }
    }
}
