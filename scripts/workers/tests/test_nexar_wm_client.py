"""Real client/subprocess exchange and independent protocol fault tests.

The positive transport tests run the shipped synthetic worker. Deliberately
faulty subprocesses exercise the client boundary; they are not model evidence.
No Torch or released checkpoint is required by this module.
"""

import importlib.util
import os
from pathlib import Path
import struct
import sys
import tempfile
import textwrap
import time
import unittest
from unittest import mock


CLIENT_PATH = Path(__file__).resolve().parents[1] / "nexar_wm_client.py"
SPEC = importlib.util.spec_from_file_location("nexar_client_test_subject", CLIENT_PATH)
CLIENT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CLIENT)


def npy_bytes(values, shape, *, dtype="<f8", fortran=False, version=1):
    """Construct small NPY fixtures from its public format, without NumPy."""
    header = repr({"descr": dtype, "fortran_order": fortran, "shape": shape})
    prefix = 10 if version == 1 else 12
    header += " " * ((64 - (prefix + len(header) + 1) % 64) % 64) + "\n"
    raw = header.encode("latin1")
    return (
        b"\x93NUMPY" + bytes((version, 0))
        + struct.pack("<H" if version == 1 else "<I", len(raw)) + raw
        + struct.pack("<" + ("f" if dtype == "<f4" else "d") * len(values), *values)
    )


@unittest.skipUnless(os.name == "posix", "client process groups require POSIX")
class ClientTestCase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="frob-wm-client-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.scratch = self.root / "scratch"
        self.scratch.mkdir()
        self.source = self.root / "source.npy"
        self.source.write_bytes(npy_bytes([1.0, 2.0, 3.0, 4.0], (2, 2)))
        self.script_count = 0

    def client(self, **kwargs):
        client = CLIENT.WorkerClient(
            scratch_dir=self.scratch,
            **{"model_dir": "", "mode": "synthetic", "timeout_s": 15, **kwargs},
        )
        self.addCleanup(client.close)
        return client

    def fault_client(self, body, **kwargs):
        self.script_count += 1
        script = self.root / f"fault_{self.script_count}.py"
        prelude = """
            import json, os, pathlib, struct, subprocess, sys, time
            scratch = pathlib.Path(sys.argv[sys.argv.index('--scratch-dir') + 1])
            def receive():
                prefix = sys.stdin.buffer.read(4)
                if len(prefix) != 4:
                    raise SystemExit(0)
                size = struct.unpack('<I', prefix)[0]
                chunks = bytearray()
                while len(chunks) < size:
                    part = sys.stdin.buffer.read(size - len(chunks))
                    if not part:
                        raise SystemExit(3)
                    chunks.extend(part)
                return json.loads(chunks)
            def response(request):
                return {
                    'schema': 'frob.wm.ipc/1', 'job': request['job'],
                    'job_id': request['job_id'], 'status': 'ok', 'model_mode': 'synthetic',
                    'authorization': {'execution_authorized': False,
                                      'hardware_safety_signoff': False,
                                      'sim_to_real_certified': False}, 'outputs': [],
                    'description': {'input': {}, 'heads': [], 'taps': {'read': [], 'write': []}},
                }
            def send(value):
                raw = json.dumps(value, separators=(',', ':')).encode()
                sys.stdout.buffer.write(struct.pack('<I', len(raw)) + raw)
                sys.stdout.buffer.flush()
        """
        script.write_text(textwrap.dedent(prelude) + "\n" + textwrap.dedent(body), encoding="utf-8")
        return self.client(worker_script=script, **kwargs)

    def assert_stopped(self, client):
        self.assertIsNotNone(client.pid)
        with self.assertRaises(ProcessLookupError):
            os.kill(client.pid, 0)


