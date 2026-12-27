"""Train-normalized checkpoint effects and grouped paired log-ratio bounds.

This Python worker implementation follows N38a-08's arithmetic; the planned
canonical native estimator is absent, and native bitwise parity is not claimed.
A bound is conditional on the fitted factors, training normalization and fixed
random-control draws. Group independence and causal use are not established.
"""

import math
import statistics
from functools import lru_cache

import numpy as np

MAX_SAMPLES = 65536
MAX_RANDOM_CONTROLS = 64
MAX_ARRAY_BYTES = 256 * 1024 * 1024
MAX_DF = MAX_SAMPLES - 1
SCHEMA = "frob.wm.effect-comparison/1"
_MIN_PAIRS = 10


class EffectError(ValueError):
    """Effect measurements cannot support the requested finite calculation."""


def _array(value, label, *, max_rank):
    try:
        raw = np.asarray(value)
        if (
            raw.dtype.kind not in "fiu" or not 1 <= raw.ndim <= max_rank
            or any(size == 0 for size in raw.shape) or raw.shape[0] > MAX_SAMPLES
            or raw.size > MAX_ARRAY_BYTES // 8
        ):
            raise EffectError(label + " exceeds numeric shape or byte bounds")
        result = np.asarray(raw, dtype=np.float64)
        if not np.isfinite(result).all():
            raise EffectError(label + " must contain finite real values")
        return result
    except EffectError:
        raise
    except (ValueError, TypeError, OverflowError, MemoryError):
        raise EffectError(label + " cannot be represented within numeric bounds") from None


def _positive(value, label):
    if isinstance(value, (bool, np.bool_)) or not isinstance(value, (int, float, np.integer, np.floating)):
        raise EffectError(label + " must be a finite positive number")
    try:
        number = float(value)
        if not math.isfinite(number) or number <= 0:
            raise EffectError(label + " must be a finite positive number")
        return number
    except (OverflowError, ValueError):
        raise EffectError(label + " must be a finite positive number") from None


def train_head_variance(train_outputs):
    """Fit population trace covariance from training outputs only.

    For an N x ... tensor, all trailing axes constitute one output vector.
    The scalar denominator is mean_i ||head_i - training_mean||^2. Constant
    heads and variances outside finite positive float64 representation refuse.
    """
    array = _array(train_outputs, "training head outputs", max_rank=7)
    count = array.shape[0]
    if count < 2:
        raise EffectError("head variance requires at least two training outputs")
    flat = array.reshape(count, -1)
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            # Differences to an observed row preserve exact constant columns,
            # including decimal constants whose ordinary mean rounds slightly.
            offsets = flat - flat[0]
            mean_offset = np.mean(offsets, axis=0)
            mean = flat[0] + mean_offset
            centered = offsets - mean_offset
            scale = float(np.max(np.abs(centered)))
            if scale == 0:
                raise EffectError("training head variance is zero")
            normalized = centered / scale
            unit_variance = float(np.mean(np.sum(normalized * normalized, axis=1)))
            variance = scale * (scale * unit_variance)
        if not math.isfinite(variance) or variance <= 0 or not np.isfinite(mean).all():
            raise EffectError("training head variance overflowed or underflowed")
    except (FloatingPointError, OverflowError):
        raise EffectError("training head moments exceed finite numeric bounds") from None
    return {
        "mean": mean.reshape(array.shape[1:]), "variance": variance,
        "train_rows": count, "output_shape": list(array.shape[1:]),
        "convention": "population_trace_covariance",
    }


def normalized_head_effects(baseline_outputs, edited_outputs, *, variance):
    """Return per-window squared Euclidean changes / fitted train variance."""
    denominator = _positive(variance, "training head variance")
    baseline = _array(baseline_outputs, "baseline head outputs", max_rank=7)
    edited = _array(edited_outputs, "edited head outputs", max_rank=7)
    if baseline.shape != edited.shape:
        raise EffectError("baseline and edited head shapes differ")
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            scaled = (edited - baseline).reshape(baseline.shape[0], -1) / math.sqrt(denominator)
            # Individual squares can round to zero while their sum still
            # fits. Work in power-of-two units independently for each row.
            _, exponents = np.frexp(np.max(np.abs(scaled), axis=1))
            np.ldexp(scaled, -exponents[:, None], out=scaled)
            effects = np.ldexp(np.sum(scaled * scaled, axis=1), 2 * exponents)
        if not np.isfinite(effects).all():
            raise EffectError("normalized head effects exceed finite numeric bounds")
        return effects
    except (FloatingPointError, OverflowError):
        raise EffectError("normalized head effects exceed finite numeric bounds") from None


