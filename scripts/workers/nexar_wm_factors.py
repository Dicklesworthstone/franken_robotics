"""Fit training-only activation interventions for the checkpoint worker.

The fitted factors implement ``h - alpha * (h - anchor) @ v @ u.T``.
This module consumes only caller-selected training samples; selection of train
and held-out groups belongs to the enclosing dataset reader. It does not run a
checkpoint, measure held-out effects, or produce a causal-use verdict.

Covariances use the population convention (division by N). ``ridge_alpha`` is
added to that covariance, rather than to the unnormalized ``X.T @ X``. The
LEACE and Haufe constructions follow UWM-08; both use the same regularized
covariance metric. Positive regularization changes that metric, so the result
does not claim minimum distortion in the *unregularized* covariance metric.
"""

import math

import numpy as np


MAX_SAMPLES = 65536
MAX_FEATURES = 1024
MAX_TARGETS = 64
MAX_RANDOM_CONTROLS = 64
MAX_ARRAY_BYTES = 256 * 1024 * 1024
DEFAULT_RANK_RTOL = 1e-10
_INVARIANT_TOLERANCE = 1e-7


class FactorError(ValueError):
    """Training inputs cannot support a bounded, numerically valid fit."""


def _matrix(value, label, *, max_rows, max_columns, allow_vector=False):
    try:
        array = np.asarray(value)
    except (TypeError, ValueError, OverflowError):
        raise FactorError(label + " must be a numeric matrix") from None
    if allow_vector and array.ndim == 1:
        array = array[:, None]
    if (
        array.ndim != 2 or not 1 <= array.shape[0] <= max_rows
        or not 1 <= array.shape[1] <= max_columns
        or array.size > MAX_ARRAY_BYTES // 8
        or array.dtype.kind not in "iuf"
    ):
        raise FactorError(label + " has an unsupported shape, dtype, or byte size")
    try:
        with np.errstate(over="raise", invalid="raise"):
            result = np.array(array, dtype=np.float64, order="C", copy=True)
    except (TypeError, ValueError, FloatingPointError, OverflowError):
        raise FactorError(label + " cannot be represented as float64") from None
    if not np.isfinite(result).all():
        raise FactorError(label + " must contain only finite values")
    return result


def _settings(method, ridge_alpha, random_controls, seed, rank_rtol):
    if not isinstance(method, str) or method not in ("leace", "interchange"):
        raise FactorError("method must be leace or interchange")
    for value, label in ((ridge_alpha, "ridge_alpha"), (rank_rtol, "rank_rtol")):
        if type(value) not in (int, float):
            raise FactorError(label + " must be a finite number")
        try:
            finite = math.isfinite(value)
        except OverflowError:
            finite = False
        if not finite:
            raise FactorError(label + " must be a finite number")
    if ridge_alpha < 0 or not 0 < rank_rtol < 1:
        raise FactorError("ridge_alpha must be nonnegative and rank_rtol must lie in (0, 1)")
    if type(random_controls) is not int or not 0 <= random_controls <= MAX_RANDOM_CONTROLS:
        raise FactorError("random_controls must be an integer from zero through sixty-four")
    if type(seed) is not int or not 0 <= seed < 2**64:
        raise FactorError("seed must be an unsigned 64-bit integer")


def _max_abs(array):
    value = float(np.max(np.abs(array)))
    if not math.isfinite(value):
        raise FactorError("factor arithmetic exceeded finite bounds")
    return value


def _relative_error(residual, reference):
    denominator = _max_abs(reference)
    numerator = _max_abs(residual)
    if denominator == 0.0:
        return 0.0 if numerator == 0.0 else math.inf
    return numerator / denominator


def _column_relative_error(residual, reference):
    worst = 0.0
    for column in range(reference.shape[1]):
        err = _relative_error(residual[:, column], reference[:, column])
        if err > worst:
            worst = err
    return worst


def _column_mean(array):
    # Shift each column into power-of-two units so large sums never overflow
    # and subnormal columns never underflow before division.
    _, exponents = np.frexp(np.max(np.abs(array), axis=0))
    return np.ldexp(np.mean(np.ldexp(array, -exponents), axis=0), exponents)


