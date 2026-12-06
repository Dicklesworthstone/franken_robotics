"""Measure retained code using one readout fitted on natural training rows.

The same frozen ridge coefficients score natural and edited held-out states at
one caller-selected tap. Successful prediction demonstrates code accessible to
that readout. A small retention ratio cannot establish that information is absent:
an edit may rotate a code so a different readout would recover it. This is not an
edited-training re-probe, a causal-use verdict, or an attestation of layer order.

Array copies and estimated dense work are bounded before decomposition. Stage
callbacks provide cooperative cancellation; callers must also bound atomic
NumPy/LAPACK operations and their thread count with the external machine envelope.
"""

import math

import numpy as np

try:
    from .nexar_wm_factors import MAX_FEATURES, MAX_RANDOM_CONTROLS, MAX_SAMPLES, MAX_TARGETS
    from .nexar_wm_reprobe import ReprobeError, _center, _groups, _number, _ridge_weights, _scores, _svd
except ImportError:
    from nexar_wm_factors import MAX_FEATURES, MAX_RANDOM_CONTROLS, MAX_SAMPLES, MAX_TARGETS
    from nexar_wm_reprobe import ReprobeError, _center, _groups, _number, _ridge_weights, _scores, _svd


SCHEMA = "frob.wm.probe-retention/1"
MAX_INPUT_BYTES = 256 * 1024 * 1024
MAX_DENSE_WORK = 2**31


class RetentionError(ValueError):
    """Inputs cannot support a bounded frozen-readout retention diagnostic."""


def _matrix(value, label, *, targets=False):
    try:
        array = np.asarray(value)
    except (TypeError, ValueError, OverflowError):
        raise RetentionError(label + " must be a numeric matrix") from None
    if targets and array.ndim == 1:
        array = array[:, None]
    if (array.ndim != 2 or not 1 <= array.shape[0] <= MAX_SAMPLES
            or not 1 <= array.shape[1] <= (MAX_TARGETS if targets else MAX_FEATURES)
            or array.dtype.kind not in "iuf"):
        raise RetentionError(label + " has an unsupported shape or dtype")
    return array


def _finite_copy(array):
    result = np.array(array, dtype=np.float64, order="C", copy=True)
    if not np.isfinite(result).all():
        raise RetentionError("probe retention inputs must contain finite values")
    return result


def _retention(score, baseline):
    result = dict(score)
    before, after = baseline["r2"], score["r2"]
    if before is None:
        ratio, reason = None, "baseline_r2_unavailable"
    elif not math.isfinite(before) or before <= 0:
        ratio, reason = None, "nonpositive_or_nonfinite_baseline_r2"
    elif after is None:
        ratio, reason = None, "edited_r2_unavailable"
    else:
        ratio, reason = after / before, None
        if not math.isfinite(ratio):
            ratio, reason = None, "nonfinite_retention_ratio"
    result.update(retention_ratio=ratio, retention_ratio_unavailable_reason=reason)
    return result


