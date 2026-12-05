"""Training-only Mahalanobis diagnostics for retained activation edits (UWM-08).

The metric is the population covariance of the supplied training latents plus
an explicit positive scalar ridge in their raw feature coordinates. Its center
and covariance never use held-out or edited states. The reference threshold is
an empirical quantile of natural held-out distances, not a coverage guarantee or
proof of membership in an activation manifold. No causal-use verdict is made.

Inputs and estimated dense work are bounded before float64 copies or an
eigendecomposition. The optional checkpoint callback is called between bounded
stages; callers must still use the external machine envelope to bound atomic
NumPy/LAPACK operations and their thread count.
"""

import math

import numpy as np


SCHEMA = "frob.wm.manifold-diagnostic/1"
MAX_SAMPLES = 65536
MAX_FEATURES = 1024
MAX_INPUT_BYTES = 256 * 1024 * 1024
MAX_WORK_ELEMENTS = 2**31
DISTANCE_BLOCK_ROWS = 512


class ManifoldError(ValueError):
    """Latents cannot support a bounded, finite covariance diagnostic."""


def _number(value, label):
    if type(value) not in (int, float):
        raise ManifoldError(label + " must be a finite number")
    try:
        finite = math.isfinite(value)
    except OverflowError:
        finite = False
    if not finite:
        raise ManifoldError(label + " must be a finite number")
    return float(value)


def _matrix(value, label, *, minimum_rows):
    try:
        array = np.asarray(value)
    except (TypeError, ValueError, OverflowError):
        raise ManifoldError(label + " must be a numeric matrix") from None
    if (
        array.ndim != 2
        or not minimum_rows <= array.shape[0] <= MAX_SAMPLES
        or not 1 <= array.shape[1] <= MAX_FEATURES
        or array.dtype.kind not in "iuf"
    ):
        raise ManifoldError(label + " has an unsupported shape or dtype")
    return array


def _finite_copy(array, label):
    try:
        result = np.array(array, dtype=np.float64, order="C", copy=True)
    except (TypeError, ValueError, OverflowError):
        raise ManifoldError(label + " cannot be represented as float64") from None
    if not np.isfinite(result).all():
        raise ManifoldError(label + " must contain only finite values")
    return result


def _distances(array, mean, eigenvectors, denominators, check):
    """Compute norms without squaring potentially very large finite distances."""
    result = np.empty(len(array), dtype=np.float64)
    for start in range(0, len(array), DISTANCE_BLOCK_ROWS):
        check()
        stop = min(start + DISTANCE_BLOCK_ROWS, len(array))
        whitened = (array[start:stop] - mean) @ eigenvectors
        whitened /= denominators
        if not np.isfinite(whitened).all():
            raise ManifoldError("Mahalanobis projection exceeded finite numeric bounds")
        magnitude = np.max(np.abs(whitened), axis=1)
        nonzero = magnitude > 0
        # Every normalized component has magnitude at most one, so its square
        # is safe even when the unnormalized distance squared would overflow.
        whitened[nonzero] /= magnitude[nonzero, None]
        result[start:stop] = magnitude * np.sqrt(np.sum(whitened * whitened, axis=1))
        check()
    if not np.isfinite(result).all():
        raise ManifoldError("Mahalanobis distance exceeded finite numeric bounds")
    return result


def _linear_quantile(values, quantile):
    """The explicitly recorded linear empirical quantile, including endpoints."""
    ordered = np.sort(values)
    position = (len(ordered) - 1) * quantile
    lower = math.floor(position)
    upper = min(lower + 1, len(ordered) - 1)
    weight = position - lower
    result = float(ordered[lower] + weight * (ordered[upper] - ordered[lower]))
    if not math.isfinite(result):
        raise ManifoldError("natural-distance quantile exceeded finite numeric bounds")
    return result


