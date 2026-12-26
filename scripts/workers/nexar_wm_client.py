#!/usr/bin/env python3
"""Bounded client for one persistent, offline ``frob.wm.ipc/1`` worker.

This is an out-of-core experiment building block, not a replacement for model
admission, pilot registration, or the native statistical analysis. It launches
only the adjacent worker script with a fixed argv. NumPy is optional until an
array is staged or returned. Live file verification can use the same optional
single-threaded BLAKE3 binding as the worker.
"""

import ast
import importlib.util
import io
import json
import math
import os
from pathlib import Path
import re
import selectors
import signal
import stat
import struct
import subprocess
import sys
import threading
import time


SCHEMA = "frob.wm.ipc/1"
MAX_FRAME_BYTES = 1024 * 1024
MAX_ARRAY_BYTES = 256 * 1024 * 1024
MAX_NPY_HEADER_BYTES = 64 * 1024
DEFAULT_OUTPUT_QUOTA_BYTES = 512 * 1024 * 1024
MAX_OUTPUT_QUOTA_BYTES = 16 * 1024 * 1024 * 1024
MAX_OUTPUTS = 512
MAX_STDERR_BYTES = 16 * 1024
JOBS = frozenset(("describe", "infer", "infer-edit", "shutdown"))
AUTHORIZATION = {
    "execution_authorized": False,
    "hardware_safety_signoff": False,
    "sim_to_real_certified": False,
}
HEAD_KINDS = frozenset(("speed", "ego-path", "collision-risk", "trajectories", "action", "other"))
_NAME = re.compile(r"[A-Za-z0-9_.-]{1,128}\Z")
_DIGEST = re.compile(r"[0-9a-f]{64}\Z")
_BLAKE3 = None


class ClientError(Exception):
    """A bounded transport, file, or protocol diagnostic."""


class WorkerRefusal(ClientError):
    """A valid non-ok reply; the same worker may accept a subsequent request."""

    def __init__(self, response):
        self.response = response
        self.status = response["status"]
        self.job_id = response["job_id"]
        super().__init__(f"worker refused job: {self.status}")


def _hasher(mode="nexar-hf"):
    """Return streaming update and digest functions without changing file I/O."""
    global _BLAKE3
    if mode == "nexar-hf":
        try:
            from blake3 import blake3
        except ImportError:
            pass
        else:
            native = blake3(max_threads=1)
            return native.update, native.digest
    if _BLAKE3 is None:
        source = Path(__file__).resolve().parents[2] / "tools/oracle/design_canon/blake3_ref.py"
        spec = importlib.util.spec_from_file_location("frob_client_blake3", source)
        if spec is None or spec.loader is None:
            raise ClientError("BLAKE3 implementation is unavailable")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        _BLAKE3 = module
    reference = _BLAKE3.Blake3Hasher()
    return reference.update, reference.finalize


def _name(value, *, limit=128):
    if (
        not isinstance(value, str) or len(value) > limit
        or not _NAME.fullmatch(value) or ".." in value or value == "."
    ):
        raise ClientError("invalid scratch-relative name")
    return value


def _deadline(deadline):
    if deadline is not None and time.monotonic() >= deadline:
        raise ClientError("worker request timed out")


def _open_regular(path, *, dir_fd=None):
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    try:
        fd = os.open(path, flags, dir_fd=dir_fd)
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            os.close(fd)
            raise ClientError("array must be a regular file")
        return fd
    except OSError:
        raise ClientError("regular file is unavailable") from None


def hash_file(path):
    """Stream a regular file into BLAKE3 without loading its contents into RAM."""
    with os.fdopen(_open_regular(path), "rb") as handle:
        update, finish = _hasher()
        while chunk := handle.read(1024 * 1024):
            update(chunk)
    return finish().hex()


def hash_bytes(payload):
    """Hash in-memory identity bytes with the same BLAKE3 implementation."""
    update, finish = _hasher()
    update(payload)
    return finish().hex()