def _assess(train_latents, train_targets, heldout_latents, heldout_targets, edited_heldout_latents,
            *, train_groups, heldout_groups, ridge_alpha, rank_rtol, arm_names, checkpoint):
    if checkpoint is not None and not callable(checkpoint):
        raise RetentionError("checkpoint must be callable or absent")

    def check():
        if checkpoint is not None:
            checkpoint()

    check()
    ridge_alpha = _number(ridge_alpha, "ridge_alpha")
    rank_rtol = _number(rank_rtol, "rank_rtol")
    if not 0 < rank_rtol < 1:
        raise RetentionError("rank_rtol must lie strictly between zero and one")
    if (not isinstance(arm_names, (list, tuple)) or not 1 <= len(arm_names) <= MAX_RANDOM_CONTROLS + 1
            or any(not isinstance(name, str) or not 1 <= len(name) <= 128 for name in arm_names)
            or len({name.casefold() for name in arm_names}) != len(arm_names)):
        raise RetentionError("arm_names must be bounded, nonempty, and unique ignoring case")
    training = _matrix(train_latents, "train_latents")
    labels = _matrix(train_targets, "train_targets", targets=True)
    natural = _matrix(heldout_latents, "heldout_latents")
    heldout_labels = _matrix(heldout_targets, "heldout_targets", targets=True)
    edited = np.asarray(edited_heldout_latents)
    if (edited.ndim != 3 or edited.dtype.kind not in "iuf"
            or edited.shape != (len(natural), len(arm_names), natural.shape[1])):
        raise RetentionError("edited heldout latents must have matching [cases, arms, features] dimensions")
    if (len(training) < 2 or len(labels) != len(training) or len(heldout_labels) != len(natural)
            or natural.shape[1] != training.shape[1] or heldout_labels.shape[1] != labels.shape[1]):
        raise RetentionError("training, heldout, and target dimensions do not match")
    train_group_rows = _groups(train_groups, len(training), "train_groups")
    heldout_group_rows = _groups(heldout_groups, len(natural), "heldout_groups")
    if set(train_group_rows) & set(heldout_group_rows):
        raise RetentionError("training and heldout groups overlap")
    arrays = training, labels, natural, heldout_labels, edited
    input_bytes = sum(max(array.nbytes, array.size * 8) for array in arrays)
    if input_bytes > MAX_INPUT_BYTES:
        raise RetentionError("probe retention inputs exceed their aggregate float64 byte bound")
    count, width = training.shape
    target_count = labels.shape[1]
    rank_bound = min(count, width)
    estimated_work = (count * width * rank_bound + count * target_count * rank_bound
                      + len(natural) * (1 + len(arm_names)) * width * target_count)
    if estimated_work > MAX_DENSE_WORK:
        raise RetentionError("probe retention inputs exceed their dense operation bound")
    copied = []
    for array in arrays:
        check()
        copied.append(_finite_copy(array))
    training, labels, natural, heldout_labels, edited = copied
    check()
    train_mean, centered_train = _center(training)
    # Normalize first when computing standard deviations: directly squaring
    # large finite latents may overflow even when their population std is finite.
    magnitude = np.max(np.abs(centered_train), axis=0)
    nonconstant = magnitude > 0
    scale = np.ones(width, dtype=np.float64)
    scale[nonconstant] = magnitude[nonconstant] * np.sqrt(np.mean(
        (centered_train[:, nonconstant] / magnitude[nonconstant]) ** 2, axis=0,
    ))
    if not np.isfinite(train_mean).all() or not np.isfinite(scale).all() or np.any(scale <= 0):
        raise RetentionError("training normalization exceeded finite positive bounds")
    standardized_train = centered_train / scale
    target_mean, centered_targets = _center(labels)
    check()
    decomposition = _svd(standardized_train)
    check()
    reference_singular = float(decomposition[2][0]) if decomposition[2].size else 0.
    cutoff = rank_rtol * max(1., reference_singular)
    coefficients, effective_rank = _ridge_weights(decomposition, centered_targets, ridge_alpha, cutoff)
    intercept = target_mean - decomposition[0] @ coefficients
    if not np.isfinite(intercept).all():
        raise RetentionError("frozen probe intercept exceeded finite bounds")
    check()

    def score(features):
        check()
        predictions = ((features - train_mean) / scale) @ coefficients + intercept
        result = _scores(heldout_labels, predictions)
        check()
        return result

    baseline = {"targets": score(natural)}
    arms = []
    for index, name in enumerate(arm_names):
        scores = score(edited[:, index, :])
        arms.append({"name": name, "targets": [
            _retention(after, before) for after, before in zip(scores, baseline["targets"], strict=True)
        ]})
    check()
    return {
        "schema": SCHEMA, "baseline": baseline, "arms": arms,
        "fit": {
            "source": "natural_training_rows_only", "readout_count": 1,
            "normalization": {"mean": train_mean.tolist(), "scale": scale.tolist(),
                              "variance_convention": "population",
                              "constant_feature_scale": 1.,
                              "constant_feature_indices": np.flatnonzero(~nonconstant).tolist()},
            "readout_coordinates": "(raw_features - train_mean) / train_scale",
            "effective_rank": effective_rank, "singular_value_cutoff": cutoff,
        },
        "settings": {"ridge_alpha": ridge_alpha, "ridge_convention": "population_covariance",
                     "rank_rtol": rank_rtol, "arm_names": list(arm_names),
                     "estimated_dense_work": estimated_work, "input_float64_bytes": input_bytes},
        "split": {"train_rows": count, "heldout_rows": len(natural),
                  "train_groups": len(train_group_rows), "heldout_groups": len(heldout_group_rows),
                  "target_count": target_count, "feature_count": width,
                  "group_overlap_absent": True},
        "edited_checkpoint_taps_verified": False, "downstream_order_attested": False,
        "self_repair_verdict": None, "causal_use_verdict": None,
        "limitations": [
            "A frozen natural-training readout measures accessible retained code; low retention does not exclude a changed or nonlinear code.",
            "No readout is refitted on edited training activations, and no self-repair absence is inferred.",
            "R2 and retention ratios are descriptive heldout scores without bootstrap uncertainty or validation-selected hyperparameters.",
            "The caller must authenticate retained activations and identify tap selection; layer ordering and model identity are not attested here.",
        ],
        "scope": "one frozen natural-training ridge readout applied to natural and each edited heldout arm; no causal-use or self-repair verdict",
    }


def assess_probe_retention(train_latents, train_targets, heldout_latents, heldout_targets,
                           edited_heldout_latents, *, train_groups, heldout_groups,
                           ridge_alpha, rank_rtol=1e-10, arm_names, checkpoint=None):
    """Score a single frozen train-only readout on natural and edited latents.

    Edited features have shape ``[heldout rows, arms, features]``. Natural and
    edited heldout rows share targets and declared groups. Target vectors are
    accepted as one-column matrices. Population normalization, the intercept,
    and all coefficients use natural training rows exclusively. Retention is
    edited R2 / natural R2 only when natural R2 is finite and positive; negative
    ratios remain negative, and unavailable ratios carry an explicit reason.
    """
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            return _assess(train_latents, train_targets, heldout_latents, heldout_targets,
                           edited_heldout_latents, train_groups=train_groups, heldout_groups=heldout_groups,
                           ridge_alpha=ridge_alpha, rank_rtol=rank_rtol, arm_names=arm_names,
                           checkpoint=checkpoint)
    except RetentionError:
        raise
    except ReprobeError as error:
        raise RetentionError(str(error)) from None
    except (TypeError, ValueError, OverflowError, FloatingPointError, MemoryError, np.linalg.LinAlgError):
        raise RetentionError("probe retention inputs or arithmetic exceeded numeric bounds") from None
