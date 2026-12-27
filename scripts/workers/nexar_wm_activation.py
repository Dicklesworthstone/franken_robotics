"""Bind causal diagnostics to retained checkpoint activation arrays.

The caller authenticates artifact bytes and lineage through its bundle readers.
This module verifies that those bytes describe the selected tap and fitted edit,
and supplies observed activations from an explicitly selected split partition.
Held-out effects and training-only diagnostics remain separate. Native
model precision is not recoverable from the worker's f64 exports, so comparison
tolerances are explicit inputs rather than inferred from the saved dtype.
"""

from fractions import Fraction
import hashlib
import math

import numpy as np

try:
    from .nexar_wm_interventions import _edit_digest, _within_baseline_tolerance
except ImportError:
    from nexar_wm_interventions import _edit_digest, _within_baseline_tolerance


SCHEMA = "frob.wm.activation-checks/1"
INTERCHANGE_READOUT_SCHEMA = "frob.wm.interchange-readout/1"
MAX_ACTIVATION_BYTES = 256 * 1024 * 1024
MAX_AFFINE_WORK = 2**31


class ActivationError(ValueError):
    """Retained activations cannot support the requested diagnostic."""


def _bit_equal(left, right):
    return (left.shape == right.shape and left.dtype == right.dtype
            and np.array_equal(left, right)
            and np.array_equal(np.signbit(left), np.signbit(right)))


def _tolerance(value, label):
    if type(value) not in (int, float) or not 0 <= value <= 1:
        raise ActivationError(label + " must be finite and within zero and one")
    return float(value)


def _numeric(value, label):
    array = np.asarray(value)
    if (array.dtype.kind not in "iuf" or not array.size
            or array.nbytes > MAX_ACTIVATION_BYTES or array.size > MAX_ACTIVATION_BYTES // 8
            or not np.isfinite(array).all()):
        raise ActivationError(label + " is non-finite, empty, or exceeds its numeric byte bound")
    return array


def _interpolation_target(base, source, alpha, checkpoint):
    if alpha == 0.:
        return base
    if alpha == 1.:
        return source
    # The endpoint difference can overflow or round away the smaller
    # readout. Only the case-by-target table (at most 64 by 64 in a
    # campaign) needs this reference value. Round each convex sum once.
    dose = Fraction.from_float(alpha)
    expected = np.empty_like(base)
    for i, (left, right) in enumerate(zip(base, source, strict=True)):
        checkpoint()
        for j, (a, b) in enumerate(zip(left, right, strict=True)):
            start = Fraction.from_float(float(a))
            end = Fraction.from_float(float(b))
            expected[i, j] = float(start + dose * (end - start))
    return expected