class WorkerClientTests(ClientTestCase):
    @unittest.skipUnless(importlib.util.find_spec("blake3"), "optional native blake3 unavailable")
    def test_live_file_and_buffer_hashes_match_reference_across_chunk_boundaries(self):
        import blake3

        pattern = bytes(range(251)) * (2**20 // 251 + 1)
        for length in (0, 1, 63, 64, 65, 1023, 1024, 1025, 2**20 - 1, 2**20, 2**20 + 1):
            with self.subTest(length=length):
                payload = pattern[:length]
                self.source.write_bytes(payload)
                with mock.patch.dict(sys.modules, {"blake3": None}):
                    expected = CLIENT.hash_bytes(payload)
                with mock.patch.object(blake3, "blake3", wraps=blake3.blake3) as native:
                    self.assertEqual(CLIENT.hash_file(self.source), expected)
                    self.assertEqual(CLIENT.hash_bytes(payload), expected)
                    self.assertEqual(native.call_args_list, [mock.call(max_threads=1)] * 2)

    def test_live_staging_falls_back_and_observes_the_snapshot_deadline(self):
        client = self.client(mode="nexar-hf")
        synthetic = self.client().stage_file("reference.npy", self.source)
        with mock.patch.dict(sys.modules, {"blake3": None}):
            live = client.stage_file("live.npy", self.source)
            self.assertEqual(live["blake3"], synthetic["blake3"])
            self.assertEqual(CLIENT.hash_file(self.source), live["blake3"])
        # Let the first read complete, then expire the request before EOF.
        with mock.patch.object(CLIENT.time, "monotonic", side_effect=[0., 1., 90.]):
            with self.assertRaisesRegex(CLIENT.ClientError, "timed out"):
                client.stage_file("expired.npy", self.source)
        self.assertFalse((self.scratch / "expired.npy").exists())

    def test_construction_is_lazy_and_staging_copies_authenticated_snapshot(self):
        client = self.client()
        self.assertIsNone(client.pid)
        original = self.source.read_bytes()
        descriptor = client.stage_file("frames.npy", self.source)
        self.source.write_bytes(npy_bytes([9.0], (1,)))
        self.assertEqual((self.scratch / "frames.npy").read_bytes(), original)
        self.assertEqual(descriptor, {"name": "frames.npy", "blake3": CLIENT.hash_bytes(original)})
        self.assertEqual(CLIENT.hash_file(self.scratch / "frames.npy"), descriptor["blake3"])
        with self.assertRaises(CLIENT.ClientError):
            client.stage_file("frames.npy", self.source)
        with self.assertRaises(CLIENT.ClientError):
            client.stage_file("Frames.npy", self.source)
        self.assertEqual((self.scratch / "frames.npy").read_bytes(), original)

    def test_shipped_worker_repeated_inference_and_clean_shutdown(self):
        client = self.client()
        frames = client.stage_file("frames.npy", self.source)
        with client:
            pid = client.pid
            description = client.request("describe", "describe")
            self.assertTrue(description["description"]["taps"]["arbitrary_read_names"])
            self.assertEqual(description["description"]["device"], "cpu")
            results = []
            for job_id in ("first", "second"):
                result = client.request(
                    "infer", job_id, inputs=[frames], params={"seed": 42, "tap_layers": ["block_mid"]},
                )
                self.assertEqual(client.pid, pid)
                self.assertEqual(result["authorization"], CLIENT.AUTHORIZATION)
                self.assertEqual(result["device"], "cpu")
                output = result["outputs"][0]
                self.assertEqual(output["blake3"], CLIENT.hash_file(self.scratch / output["name"]))
                self.assertEqual(output["bytes"], (self.scratch / output["name"]).stat().st_size)
                results.append(result)
            self.assertEqual(results[0]["outputs"][0]["blake3"], results[1]["outputs"][0]["blake3"])
            self.assertEqual(results[0]["speed_mps"], results[1]["speed_mps"])
            self.assertEqual(client.request("shutdown", "shutdown")["status"], "ok")
            self.assertEqual(client._proc.returncode, 0)
        self.assert_stopped(client)
        client.close()

    def device_peer(self, requested, reports, *, mode="nexar-hf", badas3=False):
        # Protocol fault peer only. No CUDA or MPS hardware is needed.
        return self.fault_client(f"""
            reports = iter({reports!r})
            while True:
                request = receive()
                value = response(request)
                value['model_mode'] = {mode!r}
                if request['job'] == 'shutdown':
                    send(value)
                    break
                if request['job'] == 'describe':
                    target = value['description']
                    if {badas3!r}:
                        target.update(model_type='badas3', head_sidecars=True)
                else:
                    target = value
                    if {badas3!r}:
                        value['model_mode'] = 'badas3'
                report = next(reports)
                if report != 'omitted':
                    target['device'] = report
                send(value)
        """, mode=mode, device=requested)

    def test_device_must_match_requested_family_and_explicit_ordinal(self):
        for job, request, actual, mode in (
            ("describe", "cpu", "cuda:0", "nexar-hf"),
            ("infer", "cuda:2", "cuda:3", "nexar-hf"),
            ("infer-edit", "cuda:2", "cuda", "nexar-hf"),
            ("describe", "cuda", "cuda:0:1", "nexar-hf"),
            ("infer", "mps", "mps:-1", "nexar-hf"),
            ("infer", "cpu", None, "nexar-hf"),
            ("describe", "cpu", False, "nexar-hf"),
            ("infer", "cuda", "cuda:0", "synthetic"),
        ):
            with self.subTest(job=job, request=request, actual=actual, mode=mode):
                client = self.device_peer(request, [actual], mode=mode)
                with client:
                    with self.assertRaisesRegex(CLIENT.ClientError, "device"):
                        client.request(job, "invalid")
                    self.assert_stopped(client)

    def test_device_cannot_change_appear_or_disappear_within_a_session(self):
        for first, second, previous, changed, badas3 in (
            ("describe", "infer", "cuda:1", "cuda:2", False),
            ("describe", "infer-edit", "cuda:1", "omitted", True),
            ("describe", "describe", "cuda", "cuda:0", True),
            ("infer", "describe", "omitted", "cuda:3", False),
            ("infer-edit", "infer", "cuda:0", "cuda:1", False),
            ("infer", "infer-edit", "omitted", None, False),
        ):
            with self.subTest(first=first, second=second, changed=changed):
                client = self.device_peer("cuda", [previous, changed], badas3=badas3)
                with client:
                    client.request(first, "first")
                    with self.assertRaisesRegex(CLIENT.ClientError, "device"):
                        client.request(second, "changed")
                    self.assert_stopped(client)

    def test_matching_and_fully_legacy_device_reports_with_inference_first(self):
        for request, actual in (("cpu", "cpu"), ("cuda", "cuda:3"), ("cuda:2", "cuda:2"),
                                ("mps", "mps:0"), ("cpu", "omitted")):
            with self.subTest(request=request, actual=actual):
                client = self.device_peer(request, [actual] * 4)
                with client:
                    for i, job in enumerate(("infer", "describe", "infer-edit", "describe", "shutdown")):
                        self.assertEqual(client.request(job, f"job{i}")["status"], "ok")
                self.assert_stopped(client)

    def test_badas3_description_binds_only_inference_jobs_to_the_concrete_backend(self):
        # Protocol fixture matching the shipped BADAS3 worker. This exercises
        # supervision and identity binding without needing checkpoint weights.
        client = self.fault_client("""
            while True:
                req = receive()
                value = response(req)
                value['model_mode'] = 'nexar-hf'
                if req['job'] == 'describe':
                    value['description'].update(model_type='badas3', head_sidecars=True)
                elif req['job'] in ('infer', 'infer-edit'):
                    assert req['params']['head_sidecars'] is True
                    if req['params'].get('init') == 'invalid':
                        del value['model_mode']
                        value.update(status='invalid-request', error={
                            'code': 'FROB-REF-513', 'message': 'invalid initialization mode'})
                    else:
                        value['model_mode'] = 'badas3'
                send(value)
                if req['job'] == 'shutdown':
                    break
        """, mode="nexar-hf")
        with client:
            for handshake in ("first", "repeat"):
                result = client.request("describe", handshake)
                self.assertEqual(result["model_mode"], "nexar-hf")
                self.assertEqual(result["description"]["model_type"], "badas3")
            with self.assertRaises(CLIENT.WorkerRefusal):
                client.request("infer", "bad-init", params={"init": "invalid"})
            for job in ("infer", "infer-edit"):
                params = {"init": "pretrained"}
                self.assertEqual(client.request(job, job, params=params)["model_mode"], "badas3")
                self.assertEqual(params, {"init": "pretrained"})
            with self.assertRaisesRegex(CLIENT.ClientError, "cannot be disabled"):
                client.request("infer", "disabled", params={"head_sidecars": False})
            self.assertEqual(client.request("shutdown", "stop")["model_mode"], "nexar-hf")
        self.assert_stopped(client)

    def test_inference_backend_cannot_be_unannounced_or_change_within_a_session(self):
        cases = (
            # launcher, first describe's model_type, next job, mode, model_type
            ("nexar-hf", None, "infer", "badas3", None),
            ("nexar-hf", "", "infer-edit", "badas3", None),
            ("nexar-hf", "badas3", "infer", "nexar-hf", None),
            ("nexar-hf", "badas3", "shutdown", "badas3", None),
            ("nexar-hf", "badas3", "describe", "nexar-hf", ""),
            ("nexar-hf", "", "describe", "nexar-hf", "badas3"),
            ("synthetic", None, "describe", "synthetic", "badas3"),
        )
        for mode, announcement, job, reply_mode, new_announcement in cases:
            with self.subTest(case=(mode, announcement, job, reply_mode, new_announcement)):
                client = self.fault_client(f"""
                    if {announcement is not None!r}:
                        value = response(receive())
                        value['model_mode'] = {mode!r}
                        value['description'].update(model_type={announcement!r}, head_sidecars=True)
                        send(value)
                    value = response(receive())
                    value['model_mode'] = {reply_mode!r}
                    value['description'].update(model_type={new_announcement!r}, head_sidecars=True)
                    send(value)
                    time.sleep(20)
                """, mode=mode)
                with client:
                    if announcement is not None:
                        client.request("describe", "first")
                    with self.assertRaises(CLIENT.ClientError):
                        client.request(job, "wrong-backend")
                self.assert_stopped(client)

    def test_badas3_without_sidecars_can_be_described_and_shut_down(self):
        client = self.fault_client("""
            while True:
                req = receive()
                value = response(req)
                value['model_mode'] = 'nexar-hf'
                assert req['job'] in ('describe', 'shutdown')
                value['description']['model_type'] = 'badas3'
                send(value)
                if req['job'] == 'shutdown':
                    break
        """, mode="nexar-hf")
        with client:
            client.request("describe", "legacy-worker")
            with self.assertRaisesRegex(CLIENT.ClientError, "requires authenticated head sidecars"):
                client.request("infer", "unsupported")
            self.assertEqual(client.request("shutdown", "stop")["status"], "ok")

    def test_badas3_session_refuses_an_inline_only_head_after_negotiating_sidecars(self):
        client = self.fault_client("""
            value = response(receive())
            value['model_mode'] = 'nexar-hf'
            value['description'].update(model_type='badas3', head_sidecars=True)
            send(value)
            value = response(receive())
            value['model_mode'] = 'badas3'
            value['heads'] = {'speed_mps': {'kind': 'speed', 'shape': [1], 'values': [2.0]}}
            send(value)
            time.sleep(20)
        """, mode="nexar-hf")
        with client:
            client.request("describe", "handshake")
            with self.assertRaises(CLIENT.ClientError):
                client.request("infer", "unverified")
        self.assert_stopped(client)

    def test_requested_taps_use_the_wire_snapshot_and_allow_no_taps(self):
        client = self.client()
        frames = client.stage_file("frames.npy", self.source)
        with client:
            layers = ["outer/hidden", "block.last"]
            exchange = client._exchange

            def change_after_send(frame, deadline):
                reply = exchange(frame, deadline)
                layers.clear()
                return reply

            with mock.patch.object(client, "_exchange", change_after_send):
                result = client.request("infer", "layers", inputs=[frames], params={"tap_layers": layers})
            self.assertEqual(layers, [])
            self.assertEqual({item["name"] for item in result["outputs"]},
                             {"layers.outer_hidden.npy", "layers.block.last.npy"})
            for params in ({}, {"tap_layers": []}):
                self.assertEqual(client.request("infer", "empty", inputs=[frames], params=params)["outputs"], [])
            with self.assertRaises(CLIENT.WorkerRefusal):
                client.request("infer", "collision", inputs=[frames], params={"tap_layers": ["a/b", "a_b"]})
            self.assertEqual(client.request("shutdown", "stop")["status"], "ok")
        self.assert_stopped(client)

    def test_synthetic_tap_can_have_a_head_prefix(self):
        client = self.client()
        frames = client.stage_file("frames.npy", self.source)
        with client:
            client.request("describe", "description")
            result = client.request("infer", "act", inputs=[frames], params={"tap_layers": ["head.velocity"]})
            self.assertFalse(result.get("heads"))
            item, = result["outputs"]
            self.assertEqual(item["name"], "act.head.velocity.npy")
            payload = (self.scratch / item["name"]).read_bytes()
            self.assertEqual((item["bytes"], item["blake3"]), (len(payload), CLIENT.hash_bytes(payload)))
            client.request("shutdown", "stop")
        self.assert_stopped(client)

    def test_synthetic_predictions_cannot_publish_even_valid_head_files(self):
        payload = npy_bytes([1.5], ())
        for job in ("infer", "infer-edit"):
            for describe in (False, True):
                job_id = f"predict_{job}_{int(describe)}"
                item = {"name": f"{job_id}.head.velocity.npy", "bytes": len(payload),
                        "blake3": CLIENT.hash_bytes(payload)}
                client = self.fault_client(f"""
                    req = receive()
                    if req["job"] == "describe":
                        info = response(req)
                        info["description"]["heads"] = [dict(name="velocity", kind="speed", output_shape=[])]
                        send(info)
                        req = receive()
                    reply = response(req)
                    item = {item!r}
                    (scratch / item["name"]).write_bytes({payload!r})
                    reply["outputs"] = [item]
                    reply["heads"] = dict(velocity=dict(kind="speed", shape=[], output=item))
                    send(reply)
                    time.sleep(20)
                """)
                with self.subTest(job=job, describe=describe), client:
                    if describe:
                        client.request("describe", "description")
                    with self.assertRaisesRegex(CLIENT.ClientError, "synthetic.*head"):
                        client.request(job, job_id)
                    self.assert_stopped(client)

    def test_generic_scalar_only_option_is_rejected_before_dispatch(self):
        client = self.fault_client("""
            for job in ("describe", "shutdown"):
                req = receive()
                assert req["job"] == job
                send(response(req) | dict(model_mode="nexar-hf"))
        """, mode="nexar-hf")
        with client:
            pid = client.pid
            for control in ("describe", "shutdown"):
                for job in ("infer", "infer-edit"):
                    with self.assertRaisesRegex(CLIENT.ClientError, "sidecars cannot be disabled"):
                        client.request(job, "disabled", params={"head_sidecars": False})
                self.assertEqual(client.pid, pid)
                self.assertEqual(client.request(control, control)["status"], "ok")
        self.assert_stopped(client)

    def test_only_requested_job_taps_may_accompany_prediction_files(self):
        data = npy_bytes([3.5], ())
        digest = CLIENT.hash_bytes(data)
        layers = ["outer/hidden", "last"]
        cases = (
            (layers, ["last", "outer_hidden"], True),
            (layers, [], False), (layers, ["last"], False),
            (layers, ["other", "last"], False),
            (layers, ["outer_hidden", "last", "extra"], False),
            (layers, ["outer_hidden", "foreign.last"], False),
            (["outer/hidden", "outer_hidden"], ["outer_hidden"], False),
            (["head.speed"], [], False), ([], ["extra"], False),
        )
        for job in ("infer", "infer-edit"):
            for index, (requested, returned, valid) in enumerate(cases):
                with self.subTest(job=job, requested=requested, returned=returned):
                    client = self.fault_client(f"""
                        req = receive()
                        reply = response(req)
                        reply['model_mode'] = 'nexar-hf'
                        data = {data!r}
                        for leaf in ['head.speed', *{returned!r}]:
                            prefix = req['job_id']
                            if leaf.startswith('foreign.'):
                                prefix += '_foreign'
                                leaf = leaf.split('.')[1]
                            name = prefix + '.' + leaf + '.npy'
                            (scratch / name).write_bytes(data)
                            reply['outputs'].append(dict(name=name, bytes=len(data), blake3={digest!r}))
                        reply['heads'] = dict(speed=dict(kind='speed', shape=[], output=reply['outputs'][0]))
                        send(reply)
                        send(response(receive()) | dict(model_mode='nexar-hf'))
                    """, mode="nexar-hf")
                    with client:
                        job_id = f"tap_{job}_{index}"
                        params = {"tap_layers": requested}
                        if valid:
                            result = client.request(job, job_id, params=params)
                            self.assertEqual(len(result["outputs"]), 3)
                            self.assertEqual(client.request("shutdown", "stop")["status"], "ok")
                        else:
                            with self.assertRaisesRegex(CLIENT.ClientError, "tap"):
                                client.request(job, job_id, params=params)
                            self.assert_stopped(client)
                    self.assert_stopped(client)

    def test_inference_files_belong_to_the_job_and_declared_head(self):
        # Authenticate the actual bytes in every case. The two predictions
        # have identical shapes, so file size and shape cannot detect a swap.
        speed = npy_bytes([17.], (1,))
        risk = npy_bytes([.25], (1,))
        files = [(speed, CLIENT.hash_bytes(speed)), (risk, CLIENT.hash_bytes(risk))]
        for index, fault in enumerate(("clean", "swap", "omit", "none", "extra", "kind", "shape", "foreign")):
            for backend in ("badas3", "nexar-hf"):
                with self.subTest(fault=fault, backend=backend):
                    client = self.fault_client(f"""
                        backend, fault = {backend!r}, {fault!r}
                        info = response(receive())
                        info['model_mode'] = 'nexar-hf'
                        declared = [
                            dict(name='speed_mps', kind='speed', output_shape=[1]),
                            dict(name='risk_prob', kind='collision-risk', output_shape=[1]),
                        ]
                        if fault == 'shape':
                            declared[0]['output_shape'] = [1, 1]
                        if backend == 'badas3':
                            info['description'].update(model_type='badas3', head_sidecars=True)
                        info['description']['heads'] = declared
                        send(info)
                        req = receive()
                        reply = response(req)
                        reply['model_mode'] = backend
                        heads = reply['heads'] = {{}}
                        files = {files!r}
                        if fault == 'extra':
                            declared.append(dict(name='extra', kind='other', output_shape=[1]))
                            files.append(files[0])
                        for head, (data, digest) in zip(declared, files):
                            name = head['name']
                            prefix = req['job_id'] + ('_other' if fault == 'foreign' else '')
                            path = prefix + '.head.' + name + '.npy'
                            (scratch / path).write_bytes(data)
                            item = dict(name=path, bytes=len(data), blake3=digest)
                            reply['outputs'].append(item)
                            heads[name] = dict(kind=head['kind'], shape=[1], output=item)
                        if fault == 'swap':
                            a, b = heads.values()
                            a['output'], b['output'] = b['output'], a['output']
                        elif fault == 'omit':
                            heads.pop('speed_mps')
                        elif fault == 'none':
                            reply.pop('heads')
                        elif fault == 'kind':
                            heads['risk_prob']['kind'] = 'speed'
                        send(reply)
                        send(response(receive()) | dict(model_mode='nexar-hf'))
                    """, mode="nexar-hf")
                    with client:
                        info = client.request("describe", "describe")
                        # A caller owns its reply, not the session's contract.
                        info["description"]["heads"][0]["output_shape"][0] = 77
                        job = "infer" if backend == "badas3" else "infer-edit"
                        job_id = f"test_{backend}_{index}"
                        if fault == "clean":
                            result = client.request(job, job_id)
                            self.assertEqual(result["heads"]["speed_mps"]["output"]["blake3"], files[0][1])
                            self.assertEqual(client.request("shutdown", "stop")["status"], "ok")
                        else:
                            with self.assertRaises(CLIENT.ClientError):
                                client.request(job, job_id)
                            self.assert_stopped(client)
                    self.assert_stopped(client)

    def test_description_cannot_change_or_misdeclare_head_contracts(self):
        head = {"name": "speed", "kind": "speed", "output_shape": [1]}
        for heads in ([], [head, head], [head, {**head, "name": "SPEED"}],
                      [{**head, "output_shape": [True]}], [{**head, "output_shape": [2]}],
                      [{**head, "kind": "collision-risk"}], [{**head, "name": "other"}]):
            with self.subTest(heads=heads):
                client = self.fault_client(f"""
                    for heads in ([{head!r}], {heads!r}):
                        info = response(receive())
                        info['model_mode'] = 'nexar-hf'
                        info['description']['heads'] = heads
                        send(info)
                """, mode="nexar-hf")
                with client:
                    client.request("describe", "initial")
                    with self.assertRaises(CLIENT.ClientError):
                        client.request("describe", "repeat")
                self.assert_stopped(client)

    def test_first_description_validates_files_and_allows_legacy_scalar_replies(self):
        speed = {"name": "speed", "kind": "speed", "output_shape": [1]}
        for heads in ([speed, speed], [speed, {**speed, "name": "SPEED"}], [None],
                      [{**speed, "output_shape": [True]}], [{**speed, "kind": "unknown"}],
                      [{**speed, "output_shape": [CLIENT.MAX_ARRAY_BYTES // 8 + 1]}]):
            with self.subTest(heads=heads):
                client = self.fault_client(f"""
                    info = response(receive())
                    info['model_mode'] = 'nexar-hf'
                    info['description']['heads'] = {heads!r}
                    send(info)
                """, mode="nexar-hf")
                with client, self.assertRaises(CLIENT.ClientError):
                    client.request("describe", "initial")
                self.assert_stopped(client)

        client = self.fault_client("""
            for _ in range(3):
                req = receive()
                reply = response(req)
                reply['model_mode'] = 'nexar-hf'
                if req['job'] == 'infer':
                    reply.update(speed_mps=3.5, collision_risk=0.25)
                send(reply)
        """, mode="nexar-hf")
        with client:
            self.assertEqual(client.request("describe", "initial")["description"]["heads"], [])
            self.assertEqual(client.request("infer", "scalar")["speed_mps"], 3.5)
            self.assertEqual(client.request("shutdown", "stop")["status"], "ok")
        self.assert_stopped(client)

    def test_normal_refusals_leave_the_same_worker_usable(self):
        client = self.client()
        frames = client.stage_file("frames.npy", self.source)
        with client:
            pid = client.pid
            with self.assertRaises(CLIENT.WorkerRefusal) as caught:
                client.request(
                    "infer", "bad-digest", inputs=[{"name": frames["name"], "blake3": "0" * 64}],
                )
            self.assertEqual(caught.exception.status, "input-digest-mismatch")
            self.assertEqual(caught.exception.job_id, "bad-digest")
            self.assertEqual(caught.exception.response["outputs"], [])
            with self.assertRaises(CLIENT.WorkerRefusal):
                client.request(
                    "infer", "quota", inputs=[frames], params={"tap_layers": ["tap"]}, output_quota_bytes=1,
                )
            result = client.request("infer", "recovered", inputs=[frames], params={"tap_layers": ["tap"]})
            self.assertEqual(result["status"], "ok")
            self.assertEqual(client.pid, pid)

    def test_context_exception_closes_and_reaps_worker(self):
        client = self.client()
        with self.assertRaisesRegex(RuntimeError, "experiment failed"):
            with client:
                client.request("describe", "describe")
                raise RuntimeError("experiment failed")
        self.assert_stopped(client)

    def test_local_request_bounds_do_not_poison_a_running_worker(self):
        client = self.client()
        with client:
            invalid = [
                {"job": "shell", "job_id": "x"},
                {"job": "describe", "job_id": "../escape"},
                {"job": "describe", "job_id": "x", "output_quota_bytes": True},
                {"job": "describe", "job_id": "x", "output_quota_bytes": CLIENT.MAX_OUTPUT_QUOTA_BYTES + 1},
                {"job": "describe", "job_id": "x", "params": {"number": float("nan")}},
                {"job": "describe", "job_id": "x", "params": {"padding": "x" * CLIENT.MAX_FRAME_BYTES}},
            ]
            for request in invalid:
                with self.subTest(request=list(request)), self.assertRaises(CLIENT.ClientError):
                    client.request(**request)
            self.assertEqual(client.request("describe", "good")["status"], "ok")

    def test_file_staging_refuses_escape_symlink_nonfinite_and_bad_npy(self):
        client = self.client()
        for name in ("../x", "/absolute.npy", "a/b.npy", "a\\b.npy", "..", "."):
            with self.subTest(name=name), self.assertRaises(CLIENT.ClientError):
                client.stage_file(name, self.source)
        link = self.root / "link.npy"
        link.symlink_to(self.source)
        with self.assertRaises(CLIENT.ClientError):
            client.stage_file("link.npy", link)
        samples = [
            b"not a numpy file", npy_bytes([float("inf")], (1,)),
            npy_bytes([float("nan")], (1,)), npy_bytes([1.0], (2**31,)),
            npy_bytes([1.0], (True,)), npy_bytes([1.0], (1,) * 7),
            npy_bytes([1.0], (1,)) + b"extra", npy_bytes([1.0], (1,))[:-1],
        ]
        for index, payload in enumerate(samples):
            self.source.write_bytes(payload)
            with self.subTest(index=index), self.assertRaises(CLIENT.ClientError):
                client.stage_file(f"bad_{index}.npy", self.source)
        self.assertEqual(list(self.scratch.iterdir()), [])

    def test_envelope_identity_authorization_and_json_faults_stop_process(self):
        changes = [
            "value['schema'] = 'other/1'", "value['job'] = 'infer'", "value['job_id'] = 'wrong'",
            "value['status'] = False", "value['model_mode'] = 'nexar-hf'",
            "value['authorization']['execution_authorized'] = True",
            "value['authorization']['execution_authorized'] = 0",
            "del value['authorization']['sim_to_real_certified']",
            "value['outputs'] = {}", "value['description'] = []",
        ]
        for change in changes:
            with self.subTest(change=change):
                client = self.fault_client(f"request = receive()\nvalue = response(request)\n{change}\nsend(value)\ntime.sleep(20)\n")
                with client, self.assertRaises(CLIENT.ClientError):
                    client.request("describe", "describe")
                self.assert_stopped(client)
        for raw in (b'{"schema":"one","schema":"two"}', b'{"x":NaN}', b'{"x":1e999}', b'\xff'):
            with self.subTest(raw=raw):
                client = self.fault_client(f"receive()\nraw = {raw!r}\nsys.stdout.buffer.write(struct.pack('<I', len(raw)) + raw)\nsys.stdout.buffer.flush()\ntime.sleep(20)\n")
                with client, self.assertRaises(CLIENT.ClientError):
                    client.request("describe", "describe")
                self.assert_stopped(client)

    def test_invalid_frames_truncated_prefix_and_payload_stop_process(self):
        frames = [
            b"\x05", struct.pack("<I", 0), struct.pack("<I", CLIENT.MAX_FRAME_BYTES + 1),
            struct.pack("<I", 100) + b"{}",
        ]
        for raw in frames:
            with self.subTest(raw=raw):
                client = self.fault_client(f"receive()\nsys.stdout.buffer.write({raw!r})\nsys.stdout.buffer.flush()\n")
                with client, self.assertRaises(CLIENT.ClientError):
                    client.request("describe", "describe")
                self.assert_stopped(client)

    def test_stderr_is_drained_and_bounded_during_protocol_work(self):
        client = self.fault_client("""
            while True:
                request = receive()
                sys.stderr.buffer.write(b'x' * (1024 * 1024))
                sys.stderr.buffer.flush()
                send(response(request))
                if request['job'] == 'shutdown':
                    break
        """)
        with client:
            self.assertEqual(client.request("describe", "loud")["status"], "ok")
            self.assertEqual(len(client._stderr), CLIENT.MAX_STDERR_BYTES)
            client.request("shutdown", "stop")
        self.assert_stopped(client)

    def test_read_and_write_deadlines_stop_stalled_workers(self):
        for read_request in (True, False):
            with self.subTest(read_request=read_request):
                client = self.fault_client(
                    ("receive()\n" if read_request else "") + "time.sleep(20)\n", timeout_s=0.3,
                )
                with client:
                    start = time.monotonic()
                    with self.assertRaisesRegex(CLIENT.ClientError, "timed out"):
                        client.request("describe", "timeout", params={"padding": "x" * 800000})
                    self.assertLess(time.monotonic() - start, 4)
                self.assert_stopped(client)

    def test_timeout_stops_the_worker_process_group(self):
        client = self.fault_client("""
            receive()
            child = subprocess.Popen([sys.executable, '-c',
                'import signal,time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(30)'])
            (scratch / 'descendant.pid').write_text(str(child.pid))
            time.sleep(30)
        """, timeout_s=1.0)
        with client, self.assertRaisesRegex(CLIENT.ClientError, "timed out"):
            client.request("describe", "timeout")
        self.assert_stopped(client)
        descendant = int((self.scratch / "descendant.pid").read_text())
        proc_stat = Path(f"/proc/{descendant}/stat")
        deadline = time.monotonic() + 2.0
        while True:
            try:
                state = proc_stat.read_text().split(") ", 1)[1][0]
            except FileNotFoundError:
                try:
                    os.kill(descendant, 0)
                except ProcessLookupError:
                    break
            else:
                # Signal delivery is asynchronous. A killed orphan may then
                # await init reaping as a zombie, which cannot execute.
                if state == "Z":
                    break
            if time.monotonic() >= deadline:
                self.fail("worker descendant remained alive after process-group teardown")
            time.sleep(0.01)

    def test_exited_worker_with_sigterm_ignoring_descendant_is_reaped_cleanly(self):
        client = self.fault_client("""
            receive()
            pid_file = scratch / 'descendant.pid'
            tmp_file = scratch / 'descendant.pid.tmp'
            child_code = (
                'import os, pathlib, signal, sys, time; '
                'signal.signal(signal.SIGTERM, signal.SIG_IGN); '
                'tmp, dst = sys.argv[1], sys.argv[2]; '
                'pathlib.Path(tmp).write_text(str(os.getpid()), encoding="utf-8"); '
                'os.replace(tmp, dst); '
                'time.sleep(30)'
            )
            subprocess.Popen(
                [sys.executable, '-c', child_code, str(tmp_file), str(pid_file)],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            deadline = time.monotonic() + 5.0
            while not pid_file.exists():
                if time.monotonic() >= deadline:
                    raise RuntimeError('descendant did not arm SIG_IGN in time')
                time.sleep(0.005)
            sys.stdout.buffer.write(b'\\x05')
            sys.stdout.buffer.flush()
        """)
        with client, self.assertRaises(CLIENT.ClientError):
            client.request("describe", "exited-with-descendant")
        self.assert_stopped(client)
        descendant = int((self.scratch / "descendant.pid").read_text())
        proc_stat = Path(f"/proc/{descendant}/stat")
        deadline = time.monotonic() + 2.0
        while True:
            try:
                state = proc_stat.read_text().split(") ", 1)[1][0]
            except FileNotFoundError:
                try:
                    os.kill(descendant, 0)
                except ProcessLookupError:
                    break
            else:
                if state == "Z":
                    break
            if time.monotonic() >= deadline:
                self.fail("worker descendant survived after parent exited and client tore down group")
            time.sleep(0.01)

    def test_inventory_preflight_rejects_unsafe_duplicate_and_excessive_outputs(self):
        good = {"name": "out.npy", "bytes": 128, "blake3": "0" * 64}
        cases = [
            ([{**good, "name": "../escape.npy"}], 1024, "scratch-relative"),
            ([good, {**good, "name": "OUT.npy"}], 1024, "collide"),
            ([{**good, "bytes": True}], 1024, "byte length"),
            ([{**good, "bytes": CLIENT.MAX_ARRAY_BYTES + 1}], CLIENT.MAX_OUTPUT_QUOTA_BYTES, "file bounds"),
            ([good, {**good, "name": "other.npy"}], 200, "shared quota"),
        ]
        for inventory, quota, message in cases:
            with self.subTest(message=message):
                client = self.fault_client(f"request = receive()\nvalue = response(request)\nvalue['outputs'] = {inventory!r}\nsend(value)\ntime.sleep(20)\n")
                with client, self.assertRaisesRegex(CLIENT.ClientError, message):
                    client.request("infer", "infer", output_quota_bytes=quota)
                self.assert_stopped(client)
        self.assertEqual(list(self.scratch.iterdir()), [])

    def test_output_hash_size_npy_and_head_consistency_are_verified(self):
        valid = npy_bytes([1.0, 2.0], (2,))
        cases = [
            (valid, "0" * 64, len(valid), None, "BLAKE3 digest"),
            (valid, CLIENT.hash_bytes(valid), len(valid) + 1, None, "byte length"),
            (b"not NPY", CLIENT.hash_bytes(b"not NPY"), 7, None, "bounded NPY"),
            (valid, CLIENT.hash_bytes(valid), len(valid), [1, 2], "head shape"),
        ]
        for index, (payload, digest, size, shape, diagnostic) in enumerate(cases):
            layer = f"result_{index}"
            name = f"infer.{layer}.npy" if shape is None else "infer.head.trajectory.npy"
            descriptor = {"name": name, "bytes": size, "blake3": digest}
            body = f"""
                request = receive()
                (scratch / {name!r}).write_bytes({payload!r})
                value = response(request)
                value['model_mode'] = 'nexar-hf'
                value['outputs'] = [{descriptor!r}]
            """
            if shape is not None:
                body = textwrap.dedent(body) + f"value['heads'] = {{'trajectory': {{'kind': 'trajectories', 'shape': {shape!r}, 'output': {descriptor!r}}}}}\n"
            body = textwrap.dedent(body) + "send(value)\ntime.sleep(20)\n"
            client = self.fault_client(body, mode="nexar-hf")
            with self.subTest(index=index), client, self.assertRaisesRegex(CLIENT.ClientError, diagnostic):
                client.request("infer", "infer", params={"tap_layers": [layer] if shape is None else []})
            self.assert_stopped(client)

    def test_head_must_reference_one_identical_inventory_descriptor(self):
        descriptor = {"name": "missing.npy", "bytes": 128, "blake3": "0" * 64}
        client = self.fault_client(f"""
            request = receive()
            value = response(request)
            value['heads'] = {{'speed': {{'kind': 'speed', 'shape': [], 'output': {descriptor!r}}}}}
            send(value)
            time.sleep(20)
        """)
        with client, self.assertRaisesRegex(CLIENT.ClientError, "unique inventory"):
            client.request("infer", "infer")
        self.assert_stopped(client)

    def test_shutdown_response_followed_by_nonzero_exit_is_not_success(self):
        client = self.fault_client("request = receive()\nsend(response(request))\nraise SystemExit(7)\n")
        with client, self.assertRaisesRegex(CLIENT.ClientError, "unsuccessfully"):
            client.request("shutdown", "stop")
        self.assert_stopped(client)

    def test_shutdown_ack_with_trailing_bytes_is_not_success(self):
        client = self.fault_client("""
            request = receive()
            send(response(request))
            sys.stdout.buffer.write(b'unframed junk')
            sys.stdout.buffer.flush()
        """)
        with client, self.assertRaises(CLIENT.ClientError):
            client.request("shutdown", "stop")
        self.assert_stopped(client)

    def test_shutdown_rejects_files_created_after_ack_before_exit(self):
        client = self.fault_client("""
            request = receive()
            send(response(request))
            while not (scratch.parent / 'shutdown-waiting').exists():
                time.sleep(0.005)
            (scratch / 'late.npy').write_bytes(b'unlisted output')
        """)
        await_exit = client._await_exit

        def signal_then_wait(deadline):
            # Synchronize the fault after response validation without relying
            # on the relative scheduling speed of the two real processes.
            (self.root / "shutdown-waiting").write_text("ready")
            return await_exit(deadline)

        client._await_exit = signal_then_wait
        with client, self.assertRaisesRegex(CLIENT.ClientError, "output inventory"):
            client.request("shutdown", "stop")
        self.assert_stopped(client)

    def test_unlisted_output_and_overwritten_input_stop_the_worker(self):
        for modify_input in (False, True):
            with self.subTest(modify_input=modify_input):
                client = self.fault_client(f"""
                    request = receive()
                    (scratch / {'frames.npy' if modify_input else 'unlisted.npy'!r}).write_bytes(b'corrupt')
                    send(response(request))
                    time.sleep(20)
                """)
                if modify_input:
                    client.stage_file("frames.npy", self.source)
                with client, self.assertRaises(CLIENT.ClientError):
                    client.request("infer", "infer")
                self.assert_stopped(client)


@unittest.skipUnless(importlib.util.find_spec("numpy"), "NumPy is required for array API tests")
class WorkerClientArrayTests(ClientTestCase):
    @unittest.skipUnless(importlib.util.find_spec("blake3"), "optional native blake3 unavailable")
    def test_live_snapshots_and_staging_authenticate_the_same_npy_as_synthetic(self):
        import blake3
        import numpy as np

        values = np.arange(2**18 + 3, dtype="<f4")
        np.save(self.source, values, allow_pickle=False)
        with mock.patch.object(blake3, "blake3", side_effect=AssertionError("synthetic must use the oracle")):
            expected = self.client().stage_file("reference.npy", self.source)["blake3"]
        client = self.client(mode="nexar-hf")
        with mock.patch.object(blake3, "blake3", wraps=blake3.blake3) as native:
            staged = client.stage_file("frames.npy", self.source)
            generated = client.stage_array("array.npy", values)
            self.assertEqual(staged["blake3"], expected)
            self.assertEqual(generated["blake3"], expected)
            snapshot = client.read_array(staged)
            self.assertFalse(snapshot.flags.writeable)
            with (self.scratch / "frames.npy").open("r+b") as handle:
                handle.seek(-4, os.SEEK_END)
                handle.write(struct.pack("<f", -1.))
            np.testing.assert_array_equal(snapshot, values)
            with self.assertRaisesRegex(CLIENT.ClientError, "BLAKE3 digest"):
                client._verified(staged)
            with self.assertRaisesRegex(CLIENT.ClientError, "authenticated numeric decoding"):
                client.read_array(staged)
            self.assertEqual(native.call_args_list, [mock.call(max_threads=1)] * 5)

    def test_array_api_preserves_shape_dtype_layout_and_authenticated_snapshot(self):
        import numpy as np

        client = self.client()
        for index, array in enumerate((
            np.array(7.0, dtype=np.float64), np.array([[1, 2], [3, 4]], dtype=np.float32, order="F"),
            np.empty((0, 2), dtype=np.float64),
        )):
            descriptor = client.stage_array(f"array_{index}.npy", array)
            read = client.read_array(descriptor)
            self.assertEqual(read.shape, array.shape)
            self.assertEqual(read.dtype, array.dtype)
            np.testing.assert_array_equal(read, array)
            self.assertFalse(read.flags.writeable)
        descriptor = client.stage_file("frames.npy", self.source)
        snapshot = client.read_array(descriptor)
        (self.scratch / "frames.npy").write_bytes(npy_bytes([9.0] * 4, (2, 2)))
        np.testing.assert_array_equal(snapshot, [[1, 2], [3, 4]])
        with self.assertRaises(CLIENT.ClientError):
            client.read_array(descriptor)

    def test_array_api_rejects_nonfinite_integer_object_and_excessive_rank(self):
        import numpy as np

        client = self.client()
        arrays = (
            np.array([float("inf")]), np.array([float("nan")]), np.array([1], dtype=np.int64),
            np.array([object()], dtype=object), np.zeros((1,) * 7),
        )
        for index, array in enumerate(arrays):
            with self.subTest(index=index), self.assertRaises(CLIENT.ClientError):
                client.stage_array(f"bad_{index}.npy", array)
        self.assertEqual(list(self.scratch.iterdir()), [])

    def test_npy_v2_fortran_values_are_read_from_verified_bytes(self):
        import numpy as np

        self.source.write_bytes(npy_bytes([1, 3, 2, 4], (2, 2), dtype="<f4", fortran=True, version=2))
        client = self.client()
        descriptor = client.stage_file("fortran.npy", self.source)
        result = client.read_array(descriptor)
        self.assertEqual(result.dtype, np.dtype("<f4"))
        np.testing.assert_array_equal(result, [[1, 2], [3, 4]])


if __name__ == "__main__":
    unittest.main()
