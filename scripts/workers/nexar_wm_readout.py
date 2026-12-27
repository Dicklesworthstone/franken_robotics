"""Bind retained read-tap observations to an intervention's captured windows.

A second capture supplies natural training activations at the readout tap. Its
frames, targets, split, and model declarations must match the original capture.
Campaign reads supply the actual responses to the selected edit; no affine
approximation is valid at this potentially nonlinear readout. Bundle readers
authenticate bytes and lineage, and the caller binds the original edit receipts
and factors before entering this module. A tap name is not proof of execution
order, so these observations do not attest that the readout is downstream.
"""

import math

import numpy as np

try:
    from .nexar_wm_activation import ActivationError, _bit_equal, _tolerance
    from .nexar_wm_factors import MAX_FEATURES, MAX_TARGETS
    from .nexar_wm_fit import FitError, _manifest
    from .nexar_wm_interventions import (
        ExperimentError, _DIGEST, _tap_name, _validate_description, _within_baseline_tolerance,
    )
except ImportError:
    from nexar_wm_activation import ActivationError, _bit_equal, _tolerance
    from nexar_wm_factors import MAX_FEATURES, MAX_TARGETS
    from nexar_wm_fit import FitError, _manifest
    from nexar_wm_interventions import (
        ExperimentError, _DIGEST, _tap_name, _validate_description, _within_baseline_tolerance,
    )


SCHEMA = "frob.wm.readout-checks/1"
MAX_READOUT_BYTES = 256 * 1024 * 1024


class ReadoutError(ValueError):
    """The second capture cannot support authenticated readout diagnostics."""


def _numeric(value, label):
    array = np.asarray(value)
    if (array.dtype.kind not in "iuf" or not array.size
            or max(array.nbytes, array.size * 8) > MAX_READOUT_BYTES
            or not np.isfinite(array).all()):
        raise ReadoutError(label + " is non-finite, empty, or exceeds its byte bound")
    return array


def _identity(left, right, label):
    if any(left.get(key) != right.get(key) for key in ("bytes", "blake3")):
        raise ReadoutError(label + " identity differs from the original capture")