def _center_columns(array, constant):
    # Center with a training-only origin plus residual offsets so midpoints
    # between adjacent floats never round onto an endpoint before subtraction.
    mean = array[0].copy()
    centered = np.zeros_like(array)
    active = ~constant
    if np.any(active):
        values = array[:, active]
        origin = _column_mean(values)
        offsets = values - origin
        correction = _column_mean(offsets)
        centered_active = offsets - correction
        residual = _column_mean(centered_active)
        centered_active = centered_active - residual
        centered[:, active] = centered_active
        mean[active] = origin + (correction + residual)
    return mean, centered


def _rank(singular_values, rank_rtol):
    # A purely relative threshold preserves rank when target units change.
    if singular_values.size == 0 or singular_values[0] <= 0:
        return 0
    return int(np.count_nonzero(singular_values > rank_rtol * singular_values[0]))


def _factorize(
    covariance, cross_covariance, *, method, ridge_alpha, random_controls, seed,
    rank_rtol, training_correlation=None,
):
    width, targets = cross_covariance.shape
    magnitude = _max_abs(covariance)
    symmetry_error = _max_abs(covariance - covariance.T)
    roundoff = 64 * np.finfo(np.float64).eps * width
    if symmetry_error > roundoff * magnitude:
        raise FactorError("covariance must be symmetric")
    covariance = 0.5 * covariance + 0.5 * covariance.T
    eigenvalues, eigenvectors = np.linalg.eigh(covariance)
    if not np.isfinite(eigenvalues).all() or not np.isfinite(eigenvectors).all():
        raise FactorError("covariance decomposition exceeded finite bounds")
    if eigenvalues[0] < -roundoff * magnitude:
        raise FactorError("covariance must be positive semidefinite")
    eigenvalues = np.maximum(eigenvalues, 0.0)
    # Adding ridge cannot turn impossible supplied moments into a covariance:
    # truly null feature directions must have zero target cross-covariance.
    # Keep every positive eigenvalue here; the later rank threshold may be
    # rescued by ridge and must not reject weak but informative directions.
    empirical_basis = eigenvectors[:, eigenvalues > 0]
    empirical_cross = empirical_basis @ (empirical_basis.T @ cross_covariance)
    empirical_support_error = _column_relative_error(cross_covariance - empirical_cross, cross_covariance)
    if training_correlation is None and empirical_support_error > _INVARIANT_TOLERANCE:
        raise FactorError("target covariance leaves the input covariance support")
    unregularized_rank = _rank(eigenvalues[::-1], rank_rtol)
    regularized = eigenvalues + ridge_alpha
    if not np.isfinite(regularized).all() or regularized[-1] <= 0:
        raise FactorError("covariance has no supported directions")
    support = regularized > rank_rtol * regularized[-1]
    values, basis = regularized[support], eigenvectors[:, support]
    support_rank = int(values.size)
    if support_rank < targets:
        raise FactorError(
            f"covariance has rank {support_rank}; {targets} independent targets are required"
        )
    supported_cross = basis @ (basis.T @ cross_covariance)
    support_error = _column_relative_error(cross_covariance - supported_cross, cross_covariance)
    if training_correlation is None and support_error > _INVARIANT_TOLERANCE:
        raise FactorError("target covariance leaves the retained covariance support")
    # Balance each target column by an exact power of two so multi-unit targets
    # neither collapse SVD rank nor amplify rounding error in the concept subspace.
    col_max = np.max(np.abs(cross_covariance), axis=0)
    if not np.isfinite(col_max).all():
        raise FactorError("factor arithmetic exceeded finite bounds")
    _, col_exps = np.frexp(col_max)
    col_exps = np.where(col_max > 0.0, col_exps, 0)
    norm_cross = np.ldexp(cross_covariance, -col_exps)
    roots = np.sqrt(values)
    sqrt_basis, inverse_sqrt_basis = basis * roots, basis / roots
    whitened_cross = inverse_sqrt_basis.T @ norm_cross
    left, singular, right = np.linalg.svd(whitened_cross, full_matrices=False)
    if not np.isfinite(singular).all():
        raise FactorError("concept decomposition exceeded finite bounds")
    rank = _rank(singular, rank_rtol)
    if training_correlation is not None:
        standardized, unit_targets = training_correlation
        whitened_z = standardized @ inverse_sqrt_basis
        whitened_corr = (whitened_z.T @ unit_targets) / standardized.shape[0]
        corr_singular = np.linalg.svd(whitened_corr, compute_uv=False)
        if not np.isfinite(corr_singular).all():
            raise FactorError("concept decomposition exceeded finite bounds")
        max_gain = (
            math.sqrt(float(eigenvalues[-1]) / float(eigenvalues[-1] + ridge_alpha))
            if eigenvalues[-1] > 0.0 else 0.0
        )
        corr_floor = max(
            rank_rtol,
            64 * np.finfo(np.float64).eps * math.sqrt(standardized.shape[0] * width),
        )
        corr_reference = max(max_gain, float(corr_singular[0])) if corr_singular.size else max_gain
        corr_rank = (
            int(np.count_nonzero(corr_singular > corr_floor * corr_reference))
            if corr_reference > 0.0 else 0
        )
        rank = min(rank, corr_rank)
    if rank != targets:
        raise FactorError(
            f"concept covariance has rank {rank}; {targets} independent targets are required"
        )
    if training_correlation is not None:
        if empirical_support_error > _INVARIANT_TOLERANCE:
            raise FactorError("target covariance leaves the input covariance support")
        if support_error > _INVARIANT_TOLERANCE:
            raise FactorError("target covariance leaves the retained covariance support")
    # Resolve SVD signs before emitting factors. The product is sign invariant,
    # but the individual arrays are retained as reproducible experiment inputs.
    for column in range(rank):
        pivot = int(np.argmax(np.abs(left[:, column])))
        if left[pivot, column] < 0:
            left[:, column] *= -1
            right[column, :] *= -1
    leace_u = sqrt_basis @ left
    leace_v = inverse_sqrt_basis @ left
    # W = C_reg^+ Cov(Z,Y). Computing A through the SVD in unit-balanced target
    # coordinates avoids both squaring the conditioning and unit-ratio collapse.
    scaled_filters = (leace_v * singular) @ right
    scaled_patterns = (leace_u / singular) @ right
    filter_rank = _rank(np.linalg.svd(scaled_filters, compute_uv=False), rank_rtol)
    if filter_rank != targets:
        raise FactorError(
            f"ridge filters have rank {filter_rank}; {targets} independent readouts are required"
        )
    scaled_readout_error = _max_abs(scaled_filters.T @ scaled_patterns - np.eye(rank))
    if scaled_readout_error > _INVARIANT_TOLERANCE:
        raise FactorError("interchange readout identity is numerically unresolved")
    filters = np.ldexp(scaled_filters, col_exps)
    patterns = np.ldexp(scaled_patterns, -col_exps)
    if not np.isfinite(filters).all() or (method == "interchange" and not np.isfinite(patterns).all()):
        raise FactorError("factor arithmetic exceeded finite bounds")
    readout_error = (
        _max_abs(filters.T @ patterns - np.eye(rank))
        if method == "interchange"
        else scaled_readout_error
    )
    if readout_error > _INVARIANT_TOLERANCE:
        raise FactorError("interchange readout identity is numerically unresolved")
    u, v = (leace_u, leace_v) if method == "leace" else (patterns, filters)
    identity_error = _max_abs(v.T @ u - np.eye(rank))
    # Only rescale tiny columns upward so v.T @ cross cannot underflow;
    # keep large columns unscaled so genuine overflow still refuses.
    col_shifts = np.minimum(0, col_exps)
    scaled_cross = np.ldexp(cross_covariance, -col_shifts)
    erased_scaled = scaled_cross - u @ (v.T @ scaled_cross)
    erasure_error = _column_relative_error(erased_scaled, scaled_cross)
    erased_max_abs = _max_abs(np.ldexp(erased_scaled, col_shifts))
    if max(identity_error, erasure_error) > _INVARIANT_TOLERANCE:
        raise FactorError("factor projection is numerically unresolved")

    # Haar subspaces live inside the retained *whitened* support. Sampling
    # raw-coordinate directions would give a different, unmatched control.
    rng = np.random.Generator(np.random.PCG64(seed))
    controls = []
    random_identity_error = 0.0
    for index in range(random_controls):
        gaussian = rng.standard_normal((support_rank, rank))
        q, r = np.linalg.qr(gaussian, mode="reduced")
        if _rank(np.linalg.svd(r, compute_uv=False), rank_rtol) != rank:
            raise FactorError("sampled random control is numerically rank deficient")
        q *= np.where(np.diag(r) < 0, -1.0, 1.0)
        random_u, random_v = sqrt_basis @ q, inverse_sqrt_basis @ q
        error = _max_abs(random_v.T @ random_u - np.eye(rank))
        random_identity_error = max(random_identity_error, error)
        if error > _INVARIANT_TOLERANCE:
            raise FactorError("random factor projection is numerically unresolved")
        controls.append({
            "name": f"random_{index:02d}", "kind": "random", "u": random_u, "v": random_v,
        })
    return {
        "method": method, "rank": rank, "filters": filters, "u": u, "v": v,
        "random_controls": controls,
        "diagnostics": {
            "feature_count": width, "target_count": targets, "concept_rank": rank,
            "covariance_rank": unregularized_rank, "covariance_support_rank": support_rank,
            "covariance_condition": float(values[-1] / values[0]),
            "ridge_alpha": float(ridge_alpha), "rank_rtol": float(rank_rtol),
            "seed": str(seed), "rng": "PCG64", "random_control_count": random_controls,
            "cross_covariance_support_relative_error": support_error,
            "input_cross_covariance_support_relative_error": empirical_support_error,
            "projection_identity_max_abs": identity_error,
            "erased_cross_covariance_max_abs": erased_max_abs,
            "erased_cross_covariance_relative_error": erasure_error,
            "interchange_readout_identity_max_abs": readout_error,
            "random_projection_identity_max_abs": random_identity_error,
        },
    }


