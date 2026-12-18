//! Host reference arithmetic and exact rational implicit updates for batched tiers
//! (`ADR-SINEW-07`, `N15a-07`, `RCB-07A`). Zero bare `f64` in public signatures (Rule L-6).

use frob_core::proof::Ratio as ExactRatio;

/// Exact-rational (`D0`) implicit Euler update `x_{k+1} = (x_k + dt * u) / (1 + dt * decay)`
/// used as the bit-exact host reference oracle for batched GPU/CPU thermal and current integrators.
#[must_use]
pub fn exact_implicit_euler_step(
    x_k: ExactRatio,
    u_drive: ExactRatio,
    decay_rate: ExactRatio,
    dt: ExactRatio,
) -> Option<ExactRatio> {
    let dt_u = rat_mul(dt, u_drive)?;
    let num = rat_add(x_k, dt_u)?;
    let dt_decay = rat_mul(dt, decay_rate)?;
    let den = rat_add(ExactRatio::from_int(1), dt_decay)?;
    if den.numer() == 0 {
        return None;
    }
    rat_div(num, den)
}

fn rat_add(a: ExactRatio, b: ExactRatio) -> Option<ExactRatio> {
    let ad = i128::try_from(a.denom()).ok()?;
    let bd = i128::try_from(b.denom()).ok()?;
    let num = a
        .numer()
        .checked_mul(bd)?
        .checked_add(b.numer().checked_mul(ad)?)?;
    let den = ad.checked_mul(bd)?;
    ExactRatio::new(num, den).ok()
}

fn rat_mul(a: ExactRatio, b: ExactRatio) -> Option<ExactRatio> {
    let ad = i128::try_from(a.denom()).ok()?;
    let bd = i128::try_from(b.denom()).ok()?;
    let num = a.numer().checked_mul(b.numer())?;
    let den = ad.checked_mul(bd)?;
    ExactRatio::new(num, den).ok()
}

fn rat_div(a: ExactRatio, b: ExactRatio) -> Option<ExactRatio> {
    if b.numer() == 0 {
        return None;
    }
    let ad = i128::try_from(a.denom()).ok()?;
    let bd = i128::try_from(b.denom()).ok()?;
    let num = a.numer().checked_mul(bd)?;
    let den = ad.checked_mul(b.numer())?;
    ExactRatio::new(num, den).ok()
}
