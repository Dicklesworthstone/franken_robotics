//! A random surface with a stated spectrum: the sum of plane waves in all directions.

/// Distance between two points of the grid, in micrometres.
pub const CELL: i64 = 20_000;
/// Over this many cells from its border the surface grows out of the level floor.
const BORDER: f64 = 12.5;
const WAVES: u32 = 64;

/// Heights over the level floor in micrometres, row after row; a row runs along x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub columns: usize,
    pub rows: usize,
    pub heights: Vec<i64>,
}

/// What the surface looks like; lengths in micrometres.
pub struct Spectrum {
    pub rms: i64,
    pub longest: i64,
    pub shortest: i64,
    /// The power of a wave falls with this power of its number of turns per metre.
    pub waviness: i64,
}

/// The cosine of a part of a full turn. Plain arithmetic only: every machine gives the same bits, which `f64::cos` does
/// not promise.
pub fn cosine(turns: f64) -> f64 {
    let t = (turns - turns.floor() - 0.5).abs();
    // From here on the cosine is that of the other end of the circle, so its sign is reversed.
    let (t, sign) = if t > 0.25 { (0.5 - t, 1.) } else { (t, -1.) };
    let angle = std::f64::consts::TAU * t;
    let square = angle * angle;
    let (mut term, mut sum) = (1., 1.);
    for k in 1..=11 {
        term *= -square / f64::from((2 * k - 1) * (2 * k));
        sum += term;
    }
    sign * sum
}

impl Field {
    /// `draw` gives a number in [0, 1) for a quantity of the wave with this index.
    pub fn new(
        length: i64,
        width: i64,
        spectrum: &Spectrum,
        draw: impl Fn(&str, u32) -> f64,
    ) -> Self {
        let columns = (length / CELL) as usize + 1;
        let beside = (width / (2 * CELL)) as usize;
        let rows = 2 * beside + 1;
        let cell = CELL as f64 / 1e6;
        let turns_per_metre = |length: i64| 1e6 / length as f64;
        let lowest = turns_per_metre(spectrum.longest);
        let step = (turns_per_metre(spectrum.shortest) - lowest) / f64::from(WAVES);
        let mut sum = vec![0.; rows * columns];
        for i in 0..WAVES {
            let number = lowest + step * (f64::from(i) + draw("wave-number", i));
            let power: f64 = (0..spectrum.waviness).map(|_| 1. / number).product();
            let size = power.sqrt();
            let direction = draw("wave-direction", i);
            let phase = draw("wave-phase", i);
            let x_turns = number * cosine(direction) * cell;
            let y_turns = number * cosine(direction - 0.25) * cell;
            let pair = |turns: f64| (cosine(turns), cosine(turns - 0.25));
            let along: Vec<_> = (0..columns)
                .map(|c| pair(x_turns * c as f64 + phase))
                .collect();
            for (r, row) in sum.chunks_exact_mut(columns).enumerate() {
                let (cy, sy) = pair(y_turns * (r as f64 - beside as f64));
                for (z, (cx, sx)) in row.iter_mut().zip(&along) {
                    *z += size * (cx * cy - sx * sy);
                }
            }
        }
        // From 0 at the border to 1, without a kink at either end.
        let weight = |r: usize, c: usize| {
            let cells = r.min(rows - 1 - r).min(c).min(columns - 1 - c);
            let t = (cells as f64 / BORDER).min(1.);
            t * t * (3. - 2. * t)
        };
        let at = |i: usize| weight(i / columns, i % columns);
        let inner: Vec<f64> = (0..sum.len())
            .filter(|&i| at(i) == 1.)
            .map(|i| sum[i])
            .collect();
        let mean = inner.iter().sum::<f64>() / inner.len() as f64;
        let square = inner.iter().map(|z| (z - mean) * (z - mean)).sum::<f64>();
        let scale = spectrum.rms as f64 / (square / inner.len() as f64).sqrt();
        let heights = sum
            .iter()
            .enumerate()
            .map(|(i, z)| (at(i) * scale * (z - mean)).round() as i64)
            .collect();
        Self {
            columns,
            rows,
            heights,
        }
    }