def factorize_covariances(
    covariance, cross_covariance, *, method="leace", ridge_alpha=0.0,
    random_controls=32, seed=42, rank_rtol=DEFAULT_RANK_RTOL,
):
    """Fit factors from population moments in their supplied coordinates.

    ``covariance`` is D x D and ``cross_covariance`` is D x K (or D for one
    concept). Results contain float64 ``u``, ``v`` and ridge ``filters`` in
    these same coordinates, plus same-rank random factor dictionaries and
    scalar diagnostics. No standardization or centering is performed here.

    Singular feature covariance is supported on its retained eigenspace;
    cross-covariance outside that space refuses. Dependent or absent target
    information refuses with its actual rank, rather than claiming K
    independent readouts or silently padding the concept subspace.
    """
    _settings(method, ridge_alpha, random_controls, seed, rank_rtol)
    cov = _matrix(covariance, "covariance", max_rows=MAX_FEATURES, max_columns=MAX_FEATURES)
    cross = _matrix(
        cross_covariance, "cross_covariance", max_rows=MAX_FEATURES,
        max_columns=MAX_TARGETS, allow_vector=True,
    )
    if cov.shape[0] != cov.shape[1] or cross.shape[0] != cov.shape[0] or cross.shape[1] > cov.shape[0]:
        raise FactorError("covariance and target dimensions are incompatible")
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            return _factorize(
                cov, cross, method=method, ridge_alpha=ridge_alpha,
                random_controls=random_controls, seed=seed, rank_rtol=rank_rtol,
            )
    except (FloatingPointError, OverflowError, np.linalg.LinAlgError):
        raise FactorError("factor fit exceeded finite numerical bounds") from None


