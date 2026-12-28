"""Read fitted intervention bundles without reopening authenticated arrays.

Digests bind local bytes, and group checks bind caller-supplied labels. Neither
establishes checkpoint identity, independent recordings, or a causal verdict.
The campaign runner remains responsible for actual inference and publication.
"""

from copy import deepcopy
import json
import os
from pathlib import Path
import time

try:
    from .nexar_wm_client import _npy_metadata, _open_regular, _snapshot, hash_bytes
    from .nexar_wm_interventions import (
        CASES_SCHEMA, CONTROLS_SCHEMA, MARK_SCHEMA, MAX_CASES, MAX_CONTROL_ARMS,
        MAX_OUTPUT_QUOTA_BYTES, ExperimentError, _DIGEST, _FILE, _authorization,
        _bad_constant, _case_specs, _json_object, _lineage, _mark_set,
        _metadata_bytes, _tap_name,
    )
except ImportError:
    from nexar_wm_client import _npy_metadata, _open_regular, _snapshot, hash_bytes
    from nexar_wm_interventions import (
        CASES_SCHEMA, CONTROLS_SCHEMA, MARK_SCHEMA, MAX_CASES, MAX_CONTROL_ARMS,
        MAX_OUTPUT_QUOTA_BYTES, ExperimentError, _DIGEST, _FILE, _authorization,
        _bad_constant, _case_specs, _json_object, _lineage, _mark_set,
        _metadata_bytes, _tap_name,
    )


FIT_SCHEMA = "frob.wm.intervention-fit/1"
MAX_FIT_METADATA_BYTES = 8 * 1024 * 1024
MAX_FEATURES = 1024
MAX_RANK = 64
MAX_ROWS = 65536


def _document(payload):
    try:
        result = json.loads(payload, object_pairs_hook=_json_object, parse_constant=_bad_constant)
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        raise ExperimentError("invalid fitted-bundle JSON") from None
    if not isinstance(result, dict):
        raise ExperimentError("fitted-bundle metadata must be an object")
    return result


def _group(value):
    if not isinstance(value, str) or not _FILE.fullmatch(value) or ".." in value or value == ".":
        raise ExperimentError("invalid fitted group identifier")
    return value


def _selection(value):
    if value is None:
        return None
    if not isinstance(value, dict) or set(value) - {"output_path", "invocation"}:
        raise ExperimentError("invalid fitted tap selection")
    if "output_path" in value:
        path = value["output_path"]
        if not isinstance(path, list) or len(path) > 16 or any(
            not ((type(item) is int and 0 <= item <= 2**31)
                 or (isinstance(item, str) and len(item) <= 128)) for item in path
        ):
            raise ExperimentError("invalid fitted tap output path")
    if "invocation" in value and (type(value["invocation"]) is not int or not 0 <= value["invocation"] <= 2**31):
        raise ExperimentError("invalid fitted tap invocation")
    return deepcopy(value)


