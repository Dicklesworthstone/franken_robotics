//! Deterministic `K-cay-step` symbolic derivation, KIR codegen, shared-dialect lint,
//! analytic Jacobian cross-check, and `NC-0414` IEEE-754 contraction probe (`BD-019`, `RCB-05B`).

use std::fmt;

use frob_core::auth::NoAuthorization;
use frob_core::id::{Blake3, hash_blob};
use frob_kir::cay_step::k_cay_step_program;
use frob_kir::dialect_lint::{CompileOptions, DialectUnit, MetalMathMode, lint};
use frob_kir::emit::{emit_dialect, emit_rust};
use frob_kir::ir::Program;
use frob_kir::soa_layout::{KCayLaneInput, KCayStepSoaBatch};

/// IEEE-754 `f32` bit pattern of `a = 1 + 2^-12` (`NC-0414` / `NC-0415`).
pub const NC0414_PROBE_A_BITS: u32 = 0x3f80_0800;
/// IEEE-754 `f32` bit pattern of `b = 1 + 2^-11` (`NC-0414` / `NC-0415`).
pub const NC0414_PROBE_B_BITS: u32 = 0x3f80_1000;
/// Strict non-contracted IEEE-754 `f32` result of `(1 + 2^-12)^2 - (1 + 2^-11)` (`0.0`).
pub const NC0414_EXPECTED_STRICT_BITS: u32 = 0x0000_0000;
/// Contracted FMA `f32` result of `fma(1 + 2^-12, 1 + 2^-12, -(1 + 2^-11))` (`2^-24`).
pub const NC0414_PLANTED_CONTRACTED_BITS: u32 = 0x3380_0000;

/// Error returned by symbolic derivation or kernel emission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeriveError {
    KirBuild(String),
    Emit(String),
    DialectLint(String),
    InvalidInput(String),
}

impl fmt::Display for DeriveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KirBuild(msg) => write!(f, "kir build failed: {msg}"),
            Self::Emit(msg) => write!(f, "kernel emission failed: {msg}"),
            Self::DialectLint(msg) => write!(f, "shared-dialect lint refused unit: {msg}"),
            Self::InvalidInput(msg) => write!(f, "invalid derivation input: {msg}"),
        }
    }
}

impl std::error::Error for DeriveError {}

/// Content-addressed codegen bundle emitted from one `frob.kir/1` program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedKernelArtifact {
    pub kernel_name: String,
    pub kir_digest: Blake3,
    pub rust_source: String,
    pub dialect_source: String,
    pub rust_digest: Blake3,
    pub dialect_digest: Blake3,
    pub cuda_lint_clean: bool,
    pub metal_lint_clean: bool,
    pub no_auth: NoAuthorization,
}

/// Emit deterministic `@generated` Rust + shared CUDA/Metal C-dialect code from a KIR `Program`,
/// linting the shared dialect under both CUDA (`--fmad=false`) and Metal (`Safe`) modes.
pub fn derive_program(program: &Program) -> Result<DerivedKernelArtifact, DeriveError> {
    let kir_digest = program
        .content_hash()
        .map_err(|e| DeriveError::KirBuild(e.to_string()))?;
    let rust_source = emit_rust(program).map_err(DeriveError::Emit)?;
    let dialect_source = emit_dialect(program).map_err(DeriveError::Emit)?;

    let unit = DialectUnit::single_source(format!("{}.frob.c", program.name), &dialect_source);
    lint(&unit, &CompileOptions::cuda_safe("sm_89"))
        .map_err(|r| DeriveError::DialectLint(format!("{}: {}", r.code.as_str(), r.message)))?;
    lint(
        &unit,
        &CompileOptions::Metal {
            math_mode: MetalMathMode::Safe,
        },
    )
    .map_err(|r| DeriveError::DialectLint(format!("{}: {}", r.code.as_str(), r.message)))?;

    let rust_digest = hash_blob(rust_source.as_bytes());
    let dialect_digest = hash_blob(dialect_source.as_bytes());

    Ok(DerivedKernelArtifact {
        kernel_name: program.name.clone(),
        kir_digest,
        rust_source,
        dialect_source,
        rust_digest,
        dialect_digest,
        cuda_lint_clean: true,
        metal_lint_clean: true,
        no_auth: NoAuthorization::VALUE,
    })
}

/// Derive and verify the canonical `K-cay-step` kernel artifact (`BD-018` / `BD-019` / `RCB-05B`).
pub fn derive_k_cay_step() -> Result<DerivedKernelArtifact, DeriveError> {
    let prog = k_cay_step_program()
        .map_err(|r| DeriveError::KirBuild(format!("{}: {}", r.code.as_str(), r.message)))?;
    derive_program(&prog)
}