def _beta_fraction(a, b, x):
    """Modified Lentz continued fraction for the incomplete beta function."""
    tiny = 1e-300
    qab, qap, qam = a + b, a + 1.0, a - 1.0
    c = 1.0
    d = 1.0 - qab * x / qap
    if abs(d) < tiny:
        d = math.copysign(tiny, d)
    d = 1.0 / d
    result = d
    for index in range(1, 10001):
        twice = 2.0 * index
        coefficient = index * (b - index) * x / ((qam + twice) * (a + twice))
        d, c = 1.0 + coefficient * d, 1.0 + coefficient / c
        if abs(d) < tiny:
            d = math.copysign(tiny, d)
        if abs(c) < tiny:
            c = math.copysign(tiny, c)
        d = 1.0 / d
        result *= d * c
        coefficient = -(a + index) * (qab + index) * x / ((a + twice) * (qap + twice))
        d, c = 1.0 + coefficient * d, 1.0 + coefficient / c
        if abs(d) < tiny:
            d = math.copysign(tiny, d)
        if abs(c) < tiny:
            c = math.copysign(tiny, c)
        d = 1.0 / d
        change = d * c
        result *= change
        if not math.isfinite(result):
            raise EffectError("Student quantile beta calculation exceeded finite bounds")
        if abs(change - 1.0) <= 8 * np.finfo(np.float64).eps:
            return result
    raise EffectError("Student quantile beta calculation did not converge")


def _regularized_beta(a, b, x):
    if x <= 0:
        return 0.0
    if x >= 1:
        return 1.0
    prefactor = math.exp(
        math.lgamma(a + b) - math.lgamma(a) - math.lgamma(b)
        + a * math.log(x) + b * math.log1p(-x)
    )
    if x < (a + 1.0) / (a + b + 2.0):
        result = prefactor * _beta_fraction(a, b, x) / a
    else:
        result = 1.0 - prefactor * _beta_fraction(b, a, 1.0 - x) / b
    if not math.isfinite(result) or not 0 <= result <= 1:
        raise EffectError("Student quantile beta calculation left probability bounds")
    return result


@lru_cache(maxsize=256)
def _student_t95(df):
    def tail(value):
        x = df / (df + value * value)
        return 0.5 * _regularized_beta(df / 2.0, 0.5, x)

    low, high = 0.0, 2.0
    while tail(high) > 0.05:
        high *= 2
        if high > 128:
            raise EffectError("Student quantile could not be bracketed")
    while high - low > 1e-9:
        midpoint = (low + high) / 2
        if tail(midpoint) > 0.05:
            low = midpoint
        else:
            high = midpoint
    # Retain the upper bracket and add a 1e-9 upward numerical allowance for
    # beta evaluation. References test the entire public df range at its edges
    # and every df 9..120; no finite-precision proof of native parity is claimed.
    return math.nextafter(high + 1e-9, math.inf)


def student_t95(df):
    """One-sided 95% Student quantile, inverse-beta upper bracket rounded up."""
    if type(df) is not int or not 1 <= df <= MAX_DF:
        raise EffectError("Student degrees of freedom exceed their positive integer bound")
    try:
        return _student_t95(df)
    except (OverflowError, ValueError, ZeroDivisionError):
        raise EffectError("Student quantile calculation failed") from None


