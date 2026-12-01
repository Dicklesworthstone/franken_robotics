// Compile-fail fixture for N35-21 (`no_scalar_quantile`):
// `QuantileInterval` exposes no scalar point accessor such as `.value()`.
use frob_core::hist::Hist14;

fn main() {
    let mut h = Hist14::new();
    h.add(3.0_f32);
    let q = h.quantile(1, 2).unwrap();
    let _point: f32 = q.value();
}
