"""Fixed-ridge pooled erasure re-probes on explicit train and held-out rows.

Training erasure uses offline float64 transforms of captured features. The
primary held-out arm may use caller-supplied edited features; authenticating
those features and checking their edit parity belong to the caller. These
diagnostics do not select hyperparameters on validation data, attest group
exchangeability, or establish causal use.
"""

import math

import numpy as np

try:
    from .nexar_wm_factors import (
        FactorError, MAX_FEATURES, MAX_RANDOM_CONTROLS,
        MAX_SAMPLES, MAX_TARGETS, _matrix,
    )
except ImportError:
    from nexar_wm_factors import (
        FactorError, MAX_FEATURES, MAX_RANDOM_CONTROLS,
        MAX_SAMPLES, MAX_TARGETS, _matrix,
    )


SCHEMA = "frob.wm.pooled-reprobe/1"


class ReprobeError(ValueError):
    """Pooled re-probes cannot be computed from the supplied bounded inputs."""


def _number(value, label, *, minimum=0.0):
    if type(value) not in (int, float):
        raise ReprobeError(label + " must be finite")
    try:
        if not math.isfinite(value) or value < minimum:
            raise ReprobeError(label + " exceeds its finite bounds")
        return float(value)
    except OverflowError:
        raise ReprobeError(label + " exceeds its finite bounds") from None


def _vector(value, label, width):
    try:
        array = np.asarray(value)
    except (TypeError, ValueError, OverflowError):
        raise ReprobeError(label + " must be a numeric feature vector") from None
    if array.shape != (width,) or array.dtype.kind not in "fiu":
        raise ReprobeError(label + " must match the feature width")
    with np.errstate(over="raise", invalid="raise"):
        result = np.array(array, dtype=np.float64, copy=True)
    if not np.isfinite(result).all():
        raise ReprobeError(label + " must contain finite values")
    return result


def _groups(values, count, label):
    if (
        not isinstance(values, (list, tuple)) or len(values) != count
        or any(not isinstance(value, str) or not 1 <= len(value) <= 128 for value in values)
    ):
        raise ReprobeError(label + " requires one bounded group identifier per row")
    groups = {}
    for index, value in enumerate(values):
        groups.setdefault(value, []).append(index)
    return groups


def _permutation(mapping, groups, count):
    if mapping is None:
        return None
    if (
        not isinstance(mapping, dict) or set(mapping) != set(groups)
        or any(not isinstance(value, str) for value in mapping.values())
        or set(mapping.values()) != set(groups)
    ):
        raise ReprobeError("shuffle mapping must be a complete bijection of training groups")
    indices = np.empty(count, dtype=np.int64)
    for destination, rows in groups.items():
        source = mapping[destination]
        if source == destination:
            raise ReprobeError("shuffle mapping must move every training group")
        if len(rows) != len(groups[source]):
            raise ReprobeError("shuffle mapping requires equal-size source and destination groups")
        indices[rows] = groups[source]
    return indices


def _column_mean(array):
    magnitude = np.max(np.abs(array), axis=0)
    return np.mean(array / np.where(magnitude == 0, 1., magnitude), axis=0) * magnitude


def _center(array):
    # Retain the mean as an origin and a correction. Adding them before
    # scoring can round an exact midpoint to one of its training rows.
    origin = _column_mean(array)
    offsets = array - origin
    correction = _column_mean(offsets)
    return (origin, correction), offsets - correction


def _relative_to(array, center):
    origin, correction = center
    return (array - origin) - correction


def _training_targets(labels):
    # Ridge predictions are linear in each label column. Keep its binary
    # units through the fit, including for shuffled and erased readouts.
    _, exponents = np.frexp(np.max(np.abs(labels), axis=0))
    center, centered = _center(np.ldexp(labels, -exponents))
    return (*center, exponents), centered


def _svd(center, centered):
    u, singular, vt = np.linalg.svd(centered, full_matrices=False)
    if any(not np.isfinite(value).all() for value in (center, u, singular, vt)):
        raise ReprobeError("probe decomposition exceeded finite bounds")
    return center, u, singular, vt


