//! How far along its path a body is, and how far beside it.

/// A body that came this near to the end of a piece and turns back has turned there.
const NEAR_M: f64 = 0.1;

/// A path that a body follows from its first point to its last.
#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    points: Vec<[f64; 2]>,
    /// Length of the path up to each point.
    gone: Vec<f64>,
    /// The piece the body was on last. It never goes back, so a path may cross itself.
    piece: usize,
    /// The farthest along that piece.
    farthest: f64,
}

/// Where a body is on its way, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Along the path; below zero before its first point.
    pub gone: f64,
    /// What is left up to the last point; below zero behind it.
    pub left: f64,
    /// Beside the path.
    pub error: f64,
}

impl Way {
    /// `None` for fewer than two points, or two equal ones in a row.
    #[must_use]
    pub fn new(points: Vec<[f64; 2]>) -> Option<Self> {
        let mut gone = vec![0.];
        for (i, pair) in points.windows(2).enumerate() {
            let length = distance(pair[0], pair[1]);
            if !(length.is_finite() && length > 0.) {
                return None;
            }
            gone.push(gone[i] + length);
        }
        (points.len() >= 2).then_some(Self {
            points,
            gone,
            piece: 0,
            farthest: f64::NEG_INFINITY,
        })
    }

    /// This far ahead.
    #[must_use]
    pub fn straight(length_m: f64) -> Option<Self> {
        Self::new(vec![[0., 0.], [length_m, 0.]])
    }

    #[must_use]
    pub fn points(&self) -> &[[f64; 2]] {
        &self.points
    }

    #[must_use]
    pub fn length_m(&self) -> f64 {
        self.gone[self.gone.len() - 1]
    }

    /// The place of a body at `at`, which must have come from the place before in small steps.
    pub fn follow(&mut self, at: [f64; 2]) -> Place {
        let last = self.points.len() - 2;
        let mut place = self.on(self.piece, at);
        while self.piece < last {
            self.farthest = self.farthest.max(place.0);
            let (next, end) = (self.on(self.piece + 1, at), self.gone[self.piece + 1]);
            let cuts = next.1 < place.1 && end - place.0 <= 2. * place.1;
            let is_back = place.0 < self.farthest && end - self.farthest <= NEAR_M;
            let turns = (place.0 >= end || is_back) && next.1 <= place.1 + 1e-9;
            if !cuts && !turns {
                break;
            }
            self.piece += 1;
            self.farthest = f64::NEG_INFINITY;
            place = next;
        }
        Place {
            gone: place.0,
            left: self.length_m() - place.0,
            error: place.1,
        }
    }

    /// Along the path and beside it, if the body belongs to this piece. Only the first and the last one go on beyond their
    /// outer ends.
    fn on(&self, piece: usize, at: [f64; 2]) -> (f64, f64) {
        let (a, b) = (self.points[piece], self.points[piece + 1]);
        let length = self.gone[piece + 1] - self.gone[piece];
        let along = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
        let by = [at[0] - a[0], at[1] - a[1]];
        let mut far = by[0] * along[0] + by[1] * along[1];
        if piece > 0 {
            far = far.max(0.);
        }
        if piece + 2 < self.points.len() {
            far = far.min(length);
        }
        let foot = [a[0] + far * along[0], a[1] + far * along[1]];
        (self.gone[piece] + far, distance(at, foot))
    }
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let [x, y] = [b[0] - a[0], b[1] - a[1]];
    (x * x + y * y).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(gone: f64, left: f64, error: f64) -> Place {
        Place { gone, left, error }
    }

    #[test]
    fn a_straight_way_goes_on_before_its_start_and_behind_its_goal() {
        let mut way = Way::straight(2.).unwrap();
        assert_eq!(way.follow([-0.5, 0.]), place(-0.5, 2.5, 0.));
        assert_eq!(way.follow([0.5, -0.25]), place(0.5, 1.5, 0.25));
        assert_eq!(way.follow([2.5, 0.]), place(2.5, -0.5, 0.));
        assert_eq!(Way::straight(0.), None);
        assert_eq!(Way::new(vec![[0., 0.]]), None);
    }

    #[test]
    fn a_way_that_comes_back_to_its_start_is_followed_in_order() {
        // Three metres ahead, four to the left, and five straight back.
        let mut way = Way::new(vec![[0., 0.], [3., 0.], [3., 4.], [0., 0.]]).unwrap();
        assert_eq!(way.length_m(), 12.);
        assert_eq!(way.follow([0., 0.]), place(0., 12., 0.));
        // Outside the corner the body is one from it, on both pieces.
        for (at, gone, error) in [
            ([1., 0.5], 1., 0.5),
            ([3., 0.], 3., 0.),
            ([3.5, 2.], 5., 0.5),
            ([3., 4.], 7., 0.),
            ([1.5, 2.], 9.5, 0.),
            ([0., 0.], 12., 0.),
            ([-0.6, -0.8], 13., 0.),
        ] {
            let got = way.follow(at);
            assert!((got.gone - gone).abs() < 1e-12, "{at:?} {got:?}");
            assert!((got.left - (12. - gone)).abs() < 1e-12, "{at:?} {got:?}");
            assert!((got.error - error).abs() < 1e-12, "{at:?} {got:?}");
        }
    }

    #[test]
    fn a_body_that_turns_back_just_before_the_end_is_on_its_way_home() {
        let mut way = Way::new(vec![[0., 0.], [2., 0.], [0., 0.]]).unwrap();
        for i in 0..=195 {
            let got = way.follow([f64::from(i) / 100., 0.05]);
            assert!((got.gone - f64::from(i) / 100.).abs() < 1e-12, "{got:?}");
        }
        for i in (0..195).rev() {
            let got = way.follow([f64::from(i) / 100., 0.05]);
            assert!((got.left - f64::from(i) / 100.).abs() < 1e-12, "{got:?}");
            assert!((got.error - 0.05).abs() < 1e-12);
        }
    }

    #[test]
    fn a_body_that_cuts_a_corner_goes_on_to_the_next_piece() {
        let mut way = Way::new(vec![[0., 0.], [2., 0.], [2., 2.]]).unwrap();
        for i in 0..=100 {
            let s = f64::from(i) / 100.;
            // Straight from (1, 0) to (2, 1).
            let got = way.follow([1. + s, s]);
            assert!(got.error <= 0.51, "{s}: {got:?}");
        }
        let end = way.follow([2., 1.5]);
        assert!(
            (end.gone - 3.5).abs() < 1e-12 && end.error < 1e-12,
            "{end:?}"
        );
    }
}