def _collect(captured, readout, fitted, campaign, rows, cases, selected, observations, split_role, checkpoint):
    checkpoint()
    if split_role not in ("heldout", "train"):
        raise ReadoutError("readout split_role must be heldout or train")
    original, document = captured.document, readout.document
    tap = _tap_name(document.get("tap"))
    if tap == fitted.tap or tap.replace("/", "_") == fitted.tap.replace("/", "_"):
        raise ReadoutError("readout tap must differ from the edit tap and its artifact name")
    if document.get("split") != fitted.split or original.get("split") != fitted.split:
        raise ReadoutError("readout split differs from the original fitted split")
    if any(document.get(key) is not False for key in ("model_identity_attested", "group_provenance_attested")):
        raise ReadoutError("readout capture attestations are not supported")
    if document.get("declared_model_weight_id") != original.get("declared_model_weight_id"):
        raise ReadoutError("readout declared model identity differs from the original capture")
    config = campaign.document["configuration"]
    if config.get("split_role", "heldout") != split_role:
        raise ReadoutError("readout campaign split role differs from the requested partition")
    if tap not in config.get("read_taps", []):
        raise ReadoutError("readout tap was not requested in the campaign")
    for key in ("seed", "device"):
        expected = original.get("settings", {}).get(key)
        if expected is None or document.get("settings", {}).get(key) != expected or config.get(key) != expected:
            raise ReadoutError("readout seed or device differs from capture and campaign")
    for key in ("worker_script_blake3", "checkpoint_config_blake3"):
        expected = original.get("identities", {})
        for current in (document.get("identities", {}), campaign.document.get("identities", {})):
            if (key in current) != (key in expected) or current.get(key) != expected.get(key):
                raise ReadoutError("readout worker or checkpoint identity differs")
        if key in expected and (not isinstance(expected[key], str) or not _DIGEST.fullmatch(expected[key])):
            raise ReadoutError("readout worker or checkpoint identity is malformed")
        if key == "worker_script_blake3" and key not in expected:
            raise ReadoutError("readout worker identity is missing")
    _, capture_heads, capture_selection = _validate_description(
        {"description": document.get("description")}, tap, [tap], require_write=False,
    )
    _, campaign_heads, campaign_selection = _validate_description(
        campaign.document.get("description", {}), tap, [tap], require_write=False,
    )
    selection = document.get("tap_selection")
    if selection != capture_selection or selection != campaign_selection or capture_heads != campaign_heads:
        raise ReadoutError("readout selectors or head declarations differ between capture and campaign")
    if type(selection.get("invocation")) is not int or not 0 <= selection["invocation"] <= 2**31:
        raise ReadoutError("readout diagnostics require an explicit invocation selector")

    manifest_descriptor = readout.reference(document.get("fit_inputs"))
    manifest, paths, split = _manifest(
        readout.read(manifest_descriptor), readout.root / manifest_descriptor["name"],
    )
    if (split != fitted.split or manifest["tap"] != tap or manifest.get("tap_selection") != selection
            or manifest.get("model_weight_id") != document.get("declared_model_weight_id")):
        raise ReadoutError("readout fit-input manifest differs from the capture")
    descriptors = {}
    for role in ("latents", "targets"):
        descriptor = readout.reference(document.get(role))
        if paths[role] != readout.root / descriptor["name"] or manifest[role]["blake3"] != descriptor["blake3"]:
            raise ReadoutError("readout fit-input manifest array identity differs")
        descriptors[role] = descriptor
    original_targets = captured.reference(original.get("targets"))
    _identity(descriptors["targets"], original_targets, "readout target")
    if descriptors["latents"]["bytes"] + 2 * descriptors["targets"]["bytes"] > MAX_READOUT_BYTES:
        raise ReadoutError("readout inputs exceed their aggregate numeric memory bound")
    latents = _numeric(readout.array(descriptors["latents"]), "readout pooled latents")
    if latents.ndim != 2 or latents.shape[0] != len(rows) or not 1 <= latents.shape[1] <= MAX_FEATURES:
        raise ReadoutError("readout latent dimensions differ from the captured windows")
    targets = _numeric(readout.array(descriptors["targets"]), "readout targets")
    if targets.ndim != 2 or targets.shape[0] != len(rows) or not 1 <= targets.shape[1] <= MAX_TARGETS:
        raise ReadoutError("readout target dimensions differ from the captured windows")
    if not _bit_equal(targets, _numeric(captured.array(original_targets), "original targets")):
        raise ReadoutError("readout targets differ from the original capture")
    readout_rows = document.get("rows")
    if not isinstance(readout_rows, list) or len(readout_rows) != len(rows) or len(rows) != len(fitted.split["row_groups"]):
        raise ReadoutError("readout rows differ from the original captured windows")
    for index, (source, row) in enumerate(zip(rows, readout_rows, strict=True)):
        checkpoint()
        if (not isinstance(row, dict) or type(row.get("row")) is not int or row["row"] != index
                or row.get("name") != source.get("name")
                or row.get("group_id") != fitted.split["row_groups"][index]
                or row.get("group_id") != source.get("group_id")
                or row.get("initialization") != {"mode": "pretrained"}):
            raise ReadoutError("readout row order, group, or initialization differs")
        expected, actual = captured.reference(source.get("frames")), readout.reference(row.get("frames"))
        _identity(actual, expected, "readout frame")
        captured.read(expected)
        readout.read(actual)
    if not len(cases) == len(selected) == len(observations) or not cases:
        raise ReadoutError("readout cases and selected observations disagree")
    capture_rows = [picked["capture_row"] for picked in selected]
    for case, picked, index in zip(cases, selected, capture_rows, strict=True):
        if (type(index) is not int or index not in fitted.split[split_role + "_rows"]
                or picked.get("group_id") != fitted.split["row_groups"][index]
                or case.get("group_id") != picked["group_id"] or case.get("name") != picked.get("name")):
            raise ReadoutError("readout case row or group differs from the selected partition window")
        _identity(campaign.reference(case["inputs"]["frames"]),
                  readout.reference(readout_rows[index]["frames"]), "readout campaign frame")

    width = latents.shape[1]
    pooling = document.get("pooling", {})
    shape = pooling.get("source_shape")
    if (not isinstance(shape, list) or not 1 <= len(shape) <= 6
            or any(type(size) is not int or size <= 0 for size in shape) or shape[-1] != width):
        raise ReadoutError("readout pooling source shape is invalid")
    shape = tuple(shape)
    if (pooling.get("method") != "mean" or pooling.get("feature_axis") != -1
            or pooling.get("reduced_axes") != list(range(len(shape) - 1))
            or pooling.get("output_dtype") != "<f8" or pooling.get("one_row_per_window") is not True):
        raise ReadoutError("readout pooling must be feature-last f64 mean pooling")
    if not isinstance(pooling.get("source_dtype"), str):
        raise ReadoutError("readout pooling source dtype is missing")
    try:
        dtype = np.dtype(pooling["source_dtype"])
    except (TypeError, ValueError):
        raise ReadoutError("readout pooling source dtype is invalid") from None
    if dtype.kind not in "iuf" or latents.dtype.str != "<f8":
        raise ReadoutError("readout pooling dtype is unsupported")
    train_rows, arms = fitted.split["train_rows"], 1 + len(fitted.controls)
    # Retain pooled outputs only. Allow six raw-array equivalents for the two
    # tap snapshots, comparisons, finite-value masks, and tolerance arithmetic.
    # Release each control before loading the next one.
    raw_bytes = math.prod(shape) * max(dtype.itemsize, 8)
    pooled_bytes = 8 * ((len(rows) + len(train_rows) + len(cases)) * (width + targets.shape[1])
                        + len(cases) * arms * width + width)
    if pooled_bytes + 6 * raw_bytes > MAX_READOUT_BYTES:
        raise ReadoutError("readout arrays exceed their aggregate numeric memory bound")

    def checked(array, label):
        array = _numeric(array, label)
        if array.shape != shape or array.dtype != dtype:
            raise ReadoutError(label + " shape or dtype differs from its captured tap")
        return array

    def pooled(array):
        with np.errstate(over="raise", invalid="raise"):
            result = np.mean(array, axis=tuple(range(array.ndim - 1)), dtype=np.float64)
        if not np.isfinite(result).all():
            raise ReadoutError("readout pooled activation is non-finite")
        return result

    def captured_tap(index):
        checkpoint()
        row = readout_rows[index]
        descriptor = row.get("tap", {})
        name = "worker/" + row["job_id"] + "." + tap.replace("/", "_") + ".npy"
        if (descriptor.get("name") != name or descriptor.get("shape") != list(shape)
                or descriptor.get("dtype") != dtype.str):
            raise ReadoutError("raw readout capture tap identity or shape metadata differs")
        if any(head.get("output", {}).get("name") == name for head in row.get("heads", {}).values()):
            raise ReadoutError("raw readout capture tap aliases a prediction head")
        actual = checked(readout.array(descriptor), "raw readout capture tap")
        if not _bit_equal(pooled(actual), latents[index]):
            raise ReadoutError("raw readout capture tap does not reproduce its pooled latent")
        return actual

    def response_tap(response, job):
        checkpoint()
        if (not isinstance(response, dict) or response.get("schema") != "frob.wm.ipc/1"
                or response.get("status") != "ok" or response.get("job") != job
                or response.get("initialization") != {"mode": "pretrained"}
                or not isinstance(response.get("job_id"), str)):
            raise ReadoutError("readout response is not a successful pretrained inference")
        outputs = response.get("outputs")
        if not isinstance(outputs, list) or not outputs:
            raise ReadoutError("readout response output inventory is missing")
        inventory, folded = {}, set()
        for descriptor in outputs:
            item = campaign.reference(descriptor)
            name = item["name"]
            if name.casefold() in folded:
                raise ReadoutError("readout response has duplicate output names")
            folded.add(name.casefold())
            inventory[name] = descriptor
        name = response["job_id"] + "." + tap.replace("/", "_") + ".npy"
        if name not in inventory:
            raise ReadoutError("selected readout tap is absent from its response inventory")
        if any(head.get("output", {}).get("name") == name for head in response.get("heads", {}).values()):
            raise ReadoutError("selected readout tap aliases a prediction head")
        return checked(campaign.array(inventory[name]), "observed readout tap")

    for index in range(len(rows)):
        raw = captured_tap(index)
        del raw
    atol, rtol = (_tolerance(config.get(key), key) for key in ("self_anchor_atol", "self_anchor_rtol"))
    edited = np.empty((len(cases), arms, width), dtype=np.float64)
    for case_index, (case, capture_row, (primary, controls)) in enumerate(
            zip(cases, capture_rows, observations, strict=True)):
        checkpoint()
        baseline = response_tap(case.get("baseline"), "infer")
        if not _bit_equal(baseline, captured_tap(capture_row)):
            raise ReadoutError("campaign readout baseline differs from the captured raw tap")
        control_arms = case.get("control_arms", [])
        if not isinstance(control_arms, list):
            raise ReadoutError("readout control arms must be a list")
        case_arms, arm_observations = [case, *control_arms], [primary, *controls]
        if len(case_arms) != arms or len(arm_observations) != arms:
            raise ReadoutError("readout control inventory differs from the fitted arms")
        for arm_index, (arm, observation) in enumerate(zip(case_arms, arm_observations, strict=True)):
            checks = arm.get("controls", {})
            if set(checks) != {"zero_edit", "self_anchor"}:
                raise ReadoutError("readout matched controls are missing")
            zero, anchor = checks["zero_edit"], checks["self_anchor"]
            observed = response_tap(zero.get("response"), "infer-edit")
            if zero.get("bit_identical") is not True or not _bit_equal(observed, baseline):
                raise ReadoutError("zero-edit readout differs from baseline")
            del observed
            observed = response_tap(anchor.get("response"), "infer-edit")
            if (anchor.get("allclose") is not True
                    or _tolerance(anchor.get("atol"), "self-anchor atol") != atol
                    or _tolerance(anchor.get("rtol"), "self-anchor rtol") != rtol
                    or not _within_baseline_tolerance(observed, baseline, atol, rtol, np)):
                raise ReadoutError("self-anchor readout differs from baseline")
            del observed
            observed = response_tap(observation.get("response"), "infer-edit")
            edited[case_index, arm_index] = pooled(observed)
            del observed
        del baseline
    checkpoint()
    result = {
        "train_latents": latents[train_rows], "train_targets": targets[train_rows],
        "selected_latents": latents[capture_rows], "selected_targets": targets[capture_rows],
        "edited_selected_latents": edited,
        "train_groups": [fitted.split["row_groups"][index] for index in train_rows],
        "selected_groups": [fitted.split["row_groups"][index] for index in capture_rows],
        "selected_capture_rows": capture_rows,
        "diagnostics": {
            "schema": SCHEMA, "tap": tap, "selection": selection, "edit_tap": fitted.tap,
            "train_capture_rows": train_rows, "selected_capture_rows": capture_rows, "split_role": split_role,
            "arm_names": ["primary", *[arm["name"] for arm in fitted.controls]],
            "source_shape": list(shape), "source_dtype": dtype.str,
            "capture_frames_targets_split_bound": True, "raw_capture_pooling_verified": True,
            "natural_checkpoint_taps_verified": True, "matched_control_taps_verified": True,
            "edited_checkpoint_taps_verified": True, "downstream_order_attested": False,
            "model_identity_attested": False, "group_provenance_attested": False,
            "numeric_memory_bound_bytes": pooled_bytes + 6 * raw_bytes,
            "scope": "retained second-tap observations in the explicit data partition; no causal-use verdict",
            "limitations": [
                "Different tap names and invocation selectors do not prove that the readout runs after the edit.",
                "A fixed linear readout cannot rule out downstream reconstruction or nonlinear information.",
                "Original edit receipts and fitted factors are bound by the caller before readout collection.",
            ],
        },
    }
    if split_role == "heldout":
        result.update(heldout_latents=result["selected_latents"], heldout_targets=result["selected_targets"],
                      edited_heldout_latents=edited, heldout_groups=result["selected_groups"])
        result["diagnostics"]["heldout_capture_rows"] = capture_rows
    return result


def collect_readout_data(captured, readout, fitted, campaign, rows, cases, selected, observations,
                         *, split_role="heldout", checkpoint=None):
    """Collect pooled natural and actually edited readout activations.

    Selected outputs retain campaign case order, including repeated windows.
    The default held-out role retains its historical output aliases. Explicit
    training campaigns return only generic selected-row names for fitting.
    ``observations`` contains the already-bound primary/random pair per case.
    The caller must recheck all consumed bundle bytes and lineage before
    publication, just as it does for the original capture and campaign.
    """
    if checkpoint is not None and not callable(checkpoint):
        raise ReadoutError("checkpoint must be callable or absent")

    def check():
        if checkpoint is not None:
            checkpoint()

    try:
        return _collect(captured, readout, fitted, campaign, rows, cases, selected, observations, split_role, check)
    except (ActivationError, FitError, ExperimentError) as error:
        raise ReadoutError(str(error)) from None
    except (KeyError, TypeError, IndexError, OverflowError, FloatingPointError, MemoryError):
        raise ReadoutError("invalid or unbounded readout diagnostic input") from None