def _ridge_filter(retained, count, ridge_alpha):
    """Evaluate s / (s^2 + count * ridge_alpha) with exact power-of-two scaling."""
    _, s_exp = np.frexp(retained)
    with np.errstate(over="ignore", under="ignore", invalid="ignore", divide="ignore"):
        if ridge_alpha == 0.0:
            gain = 1.0 / retained
        else:
            _, count_exp = np.frexp(float(count))
            _, alpha_exp = np.frexp(float(ridge_alpha))
            penalty_half_exp = (count_exp + alpha_exp + 1) // 2
            scale_exp = np.maximum(s_exp, penalty_half_exp)
            s_scaled = np.ldexp(retained, -scale_exp)
            count_scaled = np.ldexp(float(count), -count_exp)
            alpha_scaled = np.ldexp(float(ridge_alpha), count_exp - 2 * scale_exp)
            denom_scaled = s_scaled * s_scaled + count_scaled * alpha_scaled
            if not np.isfinite(denom_scaled).all() or np.any(denom_scaled <= 0):
                raise ReprobeError("probe ridge denominator exceeded finite positive bounds")
            gain = np.ldexp(s_scaled / denom_scaled, -scale_exp)
    if not np.isfinite(gain).all() or np.any(gain < 0):
        raise ReprobeError("probe ridge denominator exceeded finite positive bounds")
    return gain


def _ridge_weights(decomposition, centered_targets, ridge_alpha, cutoff):
    _center_value, left, singular, right = decomposition
    keep = singular > cutoff
    count = centered_targets.shape[0]
    if not np.any(keep):
        return np.zeros((right.shape[1], centered_targets.shape[1])), 0
    retained = singular[keep]
    gain = _ridge_filter(retained, count, ridge_alpha)
    with np.errstate(over="ignore", invalid="ignore"):
        weights = right[keep].T @ (gain[:, None] * (left[:, keep].T @ centered_targets))
    if not np.isfinite(weights).all():
        raise ReprobeError("probe coefficients exceeded finite bounds")
    return weights, int(np.sum(keep))


def _two_sum(left, right):
    """Return a rounded sum and its lost low part (Knuth's TwoSum)."""
    total = left + right
    part = total - left
    return total, (left - (total - part)) + (right - part)


def _residuals(target, prediction, origin, correction, unit):
    # A rounded raw prediction loses small deviations around a large mean.
    # Conversely, centering a tiny held-out label on that mean can erase it
    # if the fitted prediction cancels the intercept. Keep both parts.
    high, low = _two_sum(prediction, origin)
    high, low = _two_sum(high, low + correction)
    with np.errstate(over="ignore"):
        if not np.isfinite(np.ldexp(high, unit)).all():
            raise ReprobeError("held-out predictions exceeded finite bounds")

    # Align each pair independently before subtracting. Only the errors
    # share a scale, so an exact match cannot flush a smaller row's error.
    _, observed = np.frexp(target)
    _, fitted = np.frexp(high)
    fitted += unit
    common = np.maximum(observed, fitted)
    common = np.where(high == 0, observed, np.where(target == 0, fitted, common))
    difference = np.ldexp(high, unit - common) - np.ldexp(target, -common)
    mantissa, exponent = np.frexp(difference + np.ldexp(low, unit - common))
    exponent += common
    nonzero = mantissa != 0
    shift = int(np.max(exponent[nonzero])) if np.any(nonzero) else 0
    return np.ldexp(mantissa, exponent - shift), shift


def _scores(targets, predictions, training_center):
    """Score centered predictions without rounding a raw intercept or prediction."""
    if targets.shape != predictions.shape or not np.isfinite(predictions).all():
        raise ReprobeError("held-out predictions have invalid shape or finite values")
    origins, corrections, units = training_center
    results = []
    for column in range(targets.shape[1]):
        target = targets[:, column]
        prediction = predictions[:, column]
        # Center in power-of-two units. The raw span may overflow, or its
        # mean may fall between two subnormal numbers.
        exponent = math.frexp(float(np.max(np.abs(target))))[1]
        _, centered = _center(np.ldexp(target, -exponent))
        target_scale = float(np.max(np.abs(centered)))

        residual, shift = _residuals(
            target, prediction, origins[column], corrections[column], int(units[column]),
        )
        residual_scale = float(np.max(np.abs(residual)))
        residual_power = 0.0 if residual_scale == 0 else float(
            np.mean((residual / residual_scale) ** 2)
        )
        rmse = math.ldexp(residual_scale * math.sqrt(residual_power), shift)
        if target_scale == 0:
            r2, reason = None, "constant_heldout_target"
        else:
            target_power = float(np.mean((centered / target_scale) ** 2))
            ratio = math.ldexp(residual_scale, shift - exponent) / target_scale
            # Apply the power ratio before squaring the scale ratio.
            r2, reason = 1.0 - ratio * (ratio * (residual_power / target_power)), None
        if not math.isfinite(rmse) or (r2 is not None and not math.isfinite(r2)):
            raise ReprobeError("held-out scores exceeded finite bounds")
        results.append({"r2": r2, "rmse": rmse, "r2_unavailable_reason": reason})
    return results