def fit_intervention_factors(
    train_latents, train_targets, *, method="leace", ridge_alpha=1e-6,
    random_controls=32, seed=42, rank_rtol=DEFAULT_RANK_RTOL,
):
    """Fit raw-coordinate worker factors using only explicit training rows.

    Latents are N x D pooled raw activations; targets are N or N x K. Mean,
    standard deviation, covariance and ridge readouts are all fitted on these
    rows. Exactly constant features retain their original dimension with a
    scale of one, and their indices are recorded. There is no held-out argument
    and no validation-driven hyperparameter selection.

    Returned ``u`` and ``v`` (and all random controls) are in raw coordinates:
    U_raw = D U, V_raw = D^-1 V. ``anchor`` is the raw training mean for an
    erasure. An interchange caller instead supplies the held-out source's raw
    activation. ``filters`` remain in standardized coordinates: predictions
    are ``((h - mean) / scale) @ filters + target_mean``. The result also
    contains ``mean``, ``scale``, ``target_mean``, ``rank`` and diagnostics.
    """
    _settings(method, ridge_alpha, random_controls, seed, rank_rtol)
    latents = _matrix(train_latents, "train_latents", max_rows=MAX_SAMPLES, max_columns=MAX_FEATURES)
    targets = _matrix(
        train_targets, "train_targets", max_rows=MAX_SAMPLES,
        max_columns=MAX_TARGETS, allow_vector=True,
    )
    count, width = latents.shape
    if count < 2 or targets.shape[0] != count or targets.shape[1] > width:
        raise FactorError("training rows and target dimensions are incompatible")
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            # A repeated non-binary float can have a rounded reduction mean.
            # Recognize constants in the original samples, not their residuals,
            # so roundoff cannot invent a feature or a target concept.
            constant = np.all(latents == latents[0], axis=0)
            constant_targets = np.all(targets == targets[0], axis=0)
            mean, centered = _center_columns(latents, constant)
            target_mean, centered_targets = _center_columns(targets, constant_targets)
            scale = np.sqrt(_column_mean(centered * centered))
            if np.any((scale == 0) & ~constant):
                raise FactorError("nonconstant training feature variance underflowed")
            scale[constant] = 1.0
            standardized = centered / scale
            covariance = (standardized.T @ standardized) / count
            _, target_exps = np.frexp(np.max(np.abs(centered_targets), axis=0))
            scaled_targets = np.ldexp(centered_targets, -target_exps)
            scaled_target_scale = np.sqrt(_column_mean(scaled_targets * scaled_targets))
            unit_targets = np.zeros_like(scaled_targets)
            active_targets = ~constant_targets & (scaled_target_scale > 0.0)
            unit_targets[:, active_targets] = (
                scaled_targets[:, active_targets] / scaled_target_scale[active_targets]
            )
            cross = np.ldexp((standardized.T @ scaled_targets) / count, target_exps)
            if not np.isfinite(cross).all():
                raise FactorError("training cross-covariance exceeded finite bounds")
            result = _factorize(
                covariance, cross, method=method, ridge_alpha=ridge_alpha,
                random_controls=random_controls, seed=seed, rank_rtol=rank_rtol,
                training_correlation=(standardized, unit_targets),
            )
            # Conversion applies to every arm, not just the primary factors.
            raw_identity_error = 0.0
            for factors in [result, *result["random_controls"]]:
                factors["u"] = scale[:, None] * factors["u"]
                factors["v"] = factors["v"] / scale[:, None]
                if not np.isfinite(factors["u"]).all() or not np.isfinite(factors["v"]).all():
                    raise FactorError("raw-coordinate factors exceeded finite bounds")
                error = _max_abs(factors["v"].T @ factors["u"] - np.eye(result["rank"]))
                raw_identity_error = max(raw_identity_error, error)
                if error > _INVARIANT_TOLERANCE:
                    raise FactorError("raw-coordinate projection is numerically unresolved")
            result.update({"mean": mean, "scale": scale, "target_mean": target_mean, "anchor": mean.copy()})
            result["diagnostics"].update({
                "sample_count": count,
                "constant_feature_indices": [int(index) for index in np.flatnonzero(constant)],
                "covariance_normalization": "population",
                "coordinates": "raw", "filter_coordinates": "standardized",
                "raw_projection_identity_max_abs": raw_identity_error,
            })
            return result
    except (FloatingPointError, OverflowError, np.linalg.LinAlgError):
        raise FactorError("training fit exceeded finite numerical bounds") from None
