//! Independent integer numerators. R and p share denominator d. Both
//! spatial maps have denominator d². Composition multiplies denominators
//! so comparisons below are on exactly the same rational scale.
type V = [i128; 3];
type Six = [V; 2];

fn cross([x, y, z]: V, [u, v, w]: V) -> V {
    [y * w - z * v, z * u - x * w, x * v - y * u]
}
fn plus(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn scale(n: i128, a: V) -> V {
    a.map(|x| n * x)
}
fn dot(a: V, b: V) -> i128 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn pair([a, b]: Six, [c, d]: Six) -> i128 {
    dot(a, c) + dot(b, d)
}
fn bracket([a, b]: Six, [c, d]: Six) -> Six {
    [cross(a, c), plus(cross(a, d), cross(b, c))]
}
fn dual([a, b]: Six, [c, d]: Six) -> Six {
    [plus(cross(c, a), cross(d, b)), cross(d, a)]
}

#[derive(Clone, Copy, Debug)]
struct Rational {
    r: [V; 3],
    p: V,
    d: i128,
}
impl Rational {
    // Cayley vector 2(x,y,z)/3. Every coordinate is in [-4,4]
    // before scaling. Even the composed denominator d² is <= 57^4.
    fn cayley([x, y, z]: V, p: V) -> Self {
        let d = 9 + x * x + y * y + z * z;
        Self {
            r: [
                [
                    d - 2 * (y * y + z * z),
                    2 * x * y - 6 * z,
                    2 * x * z + 6 * y,
                ],
                [
                    2 * x * y + 6 * z,
                    d - 2 * (x * x + z * z),
                    2 * y * z - 6 * x,
                ],
                [
                    2 * x * z - 6 * y,
                    2 * y * z + 6 * x,
                    d - 2 * (x * x + y * y),
                ],
            ],
            p: scale(d, p),
            d,
        }
    }
    fn rotate(self, v: V) -> V {
        self.r.map(|row| dot(row, v))
    }
    fn compose(self, h: Self) -> Self {
        Self {
            r: std::array::from_fn(|i| {
                std::array::from_fn(|j| (0..3).map(|k| self.r[i][k] * h.r[k][j]).sum())
            }),
            p: plus(self.rotate(h.p), scale(h.d, self.p)),
            d: self.d * h.d,
        }
    }
    fn pull(self, [m, f]: Six) -> Six {
        let rt = |a| std::array::from_fn(|j| dot([self.r[0][j], self.r[1][j], self.r[2][j]], a));
        [
            rt(plus(scale(self.d, m), scale(-1, cross(self.p, f)))),
            scale(self.d, rt(f)),
        ]
    }
}

use super::c02::Maps;
impl Maps for Rational {
    type Motion = Six;
    type Load = Six;
    fn motion(self, [a, v]: Six) -> Six {
        [
            scale(self.d, self.rotate(a)),
            plus(scale(self.d, self.rotate(v)), cross(self.p, self.rotate(a))),
        ]
    }
    fn load(self, [m, f]: Six) -> Six {
        [
            plus(scale(self.d, self.rotate(m)), cross(self.p, self.rotate(f))),
            scale(self.d, self.rotate(f)),
        ]
    }
}

pub fn laws() {
    let mut seed = 0x434f_4144_4a4f_494e_u64;
    let mut v = || {
        std::array::from_fn(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            i128::from((seed >> 32) % 9) - 4
        })
    };
    for i in 0..1000 {
        let g = Rational::cayley(v(), v());
        let h = Rational::cayley(v(), v());
        let x = [v(), v()];
        let y = [v(), v()];
        let w = [v(), v()];
        assert_eq!(
            g.compose(h).motion(x),
            g.motion(h.motion(x)),
            "S1 case={i} g={g:?} h={h:?}"
        );
        assert_eq!(g.compose(h).load(w), g.load(h.load(w)), "S1 case={i}");
        let d2 = g.d * g.d;
        let d4 = d2 * d2;
        // Compare all six columns, independent of the sampled wrench.
        for j in 0..6 {
            let mut e = [[0; 3]; 2];
            e[j / 3][j % 3] = 1;
            assert_eq!(
                g.load(g.pull(e)),
                e.map(|a| scale(d4, a)),
                "S1 case={i} column={j}"
            );
            assert_eq!(
                g.pull(g.load(e)),
                e.map(|a| scale(d4, a)),
                "S5 case={i} column={j}"
            );
        }
        assert_eq!(pair(g.load(w), g.motion(x)), d4 * pair(w, x), "S2 case={i}");
        assert_eq!(
            bracket(g.motion(x), g.motion(y)),
            g.motion(bracket(x, y)).map(|a| scale(d2, a)),
            "S1 bracket case={i}"
        );
        assert_eq!(pair(dual(x, w), y), pair(w, bracket(x, y)), "S3 case={i}");
        // T(R P), where P reflects y and axial coordinates also reverse sign.
        let parity = |[a, b]: Six| {
            let reflect = |[l, m, n]: V| g.rotate([l, -m, n]);
            [scale(-1, reflect(a)), reflect(b)]
        };
        assert_eq!(
            pair(parity(x), parity(w)),
            d2 * pair(x, w),
            "S4 pairing case={i}"
        );
        assert_eq!(
            bracket(parity(x), parity(y)),
            parity(bracket(x, y)).map(|a| scale(g.d, a)),
            "S4 bracket case={i}"
        );
        // Differentiate (I+tA/2)(I-tA/2)^-1 at zero: A/2+A/2=A.
        // For p=t v the product rule leaves v×f in the moment block.
        let [a, b] = x;
        let [m, f] = w;
        let derivative = [plus(cross(a, m), cross(b, f)), cross(a, f)];
        assert_eq!(derivative, dual(x, w).map(|t| scale(-1, t)), "S5 case={i}");
    }
}