def _interchange_readouts(fitted, latents, targets, base_rows, source_rows, edited,
                         alpha, arm_names, checkpoint):
    """Measure the existing fitted readout without inventing a calibration."""
    checkpoint()
    width, target_count = latents.shape[1], targets.shape[1]
    normalization = fitted.document.get("normalization")
    if not isinstance(normalization, dict) or set(normalization) != {"mean", "scale", "filters", "target_mean"}:
        raise ActivationError("interchange readout requires authenticated fitted normalization")
    arrays = {}
    for role, descriptor in normalization.items():
        checkpoint()
        arrays[role] = _numeric(fitted.array(fitted.root / descriptor["name"]), "fitted readout " + role)
    if (arrays["mean"].shape != (width,) or arrays["scale"].shape != (width,)
            or arrays["filters"].shape != (width, target_count)
            or arrays["target_mean"].shape != (target_count,) or np.any(arrays["scale"] <= 0)):
        raise ActivationError("interchange readout normalization dimensions or scales are invalid")

    def readout(values):
        checkpoint()
        with np.errstate(over="raise", invalid="raise", divide="raise", under="ignore"):
            standardized = np.array(values, dtype=np.float64, copy=True)
            standardized -= arrays["mean"]
            standardized /= arrays["scale"]
            projected = standardized @ arrays["filters"]
            projected += arrays["target_mean"]
        if not np.isfinite(projected).all():
            raise ActivationError("interchange fitted readout exceeds finite numeric bounds")
        return projected

    base, source = readout(latents[base_rows]), readout(latents[source_rows])
    observed = readout(edited)
    expected = _interpolation_target(base, source, alpha, checkpoint)
    try:
        with np.errstate(over="raise", invalid="raise", under="ignore"):
            residual = observed[:, 0] - expected
    except FloatingPointError as error:
        raise ActivationError("interchange interpolation residual exceeds finite numeric bounds") from error
    if not np.isfinite(expected).all() or not np.isfinite(residual).all():
        raise ActivationError("interchange readout interpolation exceeds finite numeric bounds")
    training_targets = targets[fitted.split["train_rows"]]
    checkpoint()
    return {
        "schema": INTERCHANGE_READOUT_SCHEMA, "alpha": float(alpha),
        "calibration_available": False, "normalization_source": "authenticated_training_fit",
        "base_capture_rows": base_rows, "source_capture_rows": source_rows,
        "arm_names": arm_names, "layout": "case_then_arm_then_target",
        "base_readouts": base.tolist(), "source_readouts": source.tolist(),
        "edited_readouts": observed.tolist(), "expected_primary_readouts": expected.tolist(),
        "primary_interpolation_residuals": residual.tolist(),
        "primary_interpolation_max_abs_by_target": np.max(np.abs(residual), axis=0).tolist(),
        "training_label_ranges": {
            "source": "captured_training_labels_only", "capture_rows": fitted.split["train_rows"],
            "minimum": np.min(training_targets, axis=0).tolist(),
            "maximum": np.max(training_targets, axis=0).tolist(),
        },
        "lawful_slope": None, "causal_use_verdict": None,
        "scope": "uncalibrated fitted readouts of actual selected-dose interchange activations",
        "limitations": [
            "No independent validation calibration or physical units are established by these readouts.",
            "Training label ranges are descriptive; uncalibrated readouts do not certify a physical in-range dose.",
            "Interpolation residuals are diagnostics in readout coordinates; raw activation tolerances are not applied to them.",
            "No lawful slope or causal-use verdict is inferred from these observations.",
        ],
    }