def _snapshot(fd, *, deadline=None, mode="nexar-hf"):
    data = bytearray()
    with os.fdopen(fd, "rb") as handle:
        update, finish = _hasher(mode)
        initial = os.fstat(handle.fileno()).st_size
        if initial > MAX_ARRAY_BYTES:
            raise ClientError("array exceeds file bounds")
        while True:
            _deadline(deadline)
            chunk = handle.read(min(1024 * 1024, MAX_ARRAY_BYTES + 1 - len(data)))
            if not chunk:
                break
            data.extend(chunk)
            if len(data) > MAX_ARRAY_BYTES:
                raise ClientError("array exceeds file bounds")
            update(chunk)
        if len(data) != initial:
            raise ClientError("array changed size while being read")
    _deadline(deadline)
    return bytes(data), finish().hex()


def _shape(value):
    if not isinstance(value, (list, tuple)) or len(value) > 6:
        raise ClientError("array rank exceeds bounds")
    count = 1
    for dimension in value:
        if type(dimension) is not int or not 0 <= dimension <= 2**31:
            raise ClientError("array dimension exceeds bounds")
        count *= dimension
        if count > MAX_ARRAY_BYTES // 4:
            raise ClientError("array shape exceeds byte bounds")
    return tuple(value), count


def _npy_metadata(payload, *, deadline=None):
    """Validate numeric NPY independently of the producer, before NumPy loads it."""
    if len(payload) > MAX_ARRAY_BYTES or len(payload) < 10 or payload[:6] != b"\x93NUMPY":
        raise ClientError("array is not a bounded NPY file")
    version = payload[6:8]
    if version == b"\x01\x00":
        prefix, size = 10, struct.unpack_from("<H", payload, 8)[0]
    elif version == b"\x02\x00" and len(payload) >= 12:
        prefix, size = 12, struct.unpack_from("<I", payload, 8)[0]
    else:
        raise ClientError("unsupported NPY version")
    if not 0 < size <= MAX_NPY_HEADER_BYTES or prefix + size > len(payload):
        raise ClientError("NPY header exceeds bounds")
    raw = payload[prefix:prefix + size]
    if not raw.endswith(b"\n"):
        raise ClientError("invalid NPY header")
    try:
        syntax = ast.parse(raw.decode("latin1").strip(), mode="eval").body
        if not isinstance(syntax, ast.Dict) or len(syntax.keys) != 3:
            raise ValueError
        keys = [ast.literal_eval(key) for key in syntax.keys]
        if len(set(keys)) != 3 or set(keys) != {"descr", "fortran_order", "shape"}:
            raise ValueError
        header = ast.literal_eval(syntax)
    except (ValueError, TypeError, SyntaxError, RecursionError):
        raise ClientError("invalid NPY header") from None
    dtype, shape, fortran = header["descr"], header["shape"], header["fortran_order"]
    if dtype not in ("<f4", "<f8") or type(fortran) is not bool or not isinstance(shape, tuple):
        raise ClientError("unsupported NPY dtype, shape, or layout")
    shape, elements = _shape(shape)
    itemsize = 4 if dtype == "<f4" else 8
    offset = prefix + size
    if elements > MAX_ARRAY_BYTES // itemsize or offset + elements * itemsize != len(payload):
        raise ClientError("NPY data length does not match its shape")
    values = struct.iter_unpack("<f" if itemsize == 4 else "<d", memoryview(payload)[offset:])
    for index, (value,) in enumerate(values):
        if index % 65536 == 0:
            _deadline(deadline)
        if not math.isfinite(value):
            raise ClientError("array contains non-finite values")
    _deadline(deadline)
    return dtype, shape, fortran, offset, elements


def _descriptor(value, *, require_size):
    expected = {"name", "blake3", "bytes"} if require_size else {"name", "blake3"}
    if not isinstance(value, dict) or set(value) != expected:
        raise ClientError("invalid array descriptor")
    _name(value["name"])
    if not isinstance(value["blake3"], str) or not _DIGEST.fullmatch(value["blake3"]):
        raise ClientError("invalid array digest")
    if require_size and (type(value["bytes"]) is not int or not 0 < value["bytes"] <= MAX_ARRAY_BYTES):
        raise ClientError("output byte length exceeds file bounds")
    return value