class FittedBundle:
    """A bounded immutable snapshot of a fitter's report and complete inventory."""

    def __init__(self, path, *, mark, deadline, byte_quota):
        if type(byte_quota) is not int or not 1 <= byte_quota <= MAX_OUTPUT_QUOTA_BYTES:
            raise ExperimentError("invalid fitted-bundle byte quota")
        self.path = Path(path)
        self.root = self.path.parent
        self.deadline = deadline
        self.scope = mark
        self.byte_quota = byte_quota
        self.payloads = {}
        self.metadata = {}
        self.case_sources = {}
        payload = self._read(self.path, MAX_FIT_METADATA_BYTES)
        self.report_identity = {"schema": FIT_SCHEMA, "bytes": len(payload), "blake3": hash_bytes(payload)}
        self.document = doc = _document(payload)
        if (
            doc.get("schema") != FIT_SCHEMA or doc.get("method") not in ("leace", "interchange")
            or type(doc.get("rank")) is not int or not 1 <= doc["rank"] <= MAX_RANK
            or doc.get("model_identity_attested") is not False
            or doc.get("group_provenance_attested") is not False
        ):
            raise ExperimentError("invalid fitted-bundle schema, method, rank or attestation")
        flags = doc.get("authorization")
        if not isinstance(flags, dict) or set(flags) != set(_authorization()) or any(value is not False for value in flags.values()):
            raise ExperimentError("fitted bundle cannot grant authorization")
        self.method, self.rank, self.tap = doc["method"], doc["rank"], _tap_name(doc.get("tap"))
        self.selection = _selection(doc.get("declared_tap_selection"))
        identity = doc.get("declared_model_weight_id")
        if identity is not None and (not isinstance(identity, str) or not _DIGEST.fullmatch(identity)):
            raise ExperimentError("invalid declared checkpoint identity")
        self._split(doc.get("split"))
        internal_mark = doc.get("mark")
        if not isinstance(internal_mark, dict) or set(internal_mark) != {"schema", "private_namespaces", "licences"} or internal_mark["schema"] != MARK_SCHEMA:
            raise ExperimentError("invalid fitted-bundle mark")
        _mark_set(internal_mark["private_namespaces"])
        _mark_set(internal_mark["licences"])
        self.internal_mark = internal_mark
        inventory = doc.get("artifacts")
        if not isinstance(inventory, dict) or not 6 <= len(inventory) <= 7 + 2 * MAX_CONTROL_ARMS:
            raise ExperimentError("invalid fitted artifact inventory")
        self.inventory = {name: self._descriptor(value) for name, value in inventory.items()}
        if any(name != value["name"] for name, value in self.inventory.items()):
            raise ExperimentError("fitted artifact names disagree with their inventory keys")
        total = len(payload) + sum(value["bytes"] for value in self.inventory.values())
        if total > byte_quota:
            raise ExperimentError("fitted bundle exceeds its input byte quota")
        primary, normalization = doc.get("primary"), doc.get("normalization")
        if not isinstance(primary, dict) or set(primary) != {"u", "v"}:
            raise ExperimentError("fitted primary factors are missing")
        if not isinstance(normalization, dict) or set(normalization) != {"mean", "scale", "filters", "target_mean"}:
            raise ExperimentError("fitted normalization arrays are missing")
        self.primary = {role: self._reference(value) for role, value in primary.items()}
        self.anchor = self._reference(doc.get("anchor"))
        norms = {role: self._reference(value) for role, value in normalization.items()}
        if norms["mean"] != self.anchor:
            raise ExperimentError("fitted anchor differs from the training mean")
        required = {value["name"] for value in [*self.primary.values(), self.anchor, *norms.values()]}
        if len(required) != 6:
            raise ExperimentError("fitted factor and normalization files must be distinct")
        settings = doc.get("settings")
        count = settings.get("random_controls") if isinstance(settings, dict) else None
        if type(count) is not int or not 0 <= count <= MAX_CONTROL_ARMS:
            raise ExperimentError("invalid fitted random-control count")
        self.controls = []
        self.control_manifest = None
        controls = doc.get("control_arms")
        if count == 0:
            if controls is not None:
                raise ExperimentError("zero-control fit cannot supply a control manifest")
        else:
            descriptor = self._reference(controls)
            raw = self._authenticate(descriptor, metadata=True)
            control_doc = _document(raw)
            arms = control_doc.get("arms")
            if set(control_doc) != {"schema", "arms"} or control_doc["schema"] != CONTROLS_SCHEMA or not isinstance(arms, list) or len(arms) != count:
                raise ExperimentError("invalid fitted control manifest")
            names = {"primary"}
            for arm in arms:
                if not isinstance(arm, dict) or set(arm) != {"name", "kind", "u", "v"} or arm["kind"] != "random":
                    raise ExperimentError("fitted controls must be random factor pairs")
                name = arm["name"]
                if not isinstance(name, str) or not _FILE.fullmatch(name) or ".." in name or name == "." or len(name) > 64 or name.casefold() in names:
                    raise ExperimentError("invalid fitted control-arm name")
                names.add(name.casefold())
                resolved = {"name": name, "kind": "random"}
                for role in ("u", "v"):
                    leaf = arm[role]
                    if not isinstance(leaf, str) or leaf not in self.inventory or leaf in required:
                        raise ExperimentError("fitted control factor is missing or reused")
                    required.add(leaf)
                    resolved[role] = self.root / leaf
                self.controls.append(resolved)
            required.add(descriptor["name"])
            self.control_manifest = {"path": self.root / descriptor["name"], "blake3": descriptor["blake3"]}
        if set(self.inventory) != required:
            raise ExperimentError("fitted inventory contains missing or unreferenced artifacts")
        for descriptor in self.inventory.values():
            if descriptor["name"] not in self.payloads:
                self._authenticate(descriptor)
        u = self.array(self.root / self.primary["u"]["name"])
        if u.ndim != 2 or not 1 <= u.shape[0] <= MAX_FEATURES or u.shape[1] != self.rank:
            raise ExperimentError("fitted primary shape differs from its rank or feature bound")
        width = u.shape[0]
        shapes = {self.primary["u"]["name"]: (width, self.rank), self.primary["v"]["name"]: (width, self.rank),
                  self.anchor["name"]: (width,), norms["scale"]["name"]: (width,),
                  norms["filters"]["name"]: (width, self.rank), norms["target_mean"]["name"]: (self.rank,)}
        for arm in self.controls:
            for role in ("u", "v"):
                shapes[arm[role].name] = (width, self.rank)
        for name, shape in shapes.items():
            if self.metadata[name][1] != shape:
                raise ExperimentError("fitted tensor dimensions are inconsistent")
        if not (self.array(self.root / norms["scale"]["name"]) > 0).all():
            raise ExperimentError("fitted normalization scales must be positive")
        self.lineage_paths = {"fit_report": self.path, **{"fit_" + name: self.root / name for name in self.inventory}}
        self.sidecar_mark, self.mark_sources = _lineage(mark, self.lineage_paths)
        self.checkpoint()

    def checkpoint(self):
        if time.monotonic() >= self.deadline:
            raise ExperimentError("fitted campaign exceeded its wall-time budget")

    def _read(self, path, maximum):
        self.checkpoint()
        fd = _open_regular(path)
        try:
            if os.fstat(fd).st_size > maximum:
                raise ExperimentError("fitted artifact exceeds its byte bound")
        except BaseException:
            os.close(fd)
            raise
        raw, _digest = _snapshot(fd, deadline=self.deadline)
        if len(raw) > maximum:
            raise ExperimentError("fitted artifact exceeds its byte bound")
        self.checkpoint()
        return raw

    def _descriptor(self, value):
        if not isinstance(value, dict) or set(value) != {"name", "bytes", "blake3"}:
            raise ExperimentError("invalid fitted artifact descriptor")
        name = value["name"]
        if not isinstance(name, str) or not _FILE.fullmatch(name) or ".." in name or name == ".":
            raise ExperimentError("fitted artifacts require safe bundle-local filenames")
        if type(value["bytes"]) is not int or not 0 < value["bytes"] <= 256 * 1024 * 1024:
            raise ExperimentError("invalid fitted artifact byte length")
        if not isinstance(value["blake3"], str) or not _DIGEST.fullmatch(value["blake3"]):
            raise ExperimentError("invalid fitted artifact digest")
        return deepcopy(value)

    def _reference(self, value):
        descriptor = self._descriptor(value)
        if self.inventory.get(descriptor["name"]) != descriptor:
            raise ExperimentError("fitted descriptor disagrees with the artifact inventory")
        return descriptor

    def _authenticate(self, descriptor, *, metadata=False):
        maximum = min(descriptor["bytes"], MAX_FIT_METADATA_BYTES if metadata else 256 * 1024 * 1024)
        raw = self._read(self.root / descriptor["name"], maximum)
        if len(raw) != descriptor["bytes"] or hash_bytes(raw) != descriptor["blake3"]:
            raise ExperimentError("fitted artifact digest or byte length mismatch")
        if not metadata:
            info = _npy_metadata(raw, deadline=self.deadline)
            # Every tensor emitted by the fitter is at most feature-width by rank.
            # Reject oversized authentic arrays before retaining many snapshots.
            if len(info[1]) not in (1, 2) or any(size <= 0 for size in info[1]) or info[1][0] > MAX_FEATURES or (len(info[1]) == 2 and info[1][1] > MAX_RANK):
                raise ExperimentError("fitted array exceeds its dimension bounds")
            self.metadata[descriptor["name"]] = info
        self.payloads[descriptor["name"]] = raw
        return raw

    def array(self, path):
        import numpy as np

        path = Path(path)
        if path.parent != self.root or path.name not in self.metadata:
            raise ExperimentError("array is not part of the authenticated fitted bundle")
        dtype, shape, fortran, offset, _size = self.metadata[path.name]
        return np.frombuffer(self.payloads[path.name], dtype=dtype, offset=offset).reshape(shape, order="F" if fortran else "C")

    def contains_array(self, path):
        path = Path(path)
        return path.parent == self.root and path.name in self.metadata

    def _split(self, split):
        if not isinstance(split, dict) or set(split) != {"train_groups", "heldout_groups", "train_rows", "heldout_rows", "row_groups"}:
            raise ExperimentError("invalid fitted training split")
        for field in ("train_groups", "heldout_groups", "row_groups"):
            values = split[field]
            if not isinstance(values, list) or not 1 <= len(values) <= MAX_ROWS:
                raise ExperimentError("invalid fitted split group count")
            for value in values:
                _group(value)
        train, heldout = set(split["train_groups"]), set(split["heldout_groups"])
        if len(train) != len(split["train_groups"]) or len(heldout) != len(split["heldout_groups"]) or train & heldout or train | heldout != set(split["row_groups"]):
            raise ExperimentError("fitted training and held-out groups must form a disjoint complete split")
        for field, groups in (("train_rows", train), ("heldout_rows", heldout)):
            rows = split[field]
            if not isinstance(rows, list) or any(type(index) is not int for index in rows) or rows != [i for i, group in enumerate(split["row_groups"]) if group in groups]:
                raise ExperimentError("fitted split rows disagree with their groups")
        if len(split["train_rows"]) < 4:
            raise ExperimentError("fitted split has too few training rows")
        self.split, self.heldout = deepcopy(split), heldout

    def _campaign_groups(self, split_role):
        if not isinstance(split_role, str) or split_role not in ("heldout", "train"):
            raise ExperimentError("fitted campaign split_role must be heldout or train")
        if split_role == "train" and self.method != "leace":
            raise ExperimentError("training diagnostic campaigns require LEACE factors")
        return set(self.split["heldout_groups" if split_role == "heldout" else "train_groups"])

    def cases(self, cases, *, split_role="heldout"):
        """Bind case groups to one explicit split; training runs are diagnostic.

        The default admits held-out cases only. Training captures for readout
        refits must opt in and cannot mix held-out groups into the same run.
        """
        allowed_groups = self._campaign_groups(split_role)
        manifest = None
        if isinstance(cases, (str, os.PathLike)):
            path = Path(cases)
            payload = _metadata_bytes(path)
            document = _document(payload)
            if set(document) != {"schema", "cases"} or document["schema"] != CASES_SCHEMA:
                raise ExperimentError("invalid fitted campaign case manifest")
            cases = document["cases"]
            manifest = {"path": path, "blake3": hash_bytes(payload)}
        if not isinstance(cases, (tuple, list)) or not 1 <= len(cases) <= MAX_CASES:
            raise ExperimentError("a fitted campaign requires one through sixty-four cases")
        prepared = []
        for case in cases:
            required = {"name", "group_id", "frames_npy"}
            if self.method == "interchange":
                required |= {"source_frames_npy", "source_group_id"}
            if not isinstance(case, dict) or set(case) != required:
                raise ExperimentError("fitted cases require method-specific source groups and forbid manual anchors")
            if _group(case["group_id"]) not in allowed_groups:
                if split_role == "heldout":
                    raise ExperimentError("fitted campaign base group is not held out")
                raise ExperimentError("training diagnostic campaign base group is not in the training split")
            item = {key: value for key, value in case.items() if key != "source_group_id"}
            if self.method == "interchange":
                if _group(case["source_group_id"]) not in allowed_groups:
                    raise ExperimentError("fitted campaign source group is not held out")
            for role in ("frames_npy", "source_frames_npy"):
                if role in item and manifest is not None:
                    if not isinstance(item[role], (str, os.PathLike)) or not os.fspath(item[role]):
                        raise ExperimentError("case arrays require local file paths")
                    path = Path(item[role])
                    item[role] = path if path.is_absolute() else manifest["path"].parent / path
            if self.method == "leace":
                item["anchor"] = self.root / self.anchor["name"]
            prepared.append(item)
        result, _unused = _case_specs(prepared)
        self.case_sources = {case["name"]: case["source_group_id"] for case in cases if "source_group_id" in case}
        self.checkpoint()
        return result, manifest

    def join_mark(self, mark):
        joined = {"schema": MARK_SCHEMA}
        for field in ("private_namespaces", "licences"):
            values = _mark_set(mark[field]) | _mark_set(self.internal_mark[field]) | _mark_set(self.sidecar_mark[field])
            if len(values) > 256:
                raise ExperimentError("fitted lineage exceeds its set bounds")
            joined[field] = sorted(values)
        return joined

    def check_selection(self, actual):
        if self.selection is not None and json.dumps(actual, sort_keys=True) != json.dumps(self.selection, sort_keys=True):
            raise ExperimentError("checkpoint tap selection differs from the fitted declaration")

    def recheck(self):
        raw = self._read(self.path, MAX_FIT_METADATA_BYTES)
        if len(raw) != self.report_identity["bytes"] or hash_bytes(raw) != self.report_identity["blake3"]:
            raise ExperimentError("fit report changed during the campaign")
        for descriptor in self.inventory.values():
            raw = self._read(self.root / descriptor["name"], descriptor["bytes"])
            if len(raw) != descriptor["bytes"] or hash_bytes(raw) != descriptor["blake3"]:
                raise ExperimentError("fitted artifact changed during the campaign")
        mark, sources = _lineage(self.scope, self.lineage_paths)
        if mark != self.sidecar_mark or sources != self.mark_sources:
            raise ExperimentError("fitted lineage changed during the campaign")
        self.checkpoint()

    def provenance(self, *, split_role="heldout"):
        self._campaign_groups(split_role)
        result = {
            "report": dict(self.report_identity), "method": self.method, "rank": self.rank,
            "artifacts": deepcopy(self.inventory), "split": deepcopy(self.split),
            "declared_tap_selection": deepcopy(self.selection),
            "declared_model_weight_id": self.document.get("declared_model_weight_id"),
            "model_identity_attested": False, "group_provenance_attested": False,
            "split_role": split_role,
            "declared_heldout_membership_checked": split_role == "heldout",
            "scope": ("digest-bound fitted factors and declared held-out membership; no causal-use verdict"
                      if split_role == "heldout" else
                      "digest-bound fitted factors and declared training membership; diagnostic inputs only, not held-out effects or a causal-use verdict"),
        }
        if split_role == "train":
            result["declared_training_membership_checked"] = True
        return result