def _collect(captured, fitted, campaign, rows, cases, selected, observations,
             *, alpha, atol, rtol, include_tokens, split_role, checkpoint):
    atol, rtol = _tolerance(atol, "activation atol"), _tolerance(rtol, "activation rtol")
    alpha = _tolerance(alpha, "activation alpha")
    if type(include_tokens) is not bool:
        raise ActivationError("include_tokens must be a boolean")
    if type(split_role) is not str or split_role not in ("heldout", "train"):
        raise ActivationError("activation split_role must be heldout or train")
    if split_role == "train" and include_tokens:
        raise ActivationError("training activation diagnostics do not support token probes")
    method = getattr(fitted, "method", "leace")
    if method not in ("leace", "interchange"):
        raise ActivationError("activation diagnostics require LEACE or interchange factors")
    interchange = method == "interchange"
    if interchange and (split_role != "heldout" or include_tokens):
        raise ActivationError("interchange activation diagnostics require heldout rows without token probes")
    if (not isinstance(fitted.selection, dict)
            or type(fitted.selection.get("invocation")) is not int
            or not 0 <= fitted.selection["invocation"] <= 2**31):
        raise ActivationError("activation diagnostics require an explicit tap invocation selector")
    if not len(cases) == len(selected) == len(observations) or not cases:
        raise ActivationError("activation cases, selected rows, and observations disagree")
    checkpoint()
    train_rows, natural_rows = fitted.split["train_rows"], fitted.split["heldout_rows"]
    if any(type(picked.get("capture_row")) is not int for picked in selected):
        raise ActivationError("selected activation rows must be integer capture indices")
    base_rows = [picked["capture_row"] for picked in selected]
    selected_rows = base_rows if interchange else sorted(set(base_rows))
    partition_rows = train_rows if split_role == "train" else natural_rows
    if (not train_rows or not natural_rows or not set(selected_rows) <= set(partition_rows)
            or len(rows) != len(fitted.split["row_groups"])):
        raise ActivationError("activation rows disagree with the fitted split")
    if any(picked.get("group_id") != fitted.split["row_groups"][picked["capture_row"]] for picked in selected):
        raise ActivationError("selected activation groups disagree with the fitted split")
    source_rows = []
    if interchange:
        for case, picked in zip(cases, selected, strict=True):
            index = picked.get("source_capture_row")
            if type(index) is not int or index not in natural_rows:
                raise ActivationError("interchange source activation row must belong to captured heldout rows")
            group = fitted.split["row_groups"][index]
            if picked.get("source_group_id") != group or case.get("source_group_id") != group:
                raise ActivationError("interchange source activation group differs from its captured row")
            source_rows.append(index)
    latents = _numeric(captured.array(captured.document["latents"]), "pooled captured latents")
    targets = _numeric(captured.array(captured.document["targets"]), "captured targets")
    if latents.ndim != 2 or latents.shape[0] != len(rows) or targets.ndim != 2 or targets.shape[0] != len(rows):
        raise ActivationError("captured latent or target rows disagree with the fitted split")
    width = latents.shape[1]
    pooling = captured.document.get("pooling", {})
    shape = pooling.get("source_shape")
    if (not isinstance(shape, list) or not 1 <= len(shape) <= 6
            or any(type(size) is not int or size <= 0 for size in shape) or shape[-1] != width):
        raise ActivationError("capture pooling source shape is invalid")
    shape = tuple(shape)
    if (pooling.get("method") != "mean" or pooling.get("feature_axis") != -1
            or pooling.get("reduced_axes") != list(range(len(shape) - 1))
            or pooling.get("output_dtype") != "<f8" or pooling.get("one_row_per_window") is not True):
        raise ActivationError("capture pooling does not describe feature-last f64 mean pooling")
    if not isinstance(pooling.get("source_dtype"), str):
        raise ActivationError("capture pooling source dtype is missing")
    dtype = np.dtype(pooling["source_dtype"])
    if dtype.kind not in "iuf" or latents.dtype.str != "<f8":
        raise ActivationError("capture pooling dtype is unsupported")
    elements = math.prod(shape)
    if elements * max(8, dtype.itemsize) > MAX_ACTIVATION_BYTES:
        raise ActivationError("raw captured activation exceeds its byte bound")
    token_bytes = elements * 8 * (len(train_rows) + 2 * len(selected_rows))
    if include_tokens and token_bytes > MAX_ACTIVATION_BYTES:
        raise ActivationError("retained token diagnostics exceed their aggregate byte bound")

    primary = tuple(_numeric(fitted.array(fitted.root / fitted.primary[role]["name"]), "primary factor")
                    for role in ("u", "v"))
    factors = [primary]
    for arm in fitted.controls:
        factors.append(tuple(_numeric(fitted.array(arm[role]), "random factor") for role in ("u", "v")))
    rank = primary[0].shape[1] if primary[0].ndim == 2 else 0
    if not rank or any(first.shape != (width, rank) or second.shape != (width, rank) for first, second in factors):
        raise ActivationError("activation factors have incompatible dimensions")
    anchor = None
    if not interchange:
        anchor = _numeric(fitted.array(fitted.root / fitted.anchor["name"]), "fitted anchor")
        if anchor.shape != (width,):
            raise ActivationError("LEACE activation anchor must have one feature-width vector")
    affine_work = 2 * len(cases) * len(factors) * elements * rank
    if interchange:
        if targets.shape[1] != rank:
            raise ActivationError("interchange readout targets disagree with the fitted concept rank")
        affine_work += 2 * len(cases) * (2 + len(factors)) * width * rank
    if affine_work > MAX_AFFINE_WORK:
        raise ActivationError("activation affine work exceeds its operation bound")
    pooled_bytes = 8 * width * (len(rows) + len(cases) * len(factors) + len(selected_rows))
    if interchange:
        # Include input arrays, result copies, the largest standardized readout
        # matrix, endpoint/interpolation matrices, fitted normalization and
        # bounded raw-tap temporaries before allocating any of the new matrices.
        pooled_bytes = 8 * (
            2 * len(rows) * (width + rank) + 2 * len(cases) * len(factors) * width
            + 6 * len(cases) * width + (8 + len(factors)) * len(cases) * rank
            + 2 * len(factors) * width * rank + width * rank + 2 * width + rank + 6 * elements
        )
    if pooled_bytes > MAX_ACTIVATION_BYTES:
        raise ActivationError("pooled activation diagnostics exceed their aggregate byte bound")

    def checked(array, label):
        array = _numeric(array, label)
        if array.shape != shape or array.dtype != dtype:
            raise ActivationError(label + " shape or dtype differs from the captured tap")
        return array

    def pooled(array):
        with np.errstate(over="raise", invalid="raise"):
            result = np.mean(array, axis=tuple(range(array.ndim - 1)), dtype=np.float64)
        if not np.isfinite(result).all():
            raise ActivationError("pooled activation is non-finite")
        return result

    def captured_tap(index):
        checkpoint()
        row = rows[index]
        descriptor = row.get("tap", {})
        name = "worker/" + row["job_id"] + "." + fitted.tap.replace("/", "_") + ".npy"
        if (descriptor.get("name") != name or descriptor.get("shape") != list(shape)
                or descriptor.get("dtype") != dtype.str):
            raise ActivationError("raw capture tap identity or shape metadata disagrees")
        if any(head.get("output", {}).get("name") == name for head in row.get("heads", {}).values()):
            raise ActivationError("captured tap aliases a prediction head")
        actual = checked(captured.array(descriptor), "raw captured tap")
        if not _bit_equal(pooled(actual), latents[index]):
            raise ActivationError("raw captured tap does not reproduce the pooled fitting representation")
        return actual

    def response_tap(response, job):
        checkpoint()
        if (not isinstance(response, dict) or response.get("schema") != "frob.wm.ipc/1"
                or response.get("status") != "ok" or response.get("job") != job
                or response.get("initialization") != {"mode": "pretrained"}
                or not isinstance(response.get("job_id"), str)):
            raise ActivationError("activation response is not a successful pretrained inference")
        outputs = response.get("outputs")
        if not isinstance(outputs, list) or not outputs:
            raise ActivationError("activation response output inventory is missing")
        inventory = {}
        folded = set()
        for descriptor in outputs:
            item = campaign.reference(descriptor)
            name = item["name"]
            if name.casefold() in folded:
                raise ActivationError("activation response has duplicate output names")
            folded.add(name.casefold())
            inventory[name] = descriptor
        name = response["job_id"] + "." + fitted.tap.replace("/", "_") + ".npy"
        descriptor = inventory.get(name)
        if descriptor is None:
            raise ActivationError("selected activation tap is absent from its response inventory")
        if any(head.get("output", {}).get("name") == name for head in response.get("heads", {}).values()):
            raise ActivationError("selected activation tap aliases a prediction head")
        return checked(campaign.array(descriptor), "observed checkpoint tap"), descriptor

    def receipt(response, dose, inputs):
        value = response.get("edit", {})
        selection = {key: value[key] for key in ("output_path", "invocation") if key in value}
        if (value.get("tap") != fitted.tap or type(value.get("alpha")) not in (int, float)
                or value["alpha"] != dose or selection != fitted.selection
                or value.get("blake3") != _edit_digest({"tap": fitted.tap, "alpha": dose, "edit": inputs}, fitted.selection)):
            raise ActivationError("activation edit receipt differs from the selected intervention")

    zero_descriptor = campaign.inventory.get("zero_u.npy")
    if zero_descriptor is None:
        raise ActivationError("campaign zero-edit factor is missing")
    zero_factor = _numeric(campaign.array(zero_descriptor), "zero-edit factor")
    if zero_factor.shape != primary[0].shape or np.any(zero_factor != 0):
        raise ActivationError("campaign zero-edit factor is not a matched zero matrix")
    config = campaign.document["configuration"]
    self_atol = _tolerance(config.get("self_anchor_atol"), "self-anchor atol")
    self_rtol = _tolerance(config.get("self_anchor_rtol"), "self-anchor rtol")
    train_tokens = np.empty((len(train_rows), *shape), dtype=np.float64) if include_tokens else None
    heldout_tokens = np.empty((len(selected_rows), *shape), dtype=np.float64) if include_tokens else None
    observed_tokens = np.empty_like(heldout_tokens) if include_tokens else None
    train_positions = {row: position for position, row in enumerate(train_rows)}
    selected_positions = {row: position for position, row in enumerate(selected_rows)}
    for index in range(len(rows)):
        raw = captured_tap(index)
        if include_tokens and index in train_positions:
            train_tokens[train_positions[index]] = raw
        if include_tokens and index in selected_positions:
            heldout_tokens[selected_positions[index]] = raw
    del raw

    edited_pooled = np.empty((len(cases), len(factors), width), dtype=np.float64)
    observed_pooled = None if interchange else np.empty((len(selected_rows), width), dtype=np.float64)
    observed_digests = {}
    max_errors = [0.] * len(factors)
    for case_index, (case, picked, (primary_observation, control_observations)) in enumerate(
            zip(cases, selected, observations, strict=True)):
        checkpoint()
        capture_row = picked["capture_row"]
        baseline, baseline_descriptor = response_tap(case.get("baseline"), "infer")
        if not _bit_equal(baseline, captured_tap(capture_row)):
            raise ActivationError("campaign baseline tap differs from the captured selected tap")
        baseline64 = np.asarray(baseline, dtype=np.float64)
        if interchange:
            source, source_descriptor = response_tap(case.get("source"), "infer")
            if case["source"].get("model_mode") != case["baseline"].get("model_mode"):
                raise ActivationError("source and baseline activation response model modes differ")
            if not _bit_equal(source, captured_tap(source_rows[case_index])):
                raise ActivationError("campaign source tap differs from the captured source tap")
            supplied_anchor = campaign.reference(case["inputs"].get("anchor"))
            source_identity = campaign.reference(source_descriptor)
            if any(supplied_anchor.get(key) != source_identity.get(key) for key in ("name", "blake3", "bytes")):
                raise ActivationError("interchange anchor is not the retained source tap")
            anchor = np.asarray(source, dtype=np.float64)
        control_arms = case.get("control_arms", [])
        if not isinstance(control_arms, list):
            raise ActivationError("activation control arms must be a list")
        arms = [case, *control_arms]
        arm_observations = [primary_observation, *control_observations]
        if len(arms) != len(factors) or len(arm_observations) != len(factors):
            raise ActivationError("activation random-control inventory disagrees with the fit")
        for arm_index, (arm, observation, (first, second)) in enumerate(zip(arms, arm_observations, factors, strict=True)):
            checkpoint()
            inputs = {**arm["inputs"], "anchor": case["inputs"]["anchor"]}
            controls = arm.get("controls", {})
            if set(controls) != {"zero_edit", "self_anchor"}:
                raise ActivationError("activation matched controls are missing")
            zero, self_anchor = controls["zero_edit"], controls["self_anchor"]
            zero_tap, _ = response_tap(zero.get("response"), "infer-edit")
            receipt(zero["response"], 1., {**inputs, "u": zero_descriptor})
            if zero.get("bit_identical") is not True or not _bit_equal(zero_tap, baseline):
                raise ActivationError("zero-edit activation differs from baseline")
            self_tap, _ = response_tap(self_anchor.get("response"), "infer-edit")
            receipt(self_anchor["response"], 1., {**inputs, "anchor": baseline_descriptor})
            if (self_anchor.get("allclose") is not True
                    or _tolerance(self_anchor.get("atol"), "self-anchor atol") != self_atol
                    or _tolerance(self_anchor.get("rtol"), "self-anchor rtol") != self_rtol
                    or not _within_baseline_tolerance(self_tap, baseline, self_atol, self_rtol, np)):
                raise ActivationError("self-anchor activation differs from baseline")
            observed, _ = response_tap(observation.get("response"), "infer-edit")
            receipt(observation["response"], alpha, inputs)
            with np.errstate(over="raise", invalid="raise"):
                # Match the worker's two matrix products before scaling. Moving
                # alpha before the final product changes fractional-dose rounding.
                no_change = alpha == 0 or not np.any(first) or not np.any(second)
                expected = baseline64 if no_change else baseline64 - alpha * (((baseline64 - anchor) @ second) @ first.T)
                if not np.allclose(observed, expected, atol=atol, rtol=rtol):
                    raise ActivationError("observed checkpoint tap differs from the fitted affine edit")
                max_errors[arm_index] = max(max_errors[arm_index], float(np.max(np.abs(observed - expected))))
            edited_pooled[case_index, arm_index] = pooled(observed)
            if arm_index == 0:
                fingerprint = hashlib.sha256(observed.tobytes(order="C")).digest()
                identity = (capture_row, source_rows[case_index]) if interchange else capture_row
                if identity in observed_digests and observed_digests[identity] != fingerprint:
                    raise ActivationError("repeated selected capture row has conflicting edited checkpoint taps")
                observed_digests[identity] = fingerprint
                if not interchange:
                    position = selected_positions[capture_row]
                    observed_pooled[position] = edited_pooled[case_index, arm_index]
                    if include_tokens:
                        observed_tokens[position] = observed
    checkpoint()
    result = {
        "train_pooled": latents[train_rows], "natural_heldout_pooled": latents[natural_rows],
        "edited_pooled": edited_pooled,
        "selected_capture_rows": selected_rows,
        "diagnostics": {
            "schema": SCHEMA, "method": method, "edited_checkpoint_taps_verified": True,
            "raw_capture_pooling_verified": True, "matched_control_taps_verified": True,
            "tap": fitted.tap, "selection": fitted.selection,
            "source_shape": list(shape), "source_dtype": dtype.str,
            "train_capture_rows": train_rows, "natural_heldout_capture_rows": natural_rows,
            "split_role": split_role, "selected_capture_rows": selected_rows, "case_count": len(cases),
            "arm_names": ["primary", *[arm["name"] for arm in fitted.controls]],
            "affine_max_absolute_error_by_arm": max_errors,
            "numeric_memory_bound_bytes": pooled_bytes,
            "atol": atol, "rtol": rtol,
            "limitations": [
                "Worker exports do not attest the original model activation dtype; affine agreement uses caller tolerances.",
                "Checks cover retained selected-tap arrays; they are not an attestation of model identity or causal use.",
            ],
        },
    }
    if interchange:
        result.update(base_capture_rows=base_rows, source_capture_rows=source_rows)
        result["diagnostics"].update(
            base_capture_rows=base_rows, source_capture_rows=source_rows,
            source_capture_taps_verified=True, source_anchor_identity_verified=True,
            selected_row_layout="campaign_case_order_with_repeated_bases",
        )
        result["interchange_readout"] = _interchange_readouts(
            fitted, latents, targets, base_rows, source_rows, edited_pooled, alpha,
            result["diagnostics"]["arm_names"], checkpoint,
        )
    else:
        result["observed_selected_pooled"] = observed_pooled
    if not interchange and split_role == "heldout":
        result.update(heldout_capture_rows=selected_rows, observed_heldout_pooled=observed_pooled)
        result["diagnostics"]["heldout_capture_rows"] = selected_rows
    if include_tokens:
        result.update(train_tokens=train_tokens, heldout_tokens=heldout_tokens,
                      observed_heldout_tokens=observed_tokens,
                      train_targets=targets[train_rows], heldout_targets=targets[selected_rows])
    return result