def _assess(train_latents, natural_heldout_latents, edited_heldout_latents, *,
            covariance_ridge, quantile, checkpoint):
    if checkpoint is not None and not callable(checkpoint):
        raise ManifoldError("checkpoint must be callable or absent")

    def check():
        if checkpoint is not None:
            checkpoint()

    check()
    ridge = _number(covariance_ridge, "covariance_ridge")
    quantile = _number(quantile, "quantile")
    if ridge <= 0:
        raise ManifoldError("covariance_ridge must be positive")
    if not 0 <= quantile <= 1:
        raise ManifoldError("quantile must lie between zero and one")
    arrays = (
        _matrix(train_latents, "train_latents", minimum_rows=2),
        _matrix(natural_heldout_latents, "natural_heldout_latents", minimum_rows=1),
        _matrix(edited_heldout_latents, "edited_heldout_latents", minimum_rows=0),
    )
    width = arrays[0].shape[1]
    if any(array.shape[1] != width for array in arrays):
        raise ManifoldError("training, natural and edited feature widths must match")
    if sum(array.size for array in arrays) * 8 > MAX_INPUT_BYTES:
        raise ManifoldError("manifold inputs exceed their aggregate float64 byte bound")
    # Covariance formation, two score projections, and the dense symmetric
    # decomposition dominate work. This is an admission estimate, not timing.
    estimated_work = width * width * (sum(len(array) for array in arrays) + width)
    if estimated_work > MAX_WORK_ELEMENTS:
        raise ManifoldError("manifold inputs exceed the dense operation budget")
    copied = []
    for array, label in zip(arrays, ("train_latents", "natural_heldout_latents", "edited_heldout_latents"), strict=True):
        check()
        copied.append(_finite_copy(array, label))
    training, natural, edited = copied
    train_rows = len(training)
    check()
    # A scaled mean avoids overflowing a sum of large, nearly constant values.
    # Scaling is only a numerical device; the covariance below remains in raw
    # coordinates and no held-out-dependent normalization is introduced.
    magnitudes = np.max(np.abs(training), axis=0)
    magnitudes[magnitudes == 0] = 1.0
    mean = np.mean(training / magnitudes, axis=0) * magnitudes
    centered = (training - mean) / math.sqrt(train_rows)
    check()
    covariance = centered.T @ centered
    if not np.isfinite(mean).all() or not np.isfinite(covariance).all():
        raise ManifoldError("training covariance exceeded finite numeric bounds")
    # Dividing before addition avoids an unnecessary overflow in symmetrizing.
    covariance = covariance * 0.5 + covariance.T * 0.5
    check()
    eigenvalues, eigenvectors = np.linalg.eigh(covariance)
    check()
    if not np.isfinite(eigenvalues).all() or not np.isfinite(eigenvectors).all():
        raise ManifoldError("covariance decomposition exceeded finite numeric bounds")
    tolerance = 64 * np.finfo(np.float64).eps * width * float(np.max(np.abs(covariance)))
    if np.any(eigenvalues < -tolerance):
        raise ManifoldError("training covariance lost positive-semidefinite structure")
    clipped = int(np.count_nonzero(eigenvalues < 0))
    eigenvalues = np.maximum(eigenvalues, 0.0)
    regularized = eigenvalues + ridge
    if not np.isfinite(regularized).all() or np.any(regularized <= 0):
        raise ManifoldError("regularized covariance exceeded finite numeric bounds")
    denominators = np.sqrt(regularized)
    natural_distances = _distances(natural, mean, eigenvectors, denominators, check)
    edited_distances = _distances(edited, mean, eigenvectors, denominators, check)
    check()
    threshold = _linear_quantile(natural_distances, quantile)
    natural_outliers = natural_distances > threshold
    edited_outliers = edited_distances > threshold
    outlier_count = int(np.count_nonzero(edited_outliers))
    result = {
        "schema": SCHEMA,
        "settings": {
            "covariance_ridge": ridge, "covariance_convention": "population",
            "coordinates": "raw_features", "distance": "mahalanobis",
            "quantile": quantile, "quantile_method": "linear",
            "threshold_rule": "distance > natural_heldout_quantile",
            "arithmetic": "float64",
        },
        "fit": {
            "training_rows": train_rows, "features": width,
            "mean": mean.tolist(), "covariance_eigenvalues": eigenvalues.tolist(),
            "regularized_covariance_eigenvalues": regularized.tolist(),
            "roundoff_negative_eigenvalues_clipped": clipped,
        },
        "sample_counts": {"natural_heldout": len(natural), "edited_heldout": len(edited)},
        "threshold": threshold,
        "natural_distances": natural_distances.tolist(),
        "edited_distances": edited_distances.tolist(),
        "natural_outliers": natural_outliers.tolist(),
        "edited_outliers": edited_outliers.tolist(),
        "edited_in_domain": (~edited_outliers).tolist(),
        "outlier_count": outlier_count,
        "outlier_fraction": outlier_count / len(edited) if len(edited) else None,
        "outlier_fraction_unavailable_reason": "no_edited_states" if not len(edited) else None,
        "group_independence_attested": False,
        "scope": "training-only covariance distances and an empirical natural-heldout threshold; no causal-use verdict",
        "limitations": [
            "The empirical held-out threshold is not a coverage guarantee or proof of manifold membership.",
            "A scalar ridge in raw feature coordinates depends on the feature units.",
            "Group independence, preregistration and native estimator parity are not attested.",
        ],
    }
    check()
    return result


def assess_manifold(train_latents, natural_heldout_latents, edited_heldout_latents, *,
                    covariance_ridge, quantile=0.99, checkpoint=None):
    """Score natural and edited pooled latents against training statistics.

    All inputs have shape (samples, features); natural and edited sample counts
    may differ, allowing several edited arms to share one decomposition. At
    least two training and one natural held-out row are required. An empty
    edited matrix is allowed and gives empty masks and no outlier fraction.
    Distances equal to the empirical threshold are in-domain. This descriptor
    is a numerical diagnostic and never authorizes a causal-use conclusion.
    """
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            return _assess(
                train_latents, natural_heldout_latents, edited_heldout_latents,
                covariance_ridge=covariance_ridge, quantile=quantile, checkpoint=checkpoint,
            )
    except (FloatingPointError, OverflowError, np.linalg.LinAlgError, MemoryError):
        raise ManifoldError("manifold arithmetic exceeded finite numeric bounds") from None