def paired_ratio_bounds(a, b):
    """Paired a/b bounds; n>=10, one-sided 95% at each endpoint.

    The symmetric interval has central coverage 90%, conditional on the usual
    independent approximately symmetric log-ratio sampling model. Constant
    ratios return the input ratio exactly at both endpoints.
    """
    left, right = _array(a, "numerator effects", max_rank=1), _array(b, "denominator effects", max_rank=1)
    if left.shape != right.shape:
        raise EffectError("paired arms must have equal shapes")
    count = left.size
    if count < _MIN_PAIRS:
        raise EffectError("paired bounds require at least ten inference units")
    if np.any(left <= 0) or np.any(right <= 0):
        raise EffectError("paired ratio measurements must be positive")
    with np.errstate(over="ignore", under="ignore", invalid="ignore"):
        ratios = left / right
    normal_min = np.finfo(np.float64).tiny
    exact = bool(np.isfinite(ratios).all() and np.all(ratios > 0) and np.all(ratios == ratios[0]))
    if exact and ratios[0] < normal_min:
        # Distinct ratios can round to the same subnormal. Lifting the
        # numerator by 53 bits puts every positive such quotient in the
        # normal range, even at the half-ulp boundary.
        lifted = np.ldexp(left, 53) / right
        exact = bool(np.all(lifted == lifted[0]))
        # Equal quotients may come from very different operand scales.
        # Take the log of their shared lifted value once.
        mean = math.log(float(lifted[0])) - 53 * math.log(2.)
    elif exact:
        mean = math.log(float(ratios[0]))
    if exact:
        point = lower = upper = float(ratios[0])
        sd = 0.0
    else:
        # Direct division is accurate near one. Even a nonzero subnormal
        # quotient may have lost most of its precision before the log.
        with np.errstate(divide="ignore", over="ignore", under="ignore", invalid="ignore"):
            normal = np.isfinite(ratios) & (ratios >= normal_min)
            logs = np.where(normal, np.log(ratios), np.log(left) - np.log(right))
        # Subtracting the first log before summation can erase small terms
        # when large reciprocal pairs cancel. Center only for dispersion,
        # correcting for the rounding of the mean for tightly spaced logs.
        mean = math.fsum(logs) / count
        offsets = [float(value) - mean for value in logs]
        offset_mean = math.fsum(offsets) / count
        sd = math.sqrt(math.fsum((value - offset_mean) ** 2 for value in offsets) / (count - 1))
        margin = student_t95(count - 1) * sd / math.sqrt(count)
        try:
            point, lower, upper = math.exp(mean), math.exp(mean - margin), math.exp(mean + margin)
        except OverflowError:
            raise EffectError("paired ratio endpoints exceed finite bounds") from None
        if not all(math.isfinite(value) and value > 0 for value in (point, lower, upper)):
            raise EffectError("paired ratio endpoints overflowed or underflowed")
    return {
        "n": count, "df": count - 1, "mean_ln": mean, "sd_ln": sd,
        "t": student_t95(count - 1), "geometric_mean": point,
        "lower_bound": lower, "upper_bound": upper,
        "one_sided_level": 0.95, "central_coverage": 0.90,
    }


def _positive_mean(values, axis):
    """Average clips or control arms independently of their input order."""
    # statistics.mean sums the exact ratios of Python floats before dividing.
    # Even a finite mean can have an overflowing sum, and rounding the sum
    # first can move the A/A lower bound across its strict cutoff.
    if values.shape[axis] == 1:
        result = np.squeeze(values, axis=axis)
    elif values.ndim == 1:
        result = statistics.mean(values.tolist())
    else:
        rows = np.moveaxis(values, axis, -1)
        result = np.fromiter(
            (statistics.mean(row.tolist()) for row in rows), dtype=np.float64, count=len(rows),
        )
    if not np.isfinite(result).all() or np.any(result <= 0):
        raise EffectError("aggregated effects exceed finite positive bounds")
    return result


