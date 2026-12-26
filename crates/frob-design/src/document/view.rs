//! Orthographic projections and quantities derived from the rest pose.
use frob_core::model::Geometry;
use frob_core::qty::{Area, Length, Mass};
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measures {
    pub mass: Mass,
    pub center_of_mass: [Length; 3],
    pub reach: Length,
    pub stance: Area,
}

fn cross([x, y]: [f64; 2], [u, v]: [f64; 2]) -> f64 {
    x * v - y * u
}

fn stance_area(mut points: Vec<[f64; 2]>) -> f64 {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return 0.;
    }
    let mut hull: Vec<[f64; 2]> = Vec::new();
    for _ in 0..2 {
        let start = hull.len();
        for &p in &points {
            while hull.len() >= start + 2 {
                let a = hull[hull.len() - 2];
                let b = hull[hull.len() - 1];
                if cross([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]) > 0. {
                    break;
                }
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
        points.reverse();
    }
    hull.iter()
        .zip(hull.iter().cycle().skip(1))
        .map(|(a, b)| cross(*a, *b))
        .sum::<f64>()
        .abs()
        / 2.
}

impl From<&Geometry> for Measures {
    fn from(g: &Geometry) -> Self {
        let reach_m = g
            .bounds
            .iter()
            .map(|(_, a, b)| {
                let far = |i: usize| (a[i] - g.com[i]).abs().max((b[i] - g.com[i]).abs());
                far(0).hypot(far(1))
            })
            .fold(0., f64::max);
        Self {
            mass: Mass::new(g.mass_kg),
            center_of_mass: g.com.map(Length::new),
            reach: Length::new(reach_m),
            stance: Area::new(stance_area(g.footprint.clone())),
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Draw conservative projected extents. Scales and outlines come from the
/// same bounds in both projections. Imported names are plain escaped text.
pub fn svg(g: &Geometry) -> String {
    let mut out = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 610" role="img"><title>Robot at rest, side and top</title><rect width="800" height="610" fill="#fbfaf5"/>"##,
    );
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for (_, a, b) in &g.bounds {
        for i in 0..3 {
            lo[i] = lo[i].min(a[i]);
            hi[i] = hi[i].max(b[i]);
        }
    }
    let width = hi[0] - lo[0];
    let height = (hi[2] - lo[2]).max(hi[1] - lo[1]);
    let scale = (680. / width.max(0.001)).min(210. / height.max(0.001));
    for (v, label, mid) in [(2, "SIDE · XZ", 160.), (1, "TOP · XY", 460.)] {
        let x = |n: f64| 400. + (n - (lo[0] + hi[0]) / 2.) * scale;
        let y = |n: f64| mid - (n - (lo[v] + hi[v]) / 2.) * scale;
        let _ = write!(
            out,
            r##"<g><text x="24" y="{}" font-family="sans-serif" font-size="14" fill="#153d44">{label}</text><path d="M24 {}H776" stroke="#c2ceca"/>"##,
            mid - 127.,
            mid + 115.
        );
        for (name, a, b) in &g.bounds {
            let (w, h) = ((b[0] - a[0]) * scale, (b[v] - a[v]) * scale);
            let corner = if (h - w).abs() < 1e-6 {
                h / 2.
            } else {
                4_f64.min(w.min(h) * 0.25)
            };
            let _ = write!(
                out,
                r##"<rect x="{:.3}" y="{:.3}" width="{w:.3}" height="{h:.3}" rx="{corner:.3}" fill="#247a77" fill-opacity=".18" stroke="#135651" stroke-width="1.4"><title>{}</title></rect>"##,
                x(a[0]),
                y(b[v]),
                escape(name)
            );
        }
        if !g.bounds.is_empty() {
            let _ = write!(
                out,
                r##"<circle cx="{:.3}" cy="{:.3}" r="5" fill="#ce522e"><title>Centre of mass</title></circle>"##,
                x(g.com[0]),
                y(g.com[v])
            );
        }
        out.push_str("</g>");
    }
    let _ = write!(
        out,
        r##"<text x="24" y="599" font-family="sans-serif" font-size="13" fill="#153d44">Projected bounds · {:.4} kg · orange dot marks centre of mass</text></svg>"##,
        g.mass_kg
    );
    out
}
