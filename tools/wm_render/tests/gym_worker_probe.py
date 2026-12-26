#!/usr/bin/env python3
"""Advertise a read tap and optionally inject a teardown fault in the synthetic worker."""

import os
from pathlib import Path
import sys
import time

WORKERS = Path(__file__).resolve().parents[3] / "scripts/workers"
sys.path.insert(0, str(WORKERS))
import nexar_wm_worker as worker  # noqa: E402

FAULT = os.environ.get("FROB_GYM_PROBE_FAULT")


class GymProbe(worker.WorkerSession):
    def handle(self, request):
        reply = super().handle(request)
        if request["job"] == "describe":
            reply["description"]["taps"]["read"] = ["block_mid"]
        if request["job"] == "infer" and reply["outputs"]:
            raise worker.WorkerError("worker-error", "gym requested unused activation files")
        if request["job"] == "shutdown" and FAULT == "refusal":
            raise worker.WorkerError("worker-error", "injected shutdown refusal")
        return reply


if __name__ == "__main__":
    # FROB_WM_PYTHON receives the worker script as its first argument.
    sys.argv.pop(0)
    worker.WorkerSession = GymProbe
    status = worker.main()
    if status == 0:
        if FAULT == "exit":
            raise SystemExit(7)
        if FAULT == "trailer":
            sys.stdout.buffer.write(b"unframed bytes")
        if FAULT == "stall":
            time.sleep(60)
    raise SystemExit(status)