def compare_effects(
    primary_effects, random_effects, *, effect_floor, group_ids,
    pairing_unit="group", aa_arm=0,
):
    """Compare normalized effects, respecting the declared inference unit.

    Each effect is floored before random-control and within-group averaging.
    Group mode weights each declared group once, regardless of window count.
    Clip mode with repeated groups provides descriptive effects but no bound.
    R controls are fixed draws, never additional independent sample units.
    """
    floor = _positive(effect_floor, "effect floor")
    primary = _array(primary_effects, "primary effects", max_rank=1)
    random = _array(random_effects, "random effects", max_rank=2)
    if random.ndim != 2 or random.shape[0] != primary.size or not 1 <= random.shape[1] <= MAX_RANDOM_CONTROLS:
        raise EffectError("random effects require an N by bounded-R matrix")
    if np.any(primary < 0) or np.any(random < 0):
        raise EffectError("normalized effects must be nonnegative")
    count, arms = random.shape
    if (
        not isinstance(group_ids, (list, tuple)) or len(group_ids) != count
        or any(not isinstance(value, str) or not 1 <= len(value) <= 128 for value in group_ids)
    ):
        raise EffectError("one bounded group identifier is required per window")
    if pairing_unit not in ("group", "clip"):
        raise EffectError("pairing unit must be group or clip")
    if type(aa_arm) is not int or not 0 <= aa_arm < arms:
        raise EffectError("A/A arm index is outside the random-control inventory")
    groups = {}
    for index, group in enumerate(group_ids):
        groups.setdefault(group, []).append(index)
    ordered_groups = sorted(groups)
    floored_primary, floored_random = np.maximum(primary, floor), np.maximum(random, floor)
    random_mean = _positive_mean(floored_random, axis=1)

    def aggregate(values):
        if pairing_unit == "clip":
            return np.array(values, dtype=np.float64, copy=True)
        return np.asarray([_positive_mean(values[groups[name]], axis=0) for name in ordered_groups])

    reason = None
    if pairing_unit == "clip" and len(groups) != count:
        reason = "repeated_groups_in_clip_mode"
    elif (len(groups) if pairing_unit == "group" else count) < _MIN_PAIRS:
        reason = "fewer_than_ten_inference_units"

    def paired(left, right):
        a, b = aggregate(left), aggregate(right)
        return {
            "pairs": {"a": a.tolist(), "b": b.tolist()},
            "bounds": None if reason is not None else paired_ratio_bounds(a, b),
            "bounds_unavailable_reason": reason,
        }

    compared = paired(floored_primary, random_mean)
    aa = None
    if arms >= 2:
        remaining = np.delete(floored_random, aa_arm, axis=1)
        aa = {
            "arm_index": aa_arm, **paired(floored_random[:, aa_arm], _positive_mean(remaining, axis=1)),
            "threshold": 1.02,
        }
        aa["clears_threshold"] = None if aa["bounds"] is None else aa["bounds"]["lower_bound"] > aa["threshold"]
    less, equal = np.sum(random < primary[:, None], axis=1), np.sum(random == primary[:, None], axis=1)
    random_counts = np.sum(random < floor, axis=0)
    return {
        "schema": SCHEMA, "effects": {"primary": primary.tolist(), "random": random.tolist()},
        "effect_floor": floor,
        "floored_effects": {
            "primary": floored_primary.tolist(), "random": floored_random.tolist(),
            "random_mean": random_mean.tolist(),
        },
        "floor_counts": {
            "primary": int(np.sum(primary < floor)),
            "random_by_arm": random_counts.tolist(), "random_total": int(np.sum(random_counts)),
        },
        "ranks": {
            "basis": "unfloored_normalized_effect", "order": "ascending",
            "midrank": (1 + less + 0.5 * equal).tolist(),
            "random_less": less.tolist(), "random_equal": equal.tolist(),
            "arm_count_including_primary": arms + 1,
        },
        "pairing": {
            "unit": "declared_group" if pairing_unit == "group" else "clip",
            "aggregation": "mean_floored_effect" if pairing_unit == "group" else "none",
            "estimand": "geometric_mean_group_effect_ratio" if pairing_unit == "group" else "geometric_mean_clip_effect_ratio",
            "case_count": count, "group_count": len(groups),
            "unit_ids": ordered_groups if pairing_unit == "group" else list(group_ids),
            "unit_sizes": [len(groups[name]) for name in ordered_groups] if pairing_unit == "group" else [1] * count,
        },
        **compared, "aa": aa,
        "aa_unavailable_reason": "fewer_than_two_random_arms" if aa is None else None,
        "estimator": {
            "implementation": "python-worker",
            "native_canonical_estimator_available": False, "native_bitwise_parity_verified": False,
            "conditional_on": ["fitted_factors", "training_normalization", "fixed_random_control_draws"],
        },
        "group_independence_attested": False,
    }