def _assess(
    train_latents, train_targets, heldout_latents, heldout_targets, *,
    u, v, anchor, scale, train_groups, heldout_groups, ridge_alpha,
    random_controls, rank_rtol, shuffle_group_permutation,
    erasure_margin, null_r2_limit, observed_heldout_erased, checkpoint,
):
    if checkpoint is not None and not callable(checkpoint):
        raise ReprobeError("checkpoint must be callable or absent")

    def check():
        if checkpoint is not None:
            checkpoint()

    check()
    ridge_alpha = _number(ridge_alpha, "ridge_alpha")
    rank_rtol = _number(rank_rtol, "rank_rtol")
    if not 0 < rank_rtol < 1:
        raise ReprobeError("rank_rtol must lie strictly between zero and one")
    margin = _number(erasure_margin, "erasure_margin")
    null_limit = _number(null_r2_limit, "null_r2_limit")
    training = _matrix(train_latents, "train_latents", max_rows=MAX_SAMPLES, max_columns=MAX_FEATURES)
    heldout = _matrix(heldout_latents, "heldout_latents", max_rows=MAX_SAMPLES, max_columns=MAX_FEATURES)
    labels = _matrix(train_targets, "train_targets", max_rows=MAX_SAMPLES, max_columns=MAX_TARGETS, allow_vector=True)
    heldout_labels = _matrix(heldout_targets, "heldout_targets", max_rows=MAX_SAMPLES, max_columns=MAX_TARGETS, allow_vector=True)
    if (
        training.shape[0] < 2 or labels.shape[0] != training.shape[0]
        or heldout_labels.shape[0] != heldout.shape[0]
        or heldout.shape[1] != training.shape[1] or labels.shape[1] != heldout_labels.shape[1]
    ):
        raise ReprobeError("training, held-out and target matrix shapes are incompatible")
    observed = None
    if observed_heldout_erased is not None:
        observed = _matrix(
            observed_heldout_erased, "observed_heldout_erased",
            max_rows=MAX_SAMPLES, max_columns=MAX_FEATURES,
        )
        if observed.shape != heldout.shape:
            raise ReprobeError("observed held-out erasure must match the held-out feature shape")
    train_group_rows = _groups(train_groups, len(training), "train_groups")
    heldout_group_rows = _groups(heldout_groups, len(heldout), "heldout_groups")
    if set(train_group_rows) & set(heldout_group_rows):
        raise ReprobeError("training and held-out groups overlap")
    permutation = _permutation(shuffle_group_permutation, train_group_rows, len(training))
    width = training.shape[1]
    anchor = _vector(anchor, "anchor", width)
    scale = _vector(scale, "scale", width)
    if np.any(scale <= 0):
        raise ReprobeError("normalization scales must be positive")

    def factors(first, second):
        first = _matrix(first, "u", max_rows=MAX_FEATURES, max_columns=MAX_TARGETS)
        second = _matrix(second, "v", max_rows=MAX_FEATURES, max_columns=MAX_TARGETS)
        if first.shape != second.shape or first.shape[0] != width or first.shape[1] > width:
            raise ReprobeError("erasure factors have incompatible shapes")
        return first, second

    u, v = factors(u, v)
    if not isinstance(random_controls, (list, tuple)) or len(random_controls) > MAX_RANDOM_CONTROLS:
        raise ReprobeError("random controls exceed their count bound")
    controls, names = [], set()
    for arm in random_controls:
        if not isinstance(arm, dict) or set(arm) != {"name", "u", "v"}:
            raise ReprobeError("random controls require exactly name, u and v")
        name = arm["name"]
        if not isinstance(name, str) or not 1 <= len(name) <= 128 or name.casefold() in names:
            raise ReprobeError("random control names must be bounded and unique")
        first, second = factors(arm["u"], arm["v"])
        if first.shape != u.shape:
            raise ReprobeError("random controls must match the primary factor shape")
        names.add(name.casefold())
        controls.append((name, first, second))

    check()
    train_z, heldout_z = (training - anchor) / scale, (heldout - anchor) / scale
    del training, heldout
    if observed is not None:
        observed = (observed - anchor) / scale
        if not np.isfinite(observed).all():
            raise ReprobeError("observed held-out normalization exceeded finite bounds")
    if not np.isfinite(train_z).all() or not np.isfinite(heldout_z).all():
        raise ReprobeError("frozen normalization exceeded finite bounds")
    target_center, centered_targets = _training_targets(labels)
    check()
    baseline_svd = _svd(*_center(train_z))
    check()
    reference_singular = float(baseline_svd[2][0]) if baseline_svd[2].size else 0.0
    cutoff = rank_rtol * max(1.0, reference_singular)

    def fit_score(decomposition, heldout_features, fit_targets):
        check()
        coefficients, rank = _ridge_weights(decomposition, fit_targets, ridge_alpha, cutoff)
        check()
        predictions = _relative_to(heldout_features, decomposition[0]) @ coefficients
        # Held-out labels are consumed only after the complete training fit.
        result = {"effective_rank": rank, "targets": _scores(heldout_labels, predictions, target_center)}
        check()
        return result

    baseline = fit_score(baseline_svd, heldout_z, centered_targets)

    def erased_score(first, second, observed_features=None):
        check()
        # The raw affine edit maps into the frozen training coordinates. Do not
        # standardize each erased column again: that amplifies roundoff signal.
        standard_u, standard_v = first / scale[:, None], second * scale[:, None]
        if not np.isfinite(standard_u).all() or not np.isfinite(standard_v).all():
            raise ReprobeError("factor conversion exceeded finite bounds")
        edited_train = train_z - (train_z @ standard_v) @ standard_u.T
        edited_heldout = (
            heldout_z - (heldout_z @ standard_v) @ standard_u.T
            if observed_features is None else observed_features
        )
        if not np.isfinite(edited_train).all() or not np.isfinite(edited_heldout).all():
            raise ReprobeError("pooled erasure exceeded finite bounds")
        check()
        decomposition = _svd(*_center(edited_train))
        check()
        return fit_score(decomposition, edited_heldout, centered_targets)

    erased = erased_score(u, v, observed)
    random_results = [{"name": name, **erased_score(first, second)} for name, first, second in controls]
    shuffle = {
        "available": permutation is not None,
        "reason": "no_group_permutation_supplied" if permutation is None else None,
        "group_mapping": None if permutation is None else dict(sorted(shuffle_group_permutation.items())),
        "row_permutation": None if permutation is None else permutation.tolist(),
        "moved_groups": 0 if permutation is None else len(train_group_rows),
        "changed_target_columns": None,
    }
    null = None
    if permutation is not None:
        check()
        changed = np.any(labels[permutation] != labels, axis=0)
        shuffle["changed_target_columns"] = changed.tolist()
        if np.any(changed):
            # A bijection preserves the training target mean exactly; reuse the
            # same centered rows and original-feature SVD for the null fit.
            null = fit_score(baseline_svd, heldout_z, centered_targets[permutation])
        else:
            shuffle.update(available=False, reason="shuffled_targets_unchanged")
        check()

    checks = []
    for index, erased_target in enumerate(erased["targets"]):
        erasure_r2 = erased_target["r2"]
        null_r2 = None if null is None else null["targets"][index]["r2"]
        reason = erased_target["r2_unavailable_reason"]
        null_passed = None
        threshold = None
        passed = None
        status = "unavailable"
        if reason is None:
            if not shuffle["available"]:
                reason = shuffle["reason"]
            elif not shuffle["changed_target_columns"][index]:
                reason = "shuffled_targets_unchanged"
            elif null_r2 is None:
                reason = null["targets"][index]["r2_unavailable_reason"]
            else:
                null_passed = null_r2 <= null_limit
                if not null_passed:
                    reason = "shuffled_null_exceeds_limit"
                else:
                    threshold = null_r2 + margin
                    if not math.isfinite(threshold):
                        raise ReprobeError("erasure diagnostic threshold exceeded finite bounds")
                    passed = erasure_r2 <= threshold
                    status = "pass" if passed else "fail"
                    reason = None if passed else "erased_score_exceeds_null_margin"
        checks.append({
            "target": index, "status": status, "reason": reason, "erased_r2": erasure_r2,
            "null_r2": null_r2, "threshold": threshold, "passed": passed,
            "null_control_passed": null_passed,
        })
    check()
    return {
        "schema": SCHEMA,
        "settings": {
            "ridge_alpha": ridge_alpha, "ridge_convention": "population_covariance",
            "rank_rtol": rank_rtol, "svd_cutoff": cutoff,
            "reference_singular_value": reference_singular,
            "validation_selection_performed": False,
            "normalization": "frozen_original_training_anchor_scale",
            "erasure_margin": margin, "null_r2_limit": null_limit,
            "arithmetic": "float64", "full_erasure_alpha": 1.0,
            "primary_heldout_erasure_source": (
                "analytic_affine_erasure" if observed is None else "caller_supplied_edited_features"
            ),
            "observed_heldout_erasure_parity_verified": False,
        },
        "split": {
            "train_rows": len(labels), "heldout_rows": len(heldout_labels),
            "train_groups": sorted(train_group_rows), "heldout_groups": sorted(heldout_group_rows),
        },
        "baseline": baseline, "erased": erased, "random_controls": random_results,
        "shuffle": shuffle, "null": null, "checks": checks,
        "group_provenance_attested": False, "shuffle_exchangeability_attested": False,
        "token_level_erasure_verified": False,
        "scope": (
            "fixed-ridge conditional diagnostics from offline transforms of captured pooled latents; "
            "no edited-checkpoint token verification, validation-selected probe or causal-use verdict"
            if observed is None else
            "fixed-ridge conditional diagnostics with analytically erased training features and "
            "caller-supplied edited held-out features; no feature authentication, edit-parity "
            "verification, validation-selected probe or causal-use verdict"
        ),
    }


