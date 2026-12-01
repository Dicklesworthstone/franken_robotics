// Compile-fail fixture for N35-21 (`no_scalar_quantile`):
// `Hist14::quantile` returns `QuantileInterval`, never a scalar `f32`.
use frob_core::hist::Hist14;

fn main() {
    let mut h = Hist14::new();
    h.add(3.0_f32);
    let _scalar: f32 = h.quantile(1, 2).unwrap();
}
