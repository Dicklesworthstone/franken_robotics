#!/usr/bin/env python3
"""Run the shipped synthetic worker with an advertised read tap for gym tests."""

from pathlib import Path
import sys

WORKERS = Path(__file__).resolve().parents[3] / "scripts/workers"
sys.path.insert(0, str(WORKERS))
import nexar_wm_worker as worker  # noqa: E402


class GymProbe(worker.WorkerSession):
    def handle(self, request):
        reply = super().handle(request)
        if request["job"] == "describe":
            reply["description"]["taps"]["read"] = ["block_mid"]
        if request["job"] == "infer" and reply["outputs"]:
            raise worker.WorkerError("worker-error", "gym requested unused activation files")
        return reply


if __name__ == "__main__":
    # FROB_WM_PYTHON receives the worker script as its first argument.
    sys.argv.pop(0)
    worker.WorkerSession = GymProbe
    raise SystemExit(worker.main())