def interchange_group_components(base_groups, source_groups):
    """Group pairs connected by any declared base or donor recording.

    Group names have one namespace across both roles. A donor reused by several
    bases, a base reused by several donors, and a chain of role-swapped groups
    therefore form one inference component. Union by size and path compression
    avoid a quadratic pair-overlap matrix. Canonical component identifiers are
    ordered by their smallest member name, independent of case order.

    This describes declared sharing; distinct components are not an attestation
    of independent recordings. Callers filtering cases can retain the original
    ``case_component_ids`` instead of recomputing a smaller dependency graph.
    """
    if (not isinstance(base_groups, (list, tuple))
            or not isinstance(source_groups, (list, tuple))
            or not 1 <= len(base_groups) <= MAX_SAMPLES
            or len(base_groups) != len(source_groups)):
        raise EffectError("interchange requires equally sized bounded base and source group lists")
    if any(not isinstance(group, str) or not 1 <= len(group) <= 128
           for groups in (base_groups, source_groups) for group in groups):
        raise EffectError("interchange requires one bounded group identifier per endpoint")
    parents, sizes = {}, {}

    def root(group):
        while parents[group] != group:
            parents[group] = parents[parents[group]]
            group = parents[group]
        return group

    for base, source in zip(base_groups, source_groups, strict=True):
        for group in (base, source):
            if group not in parents:
                parents[group], sizes[group] = group, 1
        left, right = root(base), root(source)
        if left != right:
            if sizes[left] < sizes[right]:
                left, right = right, left
            parents[right] = left
            sizes[left] += sizes[right]
    members = {}
    for group in sorted(parents):
        members.setdefault(root(group), []).append(group)
    ordered = sorted(members.values(), key=lambda groups: groups[0])
    components, group_components = [], {}
    for index, groups in enumerate(ordered):
        name = f"component-{index:05d}"
        components.append({"id": name, "groups": groups, "case_indices": []})
        for group in groups:
            group_components[group] = index
    case_components = []
    for index, base in enumerate(base_groups):
        component = components[group_components[base]]
        component["case_indices"].append(index)
        case_components.append(component["id"])
    return {
        "basis": "connected_components_of_declared_base_and_source_groups",
        "case_component_ids": case_components, "components": components,
        "component_count": len(components), "recording_group_count": len(parents),
    }


def compare_interchange_effects(
    primary_effects, random_effects, *, effect_floor, base_groups, source_groups,
    pairing_unit="group", aa_arm=0, case_indices=None,
):
    """Compare interchange effects without counting reused donors independently.

    The arithmetic and fixed-random-arm A/A comparison match ``compare_effects``.
    Group mode averages floored effects within each connected component and
    gives every component one weight. Clip mode returns descriptive case rows
    but withholds bounds whenever any component contains multiple cases.

    ``base_groups`` and ``source_groups`` always describe the full campaign.
    When supplied, ``case_indices`` selects the numeric rows in that order and
    must contain unique original indices. Components are formed before this
    selection, so dropping a bridging case cannot create independent units.
    """
    primary = _array(primary_effects, "primary effects", max_rank=1)
    components = interchange_group_components(base_groups, source_groups)
    count = len(components["case_component_ids"])
    if case_indices is None:
        retained = list(range(count))
    else:
        if (not isinstance(case_indices, (list, tuple)) or not 1 <= len(case_indices) <= count
                or any(type(index) is not int or not 0 <= index < count for index in case_indices)
                or len(set(case_indices)) != len(case_indices)):
            raise EffectError("interchange case indices must be unique bounded integers")
        retained = list(case_indices)
    if len(retained) != primary.size:
        raise EffectError("interchange group endpoints and effect rows disagree")
    retained_components = [components["case_component_ids"][index] for index in retained]
    retained_groups = {groups[index] for groups in (base_groups, source_groups) for index in retained}
    result = compare_effects(
        primary, random_effects, effect_floor=effect_floor,
        group_ids=retained_components, pairing_unit=pairing_unit, aa_arm=aa_arm,
    )
    result["method"] = "interchange"
    result["interchange_pairing"] = {
        **components, "base_groups": list(base_groups), "source_groups": list(source_groups),
        "component_scope": "full_campaign", "retained_case_indices": retained,
        "retained_case_component_ids": retained_components,
        "retained_component_count": len(set(retained_components)),
        "retained_recording_group_count": len(retained_groups),
    }
    result["pairing"].update(
        component_count=len(set(retained_components)),
        recording_group_count=len(retained_groups),
    )
    if pairing_unit == "group":
        result["pairing"]["unit"] = "declared_group_component"
        result["pairing"]["estimand"] = "geometric_mean_component_effect_ratio"
    if result["bounds_unavailable_reason"] == "repeated_groups_in_clip_mode":
        result["bounds_unavailable_reason"] = "shared_base_or_source_groups_in_clip_mode"
        if result["aa"] is not None:
            result["aa"]["bounds_unavailable_reason"] = result["bounds_unavailable_reason"]
    return result
