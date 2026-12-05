"""Sampled token-position erasure diagnostics for the world-model worker.

Pooled features can lose a signal that remains readable from individual tokens.
These checks refit a separate probe at each selected token position, preserving
the fitting bundle's normalization and train/held-out groups. Sampling is fixed
by a seed before labels are scored. A sampled pass concerns only those positions;
it is neither a global erasure guarantee nor a causal-use verdict.
"""

import math

import numpy as np

try:
    from .nexar_wm_factors import FactorError, MAX_FEATURES, MAX_SAMPLES, MAX_TARGETS, _matrix
    from .nexar_wm_reprobe import ReprobeError, assess_pooled_erasure
except ImportError:
    from nexar_wm_factors import FactorError, MAX_FEATURES, MAX_SAMPLES, MAX_TARGETS, _matrix
    from nexar_wm_reprobe import ReprobeError, assess_pooled_erasure


SCHEMA = "frob.wm.token-reprobe/1"
MAX_TOKEN_BYTES = 256 * 1024 * 1024
MAX_TOKEN_POSITIONS = 65536
MAX_SAMPLED_TOKENS = 64
MAX_SVD_WORK = 2**31


class TokenReprobeError(ValueError):
    """Token diagnostics cannot be computed from the supplied bounded inputs."""


def _tokens(value, label):
    try:
        array = np.asarray(value)
    except (TypeError, ValueError, OverflowError):
        raise TokenReprobeError(label + " must be a numeric token array") from None
    if (
        not 2 <= array.ndim <= 7 or any(size == 0 for size in array.shape)
        or array.shape[0] > MAX_SAMPLES or array.shape[-1] > MAX_FEATURES
        or math.prod(array.shape[1:-1]) > MAX_TOKEN_POSITIONS
        or array.size > MAX_TOKEN_BYTES // 8 or array.nbytes > MAX_TOKEN_BYTES
        or array.dtype.kind not in "iuf"
    ):
        raise TokenReprobeError(label + " has an unsupported shape, dtype, or byte size")
    if not np.isfinite(array).all():
        raise TokenReprobeError(label + " must contain finite values")
    if array.dtype.kind == "f" and array.dtype.itemsize > 8:
        if np.any(np.abs(array) > np.finfo(np.float64).max):
            raise TokenReprobeError(label + " cannot be represented as float64")
    # Keep the bounded tensor in its supplied dtype. Only a sampled position
    # is copied to float64 by the shared scorer, rather than every token.
    return array