def _head_contract(declarations):
    """Keep a session-owned copy independent of the returned description."""
    if len(declarations) > 256:
        raise ClientError("too many declared prediction heads")
    contract, names = {}, set()
    for head in declarations:
        if not isinstance(head, dict):
            raise ClientError("invalid prediction head declaration")
        name = _name(head.get("name"))
        kind, shape = head.get("kind"), head.get("output_shape")
        if (name.casefold() in names or not isinstance(kind, str) or kind not in HEAD_KINDS
                or not isinstance(shape, list)):
            raise ClientError("invalid or duplicate prediction head declaration")
        names.add(name.casefold())
        dimensions, count = _shape(shape)
        if count > MAX_ARRAY_BYTES // 8:
            raise ClientError("declared prediction exceeds file bounds")
        contract[name] = kind, dimensions
    return contract


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ClientError("duplicate JSON response key")
        result[key] = value
    return result


def _finite_float(text):
    result = float(text)
    if not math.isfinite(result):
        raise ClientError("non-finite JSON response number")
    return result


def _reject_constant(_value):
    raise ClientError("non-finite JSON response number")


class WorkerClient:
    """One POSIX worker process and its caller-owned scratch directory.

    Construction opens the existing scratch directory but does not start a
    process. Staging and reading work before ``with client``. Closing a client
    permanently releases it; a new session requires a new instance.
    """

    def __init__(
        self, *, model_dir, scratch_dir, device="cpu", mode="nexar-hf",
        timeout_s=60.0, python_executable=sys.executable, worker_script=None,
    ):
        if mode not in ("synthetic", "nexar-hf"):
            raise ClientError("invalid worker mode")
        if type(timeout_s) not in (int, float) or not math.isfinite(timeout_s) or timeout_s <= 0:
            raise ClientError("timeout must be positive and finite")
        if not isinstance(device, str) or not re.fullmatch(r"cpu|mps|cuda(?::[0-9]+)?", device):
            raise ClientError("invalid worker device")
        self.scratch_dir = Path(scratch_dir).resolve()
        self.model_dir = str(Path(model_dir).resolve()) if model_dir else ""
        self.device, self.mode, self.timeout_s = device, mode, float(timeout_s)
        self.python_executable = os.fspath(python_executable)
        self.worker_script = str(Path(worker_script or Path(__file__).with_name("nexar_wm_worker.py")).resolve())
        self._proc = None
        self._closed = False
        self._shutdown = False
        self._inference_mode = None
        self._reported_device = None
        self._declared_heads = None
        self._head_sidecars = False
        self._lock = threading.Lock()
        self._stderr = bytearray()
        self._published = set()
        self._staged = set()
        try:
            self._scratch_fd = os.open(
                self.scratch_dir, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0) | getattr(os, "O_NOFOLLOW", 0),
            )
            if not stat.S_ISDIR(os.fstat(self._scratch_fd).st_mode):
                os.close(self._scratch_fd)
                raise ClientError("scratch must be an existing directory")
        except OSError:
            raise ClientError("scratch must be an existing directory") from None

    @property
    def pid(self):
        return self._proc.pid if self._proc is not None else None

    def __enter__(self):
        self._usable()
        if self._proc is not None:
            raise ClientError("worker has already been started")
        if os.name != "posix":
            raise ClientError("persistent worker supervision requires POSIX process groups")
        environment = dict(os.environ)
        environment.update({
            "HF_HUB_OFFLINE": "1", "TRANSFORMERS_OFFLINE": "1", "HF_DATASETS_OFFLINE": "1",
            "HF_HUB_DISABLE_TELEMETRY": "1", "TOKENIZERS_PARALLELISM": "false",
        })
        try:
            self._proc = subprocess.Popen(
                [self.python_executable, self.worker_script, "--serve", "--mode", self.mode,
                 "--model-dir", self.model_dir, "--device", self.device,
                 "--scratch-dir", str(self.scratch_dir)],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                bufsize=0, start_new_session=True, env=environment,
            )
            for pipe in (self._proc.stdin, self._proc.stdout, self._proc.stderr):
                os.set_blocking(pipe.fileno(), False)
        except (OSError, ValueError):
            self._stop(graceful=False)
            raise ClientError("worker process could not start") from None
        return self

    def __exit__(self, _type, _value, _traceback):
        try:
            self.close()
        except ClientError:
            if _type is None:
                raise
        return False

    def _usable(self):
        if self._closed:
            raise ClientError("worker client is closed")

    def _new_deadline(self):
        if type(self.timeout_s) not in (int, float) or not math.isfinite(self.timeout_s) or self.timeout_s <= 0:
            raise ClientError("timeout must be positive and finite")
        return time.monotonic() + self.timeout_s

    def _inventory(self):
        try:
            inventory = {}
            for name in os.listdir(self._scratch_fd):
                info = os.stat(name, dir_fd=self._scratch_fd, follow_symlinks=False)
                inventory[name] = (
                    info.st_dev, info.st_ino, info.st_mode, info.st_size,
                    info.st_mtime_ns, info.st_ctime_ns,
                )
            return inventory
        except OSError:
            raise ClientError("scratch inventory could not be inspected") from None

    def _check_inventory(self, before, outputs):
        after = self._inventory()
        if any(after.get(name) != info for name, info in before.items()):
            raise ClientError("worker changed or removed a pre-existing scratch entry")
        if set(after) - set(before) != set(outputs):
            raise ClientError("scratch additions do not match the output inventory")

    def _stage(self, name, payload, *, deadline, digest=None):
        self._usable()
        name = _name(name)
        _npy_metadata(payload, deadline=deadline)
        # Detect collisions even when scratch lives on a case-sensitive host.
        if name.casefold() in {entry.casefold() for entry in os.listdir(self._scratch_fd)}:
            raise ClientError("staged file already exists")
        if digest is None:
            update, finish = _hasher(self.mode)
            for start in range(0, len(payload), 1024 * 1024):
                _deadline(deadline)
                update(memoryview(payload)[start:start + 1024 * 1024])
            digest = finish().hex()
        _deadline(deadline)
        try:
            fd = os.open(
                name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0),
                0o600, dir_fd=self._scratch_fd,
            )
            with os.fdopen(fd, "wb") as handle:
                handle.write(payload)
        except OSError:
            raise ClientError("staged file could not be created without overwriting") from None
        _deadline(deadline)
        self._staged.add(name.casefold())
        return {"name": name, "blake3": digest}

    def stage_file(self, name, source_path):
        """Stage an authenticated numeric NPY snapshot without overwriting files."""
        self._usable()
        _name(name)
        deadline = self._new_deadline()
        payload, digest = _snapshot(_open_regular(source_path), deadline=deadline, mode=self.mode)
        return self._stage(name, payload, deadline=deadline, digest=digest)

    def stage_array(self, name, array):
        """Stage a finite NumPy f32/f64 array, preserving its shape and values."""
        self._usable()
        _name(name)
        deadline = self._new_deadline()
        try:
            import numpy as np
        except ImportError:
            raise ClientError("NumPy is required to stage arrays") from None
        if not isinstance(array, np.ndarray) or array.dtype not in (np.dtype("<f4"), np.dtype("<f8")):
            raise ClientError("staged array must have f32 or f64 dtype")
        _shape(array.shape)
        if array.nbytes > MAX_ARRAY_BYTES:
            raise ClientError("staged array exceeds file bounds")
        buffer = io.BytesIO()
        try:
            np.save(buffer, array, allow_pickle=False)
        except (ValueError, TypeError, OverflowError):
            raise ClientError("array could not be serialized") from None
        return self._stage(name, buffer.getvalue(), deadline=deadline)

    def _verified(self, descriptor, *, deadline=None):
        has_size = isinstance(descriptor, dict) and "bytes" in descriptor
        _descriptor(descriptor, require_size=has_size)
        payload, digest = _snapshot(
            _open_regular(descriptor["name"], dir_fd=self._scratch_fd), deadline=deadline, mode=self.mode,
        )
        if digest != descriptor["blake3"]:
            raise ClientError("array BLAKE3 digest does not match")
        if has_size and len(payload) != descriptor["bytes"]:
            raise ClientError("array byte length does not match its descriptor")
        return payload, _npy_metadata(payload, deadline=deadline)

    def read_array(self, descriptor):
        """Return an array view of one authenticated immutable file snapshot."""
        self._usable()
        try:
            deadline = self._new_deadline()
            payload, (dtype, shape, fortran, offset, elements) = self._verified(descriptor, deadline=deadline)
            try:
                import numpy as np
            except ImportError:
                raise ClientError("NumPy is required to read arrays") from None
            array = np.frombuffer(payload, dtype=dtype, count=elements, offset=offset).reshape(
                shape, order="F" if fortran else "C",
            )
            _deadline(deadline)
            return array
        except (ClientError, ValueError, OverflowError):
            self._stop(graceful=False)
            raise ClientError("output array failed authenticated numeric decoding") from None

    def _exchange(self, frame, deadline):
        proc = self._proc
        sent, received, expected = 0, bytearray(), None
        with selectors.DefaultSelector() as selector:
            selector.register(proc.stdin, selectors.EVENT_WRITE, "stdin")
            selector.register(proc.stdout, selectors.EVENT_READ, "stdout")
            selector.register(proc.stderr, selectors.EVENT_READ, "stderr")
            while True:
                _deadline(deadline)
                events = selector.select(max(0, deadline - time.monotonic()))
                if not events:
                    raise ClientError("worker request timed out")
                for key, _ in events:
                    try:
                        if key.data == "stdin":
                            sent += os.write(key.fd, memoryview(frame)[sent:sent + 65536])
                            if sent == len(frame):
                                selector.unregister(proc.stdin)
                            continue
                        chunk = os.read(key.fd, 65536)
                    except BlockingIOError:
                        continue
                    except OSError:
                        raise ClientError("worker pipe failed") from None
                    if key.data == "stderr":
                        if chunk:
                            self._stderr.extend(chunk)
                            if len(self._stderr) > MAX_STDERR_BYTES:
                                del self._stderr[:-MAX_STDERR_BYTES]
                        else:
                            selector.unregister(proc.stderr)
                        continue
                    if not chunk:
                        raise ClientError("worker closed stdout before a complete response")
                    received.extend(chunk)
                    if expected is None and len(received) >= 4:
                        size = struct.unpack_from("<I", received)[0]
                        if not 0 < size <= MAX_FRAME_BYTES:
                            raise ClientError("response frame exceeds bounds")
                        expected = 4 + size
                    if expected is not None and len(received) >= expected:
                        if len(received) != expected or sent != len(frame):
                            raise ClientError("unexpected extra or premature response data")
                        return bytes(received[4:])

    def _await_exit(self, deadline):
        """Require a successful shutdown and keep both output pipes drained."""
        proc = self._proc
        with selectors.DefaultSelector() as selector:
            selector.register(proc.stdout, selectors.EVENT_READ, "stdout")
            selector.register(proc.stderr, selectors.EVENT_READ, "stderr")
            while selector.get_map():
                _deadline(deadline)
                for key, _ in selector.select(min(0.05, max(0, deadline - time.monotonic()))):
                    try:
                        chunk = os.read(key.fd, 65536)
                    except BlockingIOError:
                        continue
                    if not chunk:
                        selector.unregister(key.fileobj)
                    elif key.data == "stdout":
                        raise ClientError("worker wrote extra data after shutdown")
                    else:
                        self._stderr.extend(chunk)
                        if len(self._stderr) > MAX_STDERR_BYTES:
                            del self._stderr[:-MAX_STDERR_BYTES]
        try:
            proc.wait(timeout=max(0, deadline - time.monotonic()))
        except subprocess.TimeoutExpired:
            raise ClientError("worker request timed out") from None
        if proc.returncode != 0:
            raise ClientError("worker exited unsuccessfully after shutdown")

    def _response(self, payload, *, job, job_id, tap_layers, quota, deadline, before):
        try:
            response = json.loads(
                payload.decode("utf-8"), object_pairs_hook=_unique_object,
                parse_float=_finite_float, parse_constant=_reject_constant,
            )
        except (ValueError, UnicodeError, RecursionError):
            raise ClientError("malformed JSON response") from None
        if not isinstance(response, dict) or response.get("schema") != SCHEMA:
            raise ClientError("response schema does not match")
        if response.get("job") != job or response.get("job_id") != job_id:
            raise ClientError("response job identity does not match")
        status = response.get("status")
        if not isinstance(status, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,63}", status):
            raise ClientError("invalid response status")
        authorization = response.get("authorization")
        if (
            not isinstance(authorization, dict) or set(authorization) != set(AUTHORIZATION)
            or any(value is not False for value in authorization.values())
        ):
            raise ClientError("response authorization flags must all be false")
        outputs = response.get("outputs")
        if not isinstance(outputs, list) or len(outputs) > MAX_OUTPUTS:
            raise ClientError("invalid output inventory")
        if status != "ok":
            error = response.get("error")
            if outputs or not isinstance(error, dict) or not all(
                isinstance(error.get(field), str) and 0 < len(error[field]) <= limit
                for field, limit in (("code", 128), ("message", 1024))
            ):
                raise ClientError("invalid worker refusal")
            self._check_inventory(before, ())
            _deadline(deadline)
            raise WorkerRefusal(response)
        # Control jobs identify the launcher. A live BADAS3 model identifies its
        # concrete backend on inference only, after a successful describe.
        inference = job in ("infer", "infer-edit")
        expected_mode = (self._inference_mode or self.mode) if inference else self.mode
        if response.get("model_mode") != expected_mode:
            raise ClientError("response model mode does not match")
        if job in ("describe", "shutdown") and outputs:
            raise ClientError("non-inference response published arrays")
        inventory, folded, total = {}, set(), 0
        # Validate every claimed length before opening any output file.
        for descriptor in outputs:
            _descriptor(descriptor, require_size=True)
            name, folded_name = descriptor["name"], descriptor["name"].casefold()
            if folded_name in folded or folded_name in self._staged or folded_name in self._published:
                raise ClientError("output filenames collide or were reused")
            folded.add(folded_name)
            total += descriptor["bytes"]
            if total > quota:
                raise ClientError("output inventory exceeds shared quota")
            inventory[name] = descriptor
        heads = response.get("heads", {})
        if not isinstance(heads, dict) or len(heads) > 256:
            raise ClientError("invalid head inventory")
        # Only live jobs publish prediction files. Synthetic mode returns
        # its scalar predictions inline, even after a successful describe.
        live = inference and self.mode == "nexar-hf"
        if live and self._declared_heads is not None and heads.keys() != self._declared_heads.keys():
            raise ClientError("prediction heads differ from the session description")
        head_outputs, head_names = {}, set()
        for name, head in heads.items():
            _name(name)
            if (
                name.casefold() in head_names or not isinstance(head, dict)
                or not isinstance(head.get("kind"), str) or head["kind"] not in HEAD_KINDS
            ):
                raise ClientError("invalid head descriptor")
            head_names.add(name.casefold())
            if not isinstance(head.get("shape"), list):
                raise ClientError("invalid head shape")
            shape, _ = _shape(head["shape"])
            descriptor = _descriptor(head.get("output"), require_size=True)
            if descriptor != inventory.get(descriptor["name"]) or descriptor["name"] in head_outputs:
                raise ClientError("head output does not match a unique inventory entry")
            if live:
                if descriptor["name"] != f"{job_id}.head.{name}.npy":
                    raise ClientError("prediction file does not belong to its job and head")
                if self._declared_heads is not None and self._declared_heads[name] != (head["kind"], shape):
                    raise ClientError("prediction kind or shape differs from the session description")
            head_outputs[descriptor["name"]] = shape
        if inference:
            if not live and head_outputs:
                raise ClientError("synthetic inference cannot publish prediction head files")
            if (not isinstance(tap_layers, tuple) or len(tap_layers) > 256
                    or any(not isinstance(tap, str) or not 1 <= len(tap) <= 128 for tap in tap_layers)):
                raise ClientError("worker accepted an invalid tap list")
            expected = {f"{job_id}.{tap.replace('/', '_')}.npy" for tap in tap_layers}
            # Heads cannot stand in for taps. Check the count as well as the
            # set because distinct layer names can escape to the same file.
            if len(expected) != len(tap_layers) or inventory.keys() - head_outputs.keys() != expected:
                raise ClientError("output files do not match the requested taps")
        if job == "describe":
            description = response.get("description")
            if not isinstance(description, dict) or not all(
                isinstance(description.get(key), kind)
                for key, kind in (("input", dict), ("heads", list), ("taps", dict))
            ):
                raise ClientError("invalid worker description")
            inference_mode = self.mode
            head_sidecars = False
            if description.get("model_type") == "badas3":
                if self.mode != "nexar-hf":
                    raise ClientError("worker description does not match the launcher mode")
                inference_mode = "badas3"
                head_sidecars = description.get("head_sidecars", False)
                if type(head_sidecars) is not bool:
                    raise ClientError("invalid BADAS3 head sidecar capability")
            if self._inference_mode is not None and (
                self._inference_mode != inference_mode or self._head_sidecars != head_sidecars
            ):
                raise ClientError("worker changed its inference backend")
            contract = _head_contract(description["heads"])
            if self._declared_heads is not None and contract != self._declared_heads:
                raise ClientError("worker changed its declared prediction heads")
        if job == "describe" or inference:
            # Older peers omit the field throughout. Once a session starts,
            # even a change from an unspecified ordinal to a specific one
            # would make the capture and its later replay disagree.
            report = description if job == "describe" else response
            device = report.get("device")
            if "device" in report and (
                not isinstance(device, str) or not re.fullmatch(r"(?:cpu|mps|cuda)(?::[0-9]+)?", device)
                or self.device not in (device, device.partition(":")[0])
                or (self.mode == "synthetic" and device != "cpu")
            ):
                raise ClientError("invalid or mismatched worker device")
            if self._inference_mode is not None and device != self._reported_device:
                raise ClientError("worker changed its reported device")
        self._check_inventory(before, inventory)
        for name, descriptor in inventory.items():
            _, metadata = self._verified(descriptor, deadline=deadline)
            if name in head_outputs and metadata[1] != head_outputs[name]:
                raise ClientError("head shape does not match its array")
        self._check_inventory(before, inventory)
        self._published.update(folded)
        if job == "describe" or inference:
            self._reported_device = device
        if job == "describe":
            self._inference_mode = inference_mode
            self._declared_heads = contract
            self._head_sidecars = head_sidecars
        elif inference:
            self._inference_mode = expected_mode
        return response

    def inference_params(self, params):
        """Return the wire parameters for the session's negotiated inference backend."""
        mode = self._inference_mode or self.mode
        # The gym's scalar-only option bypasses file verification, including
        # on a live session's first request before its heads are described.
        if mode == "nexar-hf" and params.get("head_sidecars") is False:
            raise ClientError("authenticated head sidecars cannot be disabled")
        if mode != "badas3":
            return params
        if not self._head_sidecars:
            raise ClientError("BADAS3 inference requires authenticated head sidecars")
        if params.get("head_sidecars", True) is not True:
            raise ClientError("authenticated BADAS3 head sidecars cannot be disabled")
        return {**params, "head_sidecars": True}

    def request(self, job, job_id, *, inputs=None, params=None, output_quota_bytes=DEFAULT_OUTPUT_QUOTA_BYTES):
        """Run one job; validate framing, inventory, digests and numeric arrays."""
        self._usable()
        if self._proc is None or self._shutdown:
            raise ClientError("worker is not running")
        if not isinstance(job, str) or job not in JOBS:
            raise ClientError("unsupported worker job")
        _name(job_id, limit=64)
        inputs = [] if inputs is None else inputs
        params = {} if params is None else params
        if not isinstance(inputs, list) or not isinstance(params, dict):
            raise ClientError("invalid job inputs or parameters")
        tap_layers = ()
        if job in ("infer", "infer-edit"):
            params = self.inference_params(params)
            # Serialize and verify the same snapshot even if the caller reuses
            # its list during the exchange. Invalid lists still go to the peer
            # so a normal refusal leaves the session usable.
            tap_layers = params.get("tap_layers", ())
            if isinstance(tap_layers, list):
                tap_layers = tuple(tap_layers)
                params = {**params, "tap_layers": tap_layers}
        for descriptor in inputs:
            _descriptor(descriptor, require_size=False)
        if type(output_quota_bytes) is not int or not 0 <= output_quota_bytes <= MAX_OUTPUT_QUOTA_BYTES:
            raise ClientError("invalid output quota")
        request = {
            "schema": SCHEMA, "job": job, "job_id": job_id,
            "inputs": inputs, "params": params, "output_quota_bytes": output_quota_bytes,
        }
        try:
            payload = json.dumps(request, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")
        except (TypeError, ValueError, RecursionError):
            raise ClientError("request is not finite JSON") from None
        if len(payload) > MAX_FRAME_BYTES:
            raise ClientError("request frame exceeds bounds")
        if not self._lock.acquire(blocking=False):
            raise ClientError("another worker request is in progress")
        try:
            deadline = self._new_deadline()
            before = self._inventory()
            raw = self._exchange(struct.pack("<I", len(payload)) + payload, deadline)
            response = self._response(
                raw, job=job, job_id=job_id, tap_layers=tap_layers,
                quota=output_quota_bytes, deadline=deadline, before=before,
            )
            _deadline(deadline)
            if job == "shutdown":
                self._await_exit(deadline)
                self._check_inventory(before, ())
                self._shutdown = True
            return response
        except WorkerRefusal:
            raise
        except BaseException:
            self._stop(graceful=False)
            raise
        finally:
            self._lock.release()

    def _stop(self, *, graceful):
        if self._closed:
            return
        self._closed = True
        proc = self._proc
        try:
            if proc is not None:
                if graceful and not self._shutdown and proc.poll() is None:
                    payload = json.dumps({
                        "schema": SCHEMA, "job": "shutdown", "job_id": "client-close",
                    }, separators=(",", ":")).encode("utf-8")
                    try:
                        self._exchange(
                            struct.pack("<I", len(payload)) + payload,
                            time.monotonic() + min(0.5, self.timeout_s),
                        )
                        self._await_exit(time.monotonic() + min(0.5, self.timeout_s))
                    except (ClientError, OSError, ValueError):
                        pass
                # Address the group even when the direct child has exited: its
                # descendants may still hold inherited stdout/stderr open.
                self._signal_group(proc, signal.SIGTERM)
                try:
                    proc.wait(timeout=0.25)
                except subprocess.TimeoutExpired:
                    pass
                self._signal_group(proc, signal.SIGKILL)
                proc.wait(timeout=2.0)
        finally:
            if proc is not None:
                for pipe in (proc.stdin, proc.stdout, proc.stderr):
                    if pipe is not None:
                        pipe.close()
            os.close(self._scratch_fd)

    @staticmethod
    def _signal_group(proc, sig):
        try:
            os.killpg(proc.pid, sig)
        except ProcessLookupError:
            return
        except PermissionError:
            # On BSD/macOS, killpg(2) returns EPERM rather than ESRCH when
            # every remaining member of the process group is exiting or a
            # zombie awaiting reaping. Fall back to signaling the child
            # directly only if it has not yet exited, preserving real EPERM.
            if proc.poll() is None:
                try:
                    proc.send_signal(sig)
                except ProcessLookupError:
                    return

    def close(self):
        """Stop and reap the owned process group; safe to call more than once."""
        self._stop(graceful=True)