/// Comparison between symbolic analytic derivatives of `K-cay-step` and SoA central finite differences.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CayleyJacobianCheck {
    pub analytic_dqw_dwx: f64,
    pub fd_dqw_dwx: f64,
    pub analytic_dd_dwx: f64,
    pub fd_dd_dwx: f64,
    pub max_abs_error: f64,
}

/// Verify symbolic derivatives of `K-cay-step` (`q' = q (x) (1, h*w/2)`, `d = 1 + |h*w|^2/4`):
/// - `d(qw_out)/d(wx) = -0.5 * h * qx`
/// - `d(d)/d(wx) = 0.5 * h^2 * wx`
///
/// Compares against 64-byte aligned `KCayStepSoaBatch::eval_batch_cpu` central finite differences.
pub fn verify_k_cay_analytic_jacobian(
    lane: KCayLaneInput,
    eps: f32,
) -> Result<CayleyJacobianCheck, DeriveError> {
    if !eps.is_finite() || eps <= 0.0 {
        return Err(DeriveError::InvalidInput(
            "finite-difference step eps must be finite and positive".to_owned(),
        ));
    }
    let mut plus = lane;
    plus.w[0] = lane.w[0] + eps;
    let mut minus = lane;
    minus.w[0] = lane.w[0] - eps;

    let batch = KCayStepSoaBatch::from_lanes(&[plus, minus]);
    let out = batch.eval_batch_cpu();
    let out_plus = out
        .lane(0)
        .ok_or_else(|| DeriveError::InvalidInput("missing plus lane output".to_owned()))?;
    let out_minus = out
        .lane(1)
        .ok_or_else(|| DeriveError::InvalidInput("missing minus lane output".to_owned()))?;

    let two_eps = 2.0 * f64::from(eps);
    let fd_dqw_dwx = (f64::from(out_plus.q_out[0]) - f64::from(out_minus.q_out[0])) / two_eps;
    let fd_dd_dwx = (f64::from(out_plus.d) - f64::from(out_minus.d)) / two_eps;

    let h = f64::from(lane.h);
    let analytic_dqw_dwx = -0.5 * h * f64::from(lane.q[1]);
    let analytic_dd_dwx = 0.5 * h * h * f64::from(lane.w[0]);

    let err_q = (analytic_dqw_dwx - fd_dqw_dwx).abs();
    let err_d = (analytic_dd_dwx - fd_dd_dwx).abs();
    Ok(CayleyJacobianCheck {
        analytic_dqw_dwx,
        fd_dqw_dwx,
        analytic_dd_dwx,
        fd_dd_dwx,
        max_abs_error: err_q.max(err_d),
    })
}

/// Output of the `NC-0414` / `NC-0415` floating-point contraction detector probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContractionProbeResult {
    pub contraction_planted: bool,
    pub observed_bits: u32,
    pub expected_strict_bits: u32,
    pub strict_parity_ok: bool,
}

/// Evaluate `(1 + 2^-12)^2 - (1 + 2^-11)` in `f32`:
/// - `plant_contraction = false`: strict two-step IEEE-754 rounding (`a * a` rounded to `f32`,
///   then `- b`), yielding exact `0x00000000` (`0.0`).
/// - `plant_contraction = true`: models fused multiply-add contraction (`NC-0414`), computing
///   the exact intermediate product in `f64` before subtracting `b` and rounding to `f32`,
///   yielding `0x33800000` (`2^-24`) and tripping `strict_parity_ok == false`.
#[must_use]
pub fn evaluate_contraction_probe(plant_contraction: bool) -> ContractionProbeResult {
    let a = f32::from_bits(NC0414_PROBE_A_BITS);
    let b = f32::from_bits(NC0414_PROBE_B_BITS);

    let observed = if plant_contraction {
        let exact_prod = f64::from(a) * f64::from(a);
        (exact_prod - f64::from(b)) as f32
    } else {
        // Explicit black_box prevents any LLVM contraction across multiply and subtract.
        let prod = std::hint::black_box(a * a);
        std::hint::black_box(prod - b)
    };
    let observed_bits = observed.to_bits();
    ContractionProbeResult {
        contraction_planted: plant_contraction,
        observed_bits,
        expected_strict_bits: NC0414_EXPECTED_STRICT_BITS,
        strict_parity_ok: observed_bits == NC0414_EXPECTED_STRICT_BITS,
    }
}