def _assess(
    train_tokens, train_targets, heldout_tokens, heldout_targets, *,
    u, v, anchor, scale, train_groups, heldout_groups, ridge_alpha, rank_rtol,
    sample_size, seed, shuffle_group_permutation, observed_heldout_tokens, checkpoint,
):
    if checkpoint is not None and not callable(checkpoint):
        raise TokenReprobeError("checkpoint must be callable or absent")

    def check():
        if checkpoint is not None:
            checkpoint()

    check()
    if type(sample_size) is not int or not 1 <= sample_size <= MAX_SAMPLED_TOKENS:
        raise TokenReprobeError("sample_size must be an integer from one through sixty-four")
    if type(seed) is not int or not 0 <= seed < 2**64:
        raise TokenReprobeError("seed must be an unsigned 64-bit integer")
    training = _tokens(train_tokens, "train_tokens")
    heldout = _tokens(heldout_tokens, "heldout_tokens")
    observed = None if observed_heldout_tokens is None else _tokens(
        observed_heldout_tokens, "observed_heldout_tokens"
    )
    if training.shape[0] < 2 or training.shape[1:] != heldout.shape[1:]:
        raise TokenReprobeError("training and held-out token shapes are incompatible")
    if observed is not None and observed.shape != heldout.shape:
        raise TokenReprobeError("observed held-out tokens must match the held-out token shape")
    supplied = [training, heldout] if observed is None else [training, heldout, observed]
    byte_bound = sum(max(array.nbytes, 8 * array.size) for array in supplied)
    if byte_bound > MAX_TOKEN_BYTES:
        raise TokenReprobeError("combined token inputs exceed their byte bound")
    labels = _matrix(train_targets, "train_targets", max_rows=MAX_SAMPLES,
                     max_columns=MAX_TARGETS, allow_vector=True)
    heldout_labels = _matrix(heldout_targets, "heldout_targets", max_rows=MAX_SAMPLES,
                            max_columns=MAX_TARGETS, allow_vector=True)
    if (
        labels.shape[0] != training.shape[0] or heldout_labels.shape[0] != heldout.shape[0]
        or labels.shape[1] != heldout_labels.shape[1]
    ):
        raise TokenReprobeError("token and target row counts or target widths are incompatible")
    token_shape = training.shape[1:-1]
    total = math.prod(token_shape)
    count = min(sample_size, total)
    # Two thin SVDs per position: original and erased training features. The
    # null reuses the original decomposition and never sees held-out labels.
    work = 2 * count * training.shape[0] * training.shape[-1] * min(
        training.shape[0], training.shape[-1]
    )
    if work > MAX_SVD_WORK:
        raise TokenReprobeError("sampled token probes exceed the SVD work bound")
    check()
    rng = np.random.Generator(np.random.PCG64(seed))
    positions = sorted(int(value) for value in rng.choice(total, size=count, replace=False))
    coordinates = [
        [int(value) for value in np.unravel_index(position, token_shape)] if token_shape else []
        for position in positions
    ]
    diagnostics = []
    for position, coordinate in zip(positions, coordinates, strict=True):
        check()
        selection = (slice(None), *coordinate, slice(None))
        probe = assess_pooled_erasure(
            training[selection], labels, heldout[selection], heldout_labels,
            u=u, v=v, anchor=anchor, scale=scale,
            train_groups=train_groups, heldout_groups=heldout_groups,
            ridge_alpha=ridge_alpha, rank_rtol=rank_rtol,
            shuffle_group_permutation=shuffle_group_permutation,
            observed_heldout_erased=None if observed is None else observed[selection],
            checkpoint=check,
        )
        outcomes = [item["passed"] for item in probe["checks"]]
        passed = False if False in outcomes else None if None in outcomes else True
        diagnostics.append({
            "flat_index": position, "coordinates": coordinate,
            "status": "token-level-residual" if passed is False else "inconclusive" if passed is None else "pass",
            "passed": passed,
            **{key: probe[key] for key in ("settings", "baseline", "erased", "null", "shuffle", "checks")},
        })
        check()
    target_checks = []
    for target in range(labels.shape[1]):
        residual = [item["flat_index"] for item in diagnostics if item["checks"][target]["passed"] is False]
        unavailable = [item["flat_index"] for item in diagnostics if item["checks"][target]["passed"] is None]
        passed = False if residual else None if unavailable else True
        target_checks.append({
            "target": target, "passed": passed,
            "status": "token-level-residual" if residual else "inconclusive" if unavailable else "sampled-pass",
            "residual_positions": residual, "inconclusive_positions": unavailable,
        })
    outcomes = [item["passed"] for item in target_checks]
    passed = False if False in outcomes else None if None in outcomes else True
    check()
    return {
        "schema": SCHEMA,
        "selection": {
            "seed": str(seed), "rng": "PCG64", "method": "uniform_without_replacement",
            "token_shape": list(token_shape), "feature_count": training.shape[-1],
            "total_positions": total, "requested_sample_size": sample_size,
            "sampled_position_count": count, "positions": positions, "coordinates": coordinates,
            "all_positions_sampled": count == total,
            "selection_before_scoring": True,
            "estimated_svd_work": work, "svd_work_limit": MAX_SVD_WORK,
            "combined_token_byte_bound": byte_bound, "token_byte_limit": MAX_TOKEN_BYTES,
        },
        "split": {
            "train_rows": training.shape[0], "heldout_rows": heldout.shape[0],
            "train_groups": sorted(set(train_groups)), "heldout_groups": sorted(set(heldout_groups)),
        },
        "positions": diagnostics, "checks": target_checks,
        "status": "token-level-residual" if passed is False else "inconclusive" if passed is None else "sampled-pass",
        "sampled_erasure_passed": passed,
        "training_source": "analytic_affine_erasure",
        "heldout_source": "analytic_affine_erasure" if observed is None else "caller_supplied_edited_tokens",
        "edited_checkpoint_taps_verified": False,
        "token_level_erasure_verified": False,
        "group_provenance_attested": False, "shuffle_exchangeability_attested": False,
        "scope": (
            "fixed-ridge conditional diagnostics at the sampled token positions only; training erasure is "
            "analytic, input authentication and edited-tap parity belong to the caller; no unsampled-token "
            "guarantee, validation-selected probe, simultaneous uncertainty or causal-use verdict"
        ),
    }


def assess_token_erasure(
    train_tokens, train_targets, heldout_tokens, heldout_targets, *,
    u, v, anchor, scale, train_groups, heldout_groups, ridge_alpha, rank_rtol,
    sample_size, seed, shuffle_group_permutation=None, observed_heldout_tokens=None, checkpoint=None,
):
    """Refit independent probes on a frozen sample of raw token positions.

    Inputs have shape ``[windows, ...token axes..., features]``; a feature
    vector with no token axes counts as one position. Selection never depends
    on targets. A request larger than the available positions checks them all.
    The explicit group permutation supplies the null at every position; its
    absence makes the erasure diagnostic inconclusive. Any residual position
    prevents a sampled pass, even if another position has an unavailable null.

    Supplied edited held-out tokens are scored as observed, rather than being
    analytically replaced. They cannot change training fits or controls. The
    caller must authenticate their origin and verify affine edit parity first.
    Stage callbacks surround decompositions; an external envelope must bound
    atomic NumPy/LAPACK calls.
    """
    try:
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            return _assess(
                train_tokens, train_targets, heldout_tokens, heldout_targets,
                u=u, v=v, anchor=anchor, scale=scale,
                train_groups=train_groups, heldout_groups=heldout_groups,
                ridge_alpha=ridge_alpha, rank_rtol=rank_rtol, sample_size=sample_size, seed=seed,
                shuffle_group_permutation=shuffle_group_permutation,
                observed_heldout_tokens=observed_heldout_tokens, checkpoint=checkpoint,
            )
    except (FactorError, ReprobeError) as error:
        raise TokenReprobeError(str(error)) from None
    except (FloatingPointError, OverflowError, np.linalg.LinAlgError, MemoryError):
        raise TokenReprobeError("token re-probe arithmetic exceeded finite numeric bounds") from None