def collect_activation_data(captured, fitted, campaign, rows, cases, selected, observations,
                            *, alpha, atol, rtol, include_tokens=False, split_role="heldout",
                            checkpoint=None):
    """Validate observed tap edits and collect bounded arrays for diagnostics.

    ``observations`` has one ``(primary, random_controls)`` pair per case. The
    caller has already bound case frames, fit provenance, factors, and split.
    Array access must use the authenticated bundle readers supplied by it.
    ``split_role`` defaults to heldout. Explicit train mode validates training
    campaign edits only, disallows token probes, and returns generic selected-row
    fields without labelling its observations as heldout measurements.
    Interchange accepts heldout cases only, authenticates their retained source
    anchors, keeps every base/source pair separate and reports uncalibrated
    fitted readouts. It does not return unique-row LEACE erasure aliases.
    """
    def check():
        if checkpoint is not None:
            checkpoint()

    try:
        return _collect(captured, fitted, campaign, rows, cases, selected, observations,
                        alpha=alpha, atol=atol, rtol=rtol, include_tokens=include_tokens,
                        split_role=split_role,
                        checkpoint=check)
    except ActivationError:
        raise
    except (KeyError, TypeError, IndexError, ValueError, OverflowError, FloatingPointError, MemoryError) as error:
        raise ActivationError("invalid activation diagnostic input: " + str(error)) from None