    /// Whether the surface folds down somewhere along the grid by a right angle or more.
    pub fn is_sharp(&self) -> bool {
        let folds = |before: i64, here: i64, after: i64| {
            let (up, down) = (here - before, here - after);
            up > 0 && down > 0 && up * down >= CELL * CELL
        };
        let (z, row) = (&self.heights, self.columns);
        (0..z.len()).any(|i| {
            let along = i % row > 0 && i % row < row - 1;
            let across = i >= row && i + row < z.len();
            along && folds(z[i - 1], z[i], z[i + 1])
                || across && folds(z[i - row], z[i], z[i + row])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cosine_is_right_all_around() {
        for i in -40..=40 {
            let t = f64::from(i) / 24.;
            let expected = (std::f64::consts::TAU * t).cos();
            assert!((cosine(t) - expected).abs() < 1e-14, "{t}");
        }
        assert_eq!(cosine(0.).to_bits(), 1_f64.to_bits());
    }

    #[test]
    fn a_field_has_the_stated_height_and_ends_level() {
        // A hash of the place in the list is random enough here.
        let draw = |name: &str, i: u32| {
            f64::from((i * 7919 + name.len() as u32 * 104_729) % 65_536) / 65_536.
        };
        let spectrum = Spectrum {
            rms: 10_000,
            longest: 1_000_000,
            shortest: 100_000,
            waviness: 2,
        };
        let f = Field::new(3_000_000, 2_000_000, &spectrum, draw);
        assert_eq!((f.columns, f.rows), (151, 101));
        let inner: Vec<f64> = (0..f.heights.len())
            .filter(|i| (13..88).contains(&(i / 151)) && (13..138).contains(&(i % 151)))
            .map(|i| f.heights[i] as f64)
            .collect();
        let rms = (inner.iter().map(|z| z * z).sum::<f64>() / inner.len() as f64).sqrt();
        assert!((rms - 10_000.).abs() < 1., "{rms}");
        for (i, z) in f.heights.iter().enumerate() {
            let (r, c) = (i / 151, i % 151);
            if r == 0 || r == 100 || c == 0 || c == 150 {
                assert_eq!(*z, 0, "{r} {c}");
            }
        }
    }

    /// Waves along the way are the same on every row, waves across it in every column; and those that are highest over the
    /// middle of the floor are the same on both sides of it.
    #[test]
    fn a_field_lies_the_way_its_waves_run() {
        let spectrum = Spectrum {
            rms: 10_000,
            longest: 1_000_000,
            shortest: 200_000,
            waviness: 2,
        };
        let field = |direction: f64| {
            let draw = move |name: &str, i: u32| match name {
                "wave-direction" => direction,
                "wave-number" => f64::from(i % 7) / 7.,
                _ => 0.,
            };
            Field::new(3_000_000, 2_000_000, &spectrum, draw)
        };
        let (along, across) = (field(0.), field(0.25));
        let at = |f: &Field, row: usize, column: usize| f.heights[row * f.columns + column];
        for i in 13..88 {
            for j in 13..88 {
                assert!((at(&along, i, j) - at(&along, 50, j)).abs() <= 1, "{i} {j}");
                assert!((at(&across, i, j) - at(&across, i, 50)).abs() <= 1);
            }
            assert!((at(&across, i, 50) - at(&across, 100 - i, 50)).abs() <= 1);
        }
        let differ = |f: &Field, a: (usize, usize), b: (usize, usize)| {
            (at(f, a.0, a.1) - at(f, b.0, b.1)).abs() > 1_000
        };
        assert!((13..88).any(|j| differ(&along, (50, j), (50, 50))));
        assert!((13..88).any(|i| differ(&across, (i, 50), (50, 50))));
    }

    #[test]
    fn a_fold_by_a_right_angle_is_sharp() {
        // The same row of five points along the way and across it.
        let peak = |up: i64, down: i64| {
            [(5, 1), (1, 5)].map(|(columns, rows)| {
                let heights = vec![0, 0, up, up - down, 0];
                Field {
                    columns,
                    rows,
                    heights,
                }
                .is_sharp()
            })
        };
        // Up at 45 degrees and down at 45.
        assert_eq!(peak(CELL, CELL), [true; 2]);
        assert_eq!(peak(CELL - 1, CELL), [false; 2]);
        // A pit is no edge, however steep it is.
        let pit = Field {
            columns: 3,
            rows: 1,
            heights: vec![0, -5 * CELL, 0],
        };
        assert!(!pit.is_sharp());
    }

    /// Its waves have the stated lengths: two neighbours of a field with short waves only differ more.
    #[test]
    fn short_waves_make_a_steeper_field() {
        let draw =
            |name: &str, i: u32| f64::from((i * 40_503 + name.len() as u32) % 65_536) / 65_536.;
        let steepness = |longest, shortest| {
            let spectrum = Spectrum {
                rms: 10_000,
                longest,
                shortest,
                waviness: 1,
            };
            let f = Field::new(2_000_000, 1_000_000, &spectrum, draw);
            let row = &f.heights[25 * f.columns..26 * f.columns];
            row.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<i64>()
        };
        assert!(steepness(200_000, 100_000) > 3 * steepness(2_000_000, 1_000_000));
    }
}
