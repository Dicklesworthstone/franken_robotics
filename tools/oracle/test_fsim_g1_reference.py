"""Synthetic protocol tests. These bytes do not establish dynamics or parity."""

import io
import json
import math
import os
import struct
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

from tools.oracle import fsim_g1_reference as ref


def synthetic_projection():
    """Offline protocol example shared with the shell self-test."""
    fixture = tomllib.loads((ref.FIXTURES / "g1_fd_digest.toml").read_text())
    revisions, payload = ref.inputs(fixture["pin"])
    controls = ref.schedule()
    header = ref.projection(fixture["pin"], payload["layout"], ref.BD038_SEED, controls)
    header["asupersync_pin"] = revisions["asupersync"]
    frames = b"".join(
        struct.pack("<QQQ", i, i * 250, 250) + bytes(71 * 250 * 8) for i in range(8)
    )
    return payload, controls, header, frames


class ProjectionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.payload, cls.controls, cls.header, cls.frames = synthetic_projection()
        cls.scratch = Path(
            tempfile.mkdtemp(prefix="g1-protocol-", dir=ref.scratch_base())
        )
        cls.prefix = ref.canonical(cls.header)
        cls.width = 71 * 250 * 8 + 24
        cls.trace = cls.prefix + cls.frames

    def compare(self, other):
        return ref.compare(io.BytesIO(self.trace), io.BytesIO(other), self.header)

    def at(self, tick, col):
        index, row = divmod(tick, 250)
        return len(self.prefix) + index * self.width + 24 + (col * 250 + row) * 8

    def test_splitmix_controls(self):
        # SplitMix64 seed 0 starts e220a8397b1dcdaf, 6e789e6aa1b965f4.
        self.assertEqual(len(self.controls), 2000 * 29 * 8)
        self.assertEqual(
            struct.unpack_from("<dd", ref.schedule(0)),
            ((0xE220 - 32768) / 2**28, (0x6E78 - 32768) / 2**28),
        )
        self.assertNotEqual(self.controls, ref.schedule(1))
        for seed in (-1, True, 2**64):
            with self.assertRaises(ValueError):
                ref.schedule(seed)

    def test_shared_bd038_input(self):
        # Cross-checked via an independent BigInt implementation of SplitMix64.
        self.assertEqual(ref.BD038_SEED, 38)
        self.assertEqual(
            ref.sha(self.controls),
            "4103524a2de87c701ce34ea3339ce6303c59e0dae8fb20c76d49499529bcb5c7",
        )

    def test_rejected_wrist_schedule_differs_only_in_scale(self):
        # The former scale reached the right wrist yaw limit at tick 301.
        # Reverse the exact power-of-two change across all 58,000 torques.
        old = b"".join(
            struct.pack("<d", torque * 256)
            for (torque,) in struct.iter_unpack("<d", self.controls)
        )
        self.assertEqual(
            ref.sha(old),
            "3a236919a3f1c30d8d95c8ba010dfd812d55e3f15a8025c6d7f9d4cb73c0c3ad",
        )
        stale = {**self.header, "control_sha256": ref.sha(old)}
        with self.assertRaisesRegex(
            ValueError, "right: input mismatch at control_sha256"
        ):
            self.compare(ref.canonical(stale))

    def test_equal_all_windows(self):
        self.assertEqual(
            self.compare(self.trace),
            {"status": "equal", "ticks": 2000, "window_rows": [250] * 8},
        )
        self.assertEqual(
            self.header["unavailable"], ["events", "energy_ledger", "worker_digest"]
        )

    def test_boundaries_and_signed_zero(self):
        for tick in (0, 249, 250, 1750, 1999):
            with self.subTest(tick=tick):
                other = bytearray(self.trace)
                struct.pack_into("<d", other, self.at(tick, 70), -0.0)
                self.assertEqual(
                    self.compare(other),
                    {
                        "status": "different",
                        "window": tick // 250,
                        "tick": tick,
                        "field": self.header["columns"][70],
                        "left_bits": "0000000000000000",
                        "right_bits": "8000000000000000",
                    },
                )

    def test_time_precedes_column_and_reads_only_first_different_window(self):
        other = bytearray(self.trace[: len(self.prefix) + self.width])
        for tick, col in ((9, 0), (8, 70), (8, 36)):
            struct.pack_into(">d", other, self.at(tick, col), 1.0)
        diff = self.compare(other)
        self.assertEqual(
            (diff["tick"], diff["field"], diff["right_bits"]),
            (8, "v.base_wx_body", "000000000000f03f"),
        )

    def test_rejects_short_extra_shuffled_duplicate_and_wrong_count(self):
        first = len(self.prefix)
        second = first + self.width
        for other in (
            self.trace[:-1],
            self.trace + b"\0",
            self.trace[:second] + self.frames,
            self.prefix + self.trace[second:],
            self.trace[: first + 16]
            + struct.pack("<Q", 249)
            + self.trace[first + 24 :],
        ):
            with self.assertRaises(ValueError):
                self.compare(other)

    def test_rejects_nonfinite(self):
        for value in (math.inf, -math.inf, math.nan):
            other = bytearray(self.trace)
            struct.pack_into("<d", other, self.at(250, 0), value)
            with self.assertRaisesRegex(ValueError, "nonfinite q.base_x at tick 250"):
                self.compare(other)

    def test_inputs_checked_before_states(self):
        tampered = bytearray(self.controls)
        tampered[-1] ^= 1
        for field, value in (
            ("control_sha256", ref.sha(tampered)),
            ("seed", 1),
            ("seed", False),
            ("model", "other"),
            ("pin", "0" * 40),
            ("encoding", "f64-be-column-major"),
            ("columns", self.header["columns"][:-1]),
            ("dt", [1, 480]),
            ("unavailable", []),
        ):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, field):
                self.compare(ref.canonical({**self.header, field: value}))

    def test_refuses_wrong_pin_without_capture(self):
        with self.assertRaisesRegex(ValueError, "pin mismatch"):
            ref.inputs("0" * 40)

    def test_archive_must_identify_the_requested_commit(self):
        pin = self.header["pin"]
        stream = io.BytesIO()
        with tarfile.open(
            mode="w",
            fileobj=stream,
            format=tarfile.PAX_FORMAT,
            pax_headers={"comment": pin},
        ) as archive:
            archive.addfile(tarfile.TarInfo("Cargo.lock"))
        data = stream.getvalue()
        ref.verify_archive(data, pin)
        with self.assertRaisesRegex(ValueError, "pinned commit"):
            ref.verify_archive(data, "0" * 40)
        with self.assertRaisesRegex(ValueError, "pinned commit"):
            ref.verify_archive(data[1024:], pin)

    def test_fixture_hash_binds_column_labels_before_capture(self):
        raw = (ref.FIXTURES / "g1_fd_digest.toml").read_bytes()
        self.assertEqual(ref.read_fixture(raw)["payload"], self.payload)
        # Neither probe digest covers the text used to name a disagreement.
        mislabeled = raw.replace(b"0:base_x:", b"0:base_z:", 1)
        self.assertNotEqual(mislabeled, raw)
        with self.assertRaisesRegex(ValueError, "fixture hash mismatch"):
            ref.read_fixture(mislabeled)

    def test_refuses_missing_worker_and_wrong_platform(self):
        channel = self.payload["toolchain"]
        mac = {
            "id": "mac",
            "capabilities": {"rustup_toolchains": [channel + "-aarch64-apple-darwin"]},
        }
        linux = {
            "id": "linux",
            "capabilities": {
                "rustup_toolchains": [channel + "-x86_64-unknown-linux-gnu"]
            },
        }
        for workers in ([], [mac], [{"id": "unknown", "capabilities": None}]):
            with self.assertRaisesRegex(RuntimeError, "no RCH worker"):
                ref.eligible_workers(channel, workers)
        self.assertEqual(ref.eligible_workers(channel, [mac, linux]), "linux")

    def test_requested_workers_must_also_have_the_pinned_toolchain(self):
        channel = self.payload["toolchain"]
        workers = [
            {
                "id": name,
                "capabilities": {
                    "rustup_toolchains": [channel + "-x86_64-unknown-linux-gnu"]
                },
            }
            for name in ("busy", "free")
        ]
        self.assertEqual(ref.eligible_workers(channel, workers, "missing,free"), "free")
        with self.assertRaisesRegex(RuntimeError, "no RCH worker"):
            ref.eligible_workers(channel, workers, "missing")

    def test_timeout_cancels_only_the_live_rch_child(self):
        root = self.scratch
        wrapper = "rchw-49b15197-d38c-4e80-919d-1ad275cf4626"

        def job(pid, name, live=True):
            return {
                "owner_presence": "live" if live else "absent",
                "wrapper_alive": live,
                "lease": {
                    "wrapper_pid": pid,
                    "identity": {"local_wrapper_id": name, "remote_build_id": 123},
                    "recovery": {"project_root": str(root)},
                },
            }

        # A PID can recur in retained records, and peer jobs can use this worker.
        own = job(17, wrapper)
        peers = [job(17, "stale", False), job(18, "other")]
        listing = {"jobs": [*peers, own]}
        self.assertEqual(
            ref.cancellation_command(listing, 17, root),
            ["rch", "jobs", "cancel", wrapper],
        )
        self.assertIsNone(ref.cancellation_command(listing, 18, root.parent))
        self.assertIsNone(ref.cancellation_command({"jobs": peers}, 17, root))
        listing["jobs"].append(job(17, "ambiguous"))
        self.assertIsNone(ref.cancellation_command(listing, 17, root))

    def test_timeout_reads_the_job_listing_rch_prints(self):
        # `rch jobs --json` wraps the listing in an envelope. Reading it without
        # the envelope raised KeyError, and the remote job outlived the timeout.
        wrapper = "rchw-7eba4c47-5317-4800-bc92-3ec50b9d34c1"
        lease = {
            "wrapper_pid": 23,
            "identity": {"local_wrapper_id": wrapper, "remote_build_id": 123},
            "recovery": {"project_root": str(self.scratch)},
        }
        entry = {"wrapper_alive": True, "owner_presence": "live", "lease": lease}
        printed = {
            "api_version": "1.0",
            "command": "jobs",
            "success": True,
            "data": {"complete": True, "jobs": [entry]},
        }
        proc = mock.Mock(pid=23)
        proc.poll.return_value = None
        with (
            mock.patch.object(
                ref.subprocess,
                "check_output",
                return_value=json.dumps(printed).encode(),
            ),
            mock.patch.object(ref.subprocess, "run") as run,
        ):
            ref.cancel_own_job(self.scratch, proc)
        self.assertEqual(
            run.call_args_list[0].args[0], ["rch", "jobs", "cancel", wrapper]
        )

    def test_timeout_kills_stubborn_child_and_still_runs_rch_jobs_recover(self):
        # If the local rch child ignores SIGTERM, cancel_own_job must escalate to
        # SIGKILL and still run `rch jobs recover <wrapper>` so the remote lease cannot leak.
        wrapper = "rchw-99999999-5317-4800-bc92-3ec50b9d34c1"
        lease = {
            "wrapper_pid": 29,
            "identity": {"local_wrapper_id": wrapper, "remote_build_id": 456},
            "recovery": {"project_root": str(self.scratch)},
        }
        entry = {"wrapper_alive": True, "owner_presence": "live", "lease": lease}
        printed = {
            "api_version": "1.0",
            "command": "jobs",
            "success": True,
            "data": {"complete": True, "jobs": [entry]},
        }
        proc = mock.Mock(pid=29)
        proc.poll.return_value = None
        proc.wait.side_effect = [
            ref.subprocess.TimeoutExpired(["rch"], 10),
            ref.subprocess.TimeoutExpired(["rch"], 5),
            -9,
        ]
        with (
            mock.patch.object(
                ref.subprocess,
                "check_output",
                return_value=json.dumps(printed).encode(),
            ),
            mock.patch.object(ref.subprocess, "run") as run,
        ):
            ref.cancel_own_job(self.scratch, proc)
        proc.terminate.assert_called_once()
        proc.kill.assert_called_once()
        self.assertEqual(
            [c.args[0] for c in run.call_args_list],
            [
                ["rch", "jobs", "cancel", wrapper],
                ["rch", "jobs", "recover", wrapper, "--timeout-secs", "25"],
            ],
        )

    def test_timeout_can_cancel_before_worker_admission(self):
        # A queued wrapper has neither a build ID nor a recovery journal.
        wrapper = "rchw-a5dba755-3320-4fee-a16c-f1696039d4a8"
        entry = {
            "wrapper_alive": True,
            "owner_presence": "live",
            "lease": {
                "wrapper_pid": 19,
                "identity": {"local_wrapper_id": wrapper, "remote_build_id": None},
                "recovery": None,
            },
        }
        listing = {"jobs": [entry]}
        self.assertEqual(
            ref.cancellation_command(listing, 19, self.scratch),
            ["rch", "jobs", "cancel", wrapper],
        )
        entry["owner_presence"] = "unknown"
        self.assertIsNone(ref.cancellation_command(listing, 19, self.scratch))

    def test_refuses_fixture_directory_as_scratch(self):
        before = ref.protected_files()
        previous = os.environ.get("BIG_SCRATCH")
        try:
            os.environ["BIG_SCRATCH"] = str(ref.FIXTURES)
            with self.assertRaisesRegex(ValueError, "outside project checkouts"):
                ref.scratch_base()
        finally:
            if previous is None:
                os.environ.pop("BIG_SCRATCH")
            else:
                os.environ["BIG_SCRATCH"] = previous
        self.assertEqual(ref.protected_files(), before)

    def test_collision_leaves_existing_trace_intact(self):
        source = self.scratch / "raw.bin"
        target = self.scratch / "trace.bin"
        source.write_bytes(self.frames)
        ref.write_trace(source, target, self.header)
        self.assertEqual(target.read_bytes(), self.trace)
        with self.assertRaises(FileExistsError):
            ref.write_trace(source, target, {**self.header, "seed": 42})
        self.assertEqual(target.read_bytes(), self.trace)

    def test_fixture_unchanged_on_success_refusal_and_timeout(self):
        before = ref.protected_files()
        trace = self.scratch / "synthetic.bin"
        trace.write_bytes(self.trace)
        cmd = [
            sys.executable,
            "-B",
            ref.__file__,
            "compare",
            "--pin",
            self.header["pin"],
            "--seed",
        ]
        for seed, code, status in (("38", 0, "equal"), ("1", 3, "invalid")):
            result = subprocess.run(
                [*cmd, seed, trace, trace],
                stdout=subprocess.PIPE,
                timeout=15,
                check=False,
            )
            self.assertEqual(result.returncode, code)
            self.assertEqual(ref.parse_json(result.stdout, "compare")["status"], status)
            self.assertEqual(ref.protected_files(), before)
        # A real blocked reader lets us interrupt the diagnostic without starting a build.
        pipe = self.scratch / "stalled-input"
        os.mkfifo(pipe)
        with self.assertRaises(subprocess.TimeoutExpired):
            subprocess.run([*cmd, "38", trace, pipe], timeout=1, check=True)
        self.assertEqual(ref.protected_files(), before)

    def test_cli_reports_one_bit_at_second_window(self):
        left = self.scratch / "left.bin"
        right = self.scratch / "right.bin"
        left.write_bytes(self.trace)
        changed = bytearray(self.trace)
        changed[self.at(250, 0)] ^= 1
        right.write_bytes(changed)
        result = subprocess.run(
            [
                sys.executable,
                "-B",
                ref.__file__,
                "compare",
                "--pin",
                self.header["pin"],
                left,
                right,
            ],
            stdout=subprocess.PIPE,
            timeout=15,
            check=False,
        )
        self.assertEqual(result.returncode, 2)
        diff = ref.parse_json(result.stdout, "compare")
        self.assertEqual(
            (diff["tick"], diff["window"], diff["field"]), (250, 1, "q.base_x")
        )
        self.assertEqual(diff["left_bits"], "0000000000000000")
        self.assertEqual(diff["right_bits"], "0000000000000001")

    def probe_files(self):
        results = self.scratch / self._testMethodName
        results.mkdir()
        controls = results / "controls.f64le"
        controls.write_bytes(self.controls)
        # Replay the archived stdout verbatim. Never generate the expected
        # probe output from the same fields that the validator consults.
        log = (ref.ROOT / self.payload["capture_log"]).read_text()
        raw = log.split("--- probe stdout ---\n", 1)[1].split(
            "--- full remote build", 1
        )[0]
        (results / "legacy.txt").write_text(raw)
        inputs = results / "inputs.txt"
        names = ",".join(self.payload["layout"]["joint_names"])
        inputs.write_text(
            f"control_blake3={ref.blake3(controls)}\njoint_names={names}\n"
        )
        return results, controls

    def test_probe_checks_actual_input_bytes_joint_order_and_legacy_digest(self):
        results, controls = self.probe_files()
        inputs = results / "inputs.txt"
        legacy = results / "legacy.txt"
        names = ",".join(self.payload["layout"]["joint_names"])
        ref.validate_probe(results, self.payload, controls)
        controls.write_bytes(ref.schedule(1))
        with self.assertRaisesRegex(ValueError, "different control bytes"):
            ref.validate_probe(results, self.payload, controls)
        inputs.write_text(
            f"control_blake3={ref.blake3(controls)}\njoint_names={names[::-1]}\n"
        )
        with self.assertRaisesRegex(ValueError, "joint order"):
            ref.validate_probe(results, self.payload, controls)
        legacy.write_text(
            legacy.read_text().replace(self.payload["fd_digest"], "0" * 64)
        )
        with self.assertRaisesRegex(ValueError, "960-step regression: fd_digest"):
            ref.validate_probe(results, self.payload, controls)

    def test_legacy_metadata_is_bound_even_when_digests_match(self):
        results, controls = self.probe_files()
        path = results / "legacy.txt"
        original = path.read_text()
        for key, value in (
            ("rollout_h", "1/1000"),
            ("gravity_world_m_s2", "0,0,0"),
            ("target_arch", "aarch64"),
            ("target_os", "other"),
            ("mass_kg", "0"),
            ("links", "31"),
            ("orientation_parameterization", "xyzw"),
            ("link_names", "wrong"),
            ("joint_names", "wrong"),
            ("joint_kinds", "free"),
        ):
            with self.subTest(key=key):
                lines = original.splitlines()
                index = next(
                    i for i, line in enumerate(lines) if line.startswith(key + "=")
                )
                lines[index] = f"{key}={value}"
                path.write_text("\n".join(lines) + "\n")
                with self.assertRaisesRegex(ValueError, f"960-step regression: {key}"):
                    ref.validate_probe(results, self.payload, controls)

    def test_probe_rejects_duplicate_and_missing_fields(self):
        results, controls = self.probe_files()
        for name in ("legacy.txt", "inputs.txt"):
            with self.subTest(name=name):
                path = results / name
                original = path.read_text()
                first, rest = original.split("\n", 1)
                path.write_text(f"{first}\n{original}")
                with self.assertRaisesRegex(ValueError, "duplicate"):
                    ref.validate_probe(results, self.payload, controls)
                path.write_text(rest)
                with self.assertRaises(ValueError):
                    ref.validate_probe(results, self.payload, controls)
                path.write_text(original)

    def test_exported_envelope_supervisor_works_from_nested_probe_dir(self):
        self.assertTrue(ref.ENVELOPE_GUARD.is_file())
        self.assertIn('export FROB_REPO_ROOT="$PWD"', ref.RUNNER)
        self.assertIn("source ./scripts/lib/envelope.sh", ref.RUNNER)

        stage = self.scratch / "envelope_bundle"
        (stage / "scripts/lib").mkdir(parents=True)
        (stage / "scripts/lib/envelope.sh").write_bytes(ref.ENVELOPE.read_bytes())
        (stage / "scripts/lib/envelope_guard.py").write_bytes(
            ref.ENVELOPE_GUARD.read_bytes()
        )
        nested = stage / "frankensim/apps/frob-digest-probe"
        nested.mkdir(parents=True)

        env = dict(os.environ, FROB_ENVELOPE_LOG_FILE=str(stage / "env_ok.ndjson"))
        env.pop("FROB_REPO_ROOT", None)
        env.pop("E2E_REPO_ROOT", None)
        ok = subprocess.run(
            [
                "/bin/bash",
                "-c",
                'set -eo pipefail; export FROB_REPO_ROOT="$1"; '
                'source "$1/scripts/lib/envelope.sh"; cd "$2"; '
                "frob_envelope_run --cores 1 --wall-s 30 -- true",
                "_",
                str(stage),
                str(nested),
            ],
            cwd=stage,
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)

        # Negative control: envelope.sh alone without envelope_guard.py must fail closed (exit 4).
        broken = self.scratch / "envelope_broken"
        broken_nested = broken / "frankensim/apps/frob-digest-probe"
        broken_nested.mkdir(parents=True)
        (broken / "envelope.sh").write_bytes(ref.ENVELOPE.read_bytes())
        env_bad = dict(
            os.environ, FROB_ENVELOPE_LOG_FILE=str(broken / "env_bad.ndjson")
        )
        env_bad.pop("FROB_REPO_ROOT", None)
        env_bad.pop("E2E_REPO_ROOT", None)
        bad = subprocess.run(
            [
                "/bin/bash",
                "-c",
                'set -eo pipefail; source "$1/envelope.sh"; cd "$2"; '
                "frob_envelope_run --cores 1 --wall-s 30 -- true",
                "_",
                str(broken),
                str(broken_nested),
            ],
            cwd=broken,
            env=env_bad,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        self.assertEqual(bad.returncode, 4, bad.stderr)


if __name__ == "__main__":
    unittest.main()