def assess_pooled_erasure(
    train_latents, train_targets, heldout_latents, heldout_targets, *,
    u, v, anchor, scale, train_groups, heldout_groups, ridge_alpha,
    random_controls=(), rank_rtol=1e-10, shuffle_group_permutation=None,
    erasure_margin=.02, null_r2_limit=.05, observed_heldout_erased=None, checkpoint=None,
):
    """Train-refit baseline, erased and random probes; score held-out targets.

    Ridge alpha is added to population covariance, equivalent to N*alpha in
    the unnormalized normal equations. A supplied shuffle mapping must move
    every whole training group to an equal-size group bijectively, preserving
    internal row order and joint target rows. No mapping means no null claim.
    When supplied, ``observed_heldout_erased`` replaces the analytic primary
    held-out transform. It never enters a fit, normalization, or baseline/null
    control; the caller must authenticate its source and verify edit parity.
    The optional callback checks stage deadlines; an external envelope bounds
    atomic NumPy/LAPACK operations. Native probe bitwise parity is not claimed.
    """
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            return _assess(
                train_latents, train_targets, heldout_latents, heldout_targets,
                u=u, v=v, anchor=anchor, scale=scale, train_groups=train_groups,
                heldout_groups=heldout_groups, ridge_alpha=ridge_alpha,
                random_controls=random_controls, rank_rtol=rank_rtol,
                shuffle_group_permutation=shuffle_group_permutation,
                erasure_margin=erasure_margin, null_r2_limit=null_r2_limit,
                observed_heldout_erased=observed_heldout_erased, checkpoint=checkpoint,
            )
    except FactorError as error:
        raise ReprobeError(str(error)) from None
    except (FloatingPointError, OverflowError, np.linalg.LinAlgError, MemoryError):
        raise ReprobeError("pooled re-probe arithmetic exceeded finite numeric bounds") from None
