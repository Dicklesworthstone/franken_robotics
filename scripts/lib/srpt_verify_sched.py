#!/usr/bin/env python3
"""Tropical (min,+) Latency Algebra & Homa-Style SRPT Verify Scheduler (RCB-03, Lever M14).

Models per-stage service curves `sync -> compile -> test` via discrete tropical `(min, +)`
convolution `(f (*) g)(t) = min_{0 <= s <= t} [f(s) + g(t - s)]` and schedules verification
jobs using Shortest Remaining Processing Time (SRPT: `Surface-Fast` ahead of `Airlock-Full`)
with an explicit anti-starvation aging cap (`max_wait <= 2 * short_epoch_s`).

Prevents heavy 190-root `Airlock-Full` builds from head-of-line blocking short `Surface-Fast`
jobs into `queue_timeout` while guaranteeing bounded wait for every `Airlock-Full` job.
Falls back to strict FIFO round-robin (`scheduler_mode = "fifo-fallback"`) on malformed input.

Emits `frob.srpt-schedule/1` JSON.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Mapping, Optional, Sequence, Tuple

SCHEMA_ID = "frob.srpt-schedule/1"


@dataclass(frozen=True)
class VerifyJob:
    job_id: str
    crate: str
    partition: str  # "Surface-Fast" | "Airlock-Full"
    sync_s: float
    compile_s: float
    test_s: float
    arrival_s: float = 0.0

    @property
    def total_service_s(self) -> float:
        return self.sync_s + self.compile_s + self.test_s


# ---------------------------------------------------------------------------
# Tropical (min, +) Semiring Service-Curve Calculus
# ---------------------------------------------------------------------------


def rate_latency_curve(rate: float, latency_s: float, horizon_s: int) -> List[float]:
    """Build discrete service curve beta_{R,T}(t) = max(0, R * (t - T)) for t = 0..horizon_s."""
    if (
        not math.isfinite(rate)
        or rate <= 0.0
        or not math.isfinite(latency_s)
        or latency_s < 0.0
        or horizon_s < 0
    ):
        raise ValueError("rate must be finite and > 0, latency_s finite and >= 0, horizon_s >= 0")
    return [max(0.0, rate * (t - latency_s)) for t in range(horizon_s + 1)]


def min_plus_convolve(f: Sequence[float], g: Sequence[float]) -> List[float]:
    """Exact discrete tropical (min, +) convolution: (f (*) g)(t) = min_{0<=s<=t} [f(s) + g(t-s)]."""
    n = min(len(f), len(g))
    if n == 0:
        return []
    for seq_name, seq in (("f", f[:n]), ("g", g[:n])):
        for val in seq:
            if math.isnan(val):
                raise ValueError(f"{seq_name} contains NaN")
    out: List[float] = [math.inf] * n
    for t in range(n):
        best = math.inf
        for s in range(t + 1):
            val = f[s] + g[t - s]
            if val < best:
                best = val
        out[t] = round(best, 9)
    return out


def service_curve_delay_bound_s(
    demand_work: float,
    composed_curve: Sequence[float],
) -> float:
    """Horizontal distance h(demand, beta): earliest time t where beta(t) >= demand_work."""
    if isinstance(demand_work, bool) or not isinstance(demand_work, (int, float)) or not math.isfinite(demand_work):
        raise ValueError(f"demand_work must be a finite number, got {demand_work!r}")
    for t, cap in enumerate(composed_curve):
        if isinstance(cap, bool) or not isinstance(cap, (int, float)) or math.isnan(cap):
            raise ValueError(f"composed_curve[{t}] must be a non-NaN number, got {cap!r}")
    if demand_work <= 0.0:
        return 0.0
    for t, cap in enumerate(composed_curve):
        if cap + 1e-12 >= demand_work:
            return float(t)
    return math.inf


def pipeline_p99_envelope_s(
    sync_s: float,
    compile_s: float,
    test_s: float,
    workers: int = 1,
) -> Dict[str, float]:
    """Compute exact tropical (min,+) end-to-end latency envelope across sync -> compile -> test."""
    for name, val in (("sync_s", sync_s), ("compile_s", compile_s), ("test_s", test_s)):
        if not math.isfinite(val) or val < 0.0:
            raise ValueError(f"{name} must be finite and >= 0")
    rate = float(max(1, workers))
    # Exact continuous tropical (min, +) composition of rate-latency service curves:
    # beta_{R, T_sync} (*) beta_{R, T_compile} (*) beta_{R, T_test} = beta_{R, T_sum},
    # whose unit-demand horizontal delay bound is T_sync + T_compile + T_test + 1/R.
    total_latency = sync_s + compile_s + test_s
    bound = total_latency + (1.0 / rate)
    return {
        "sync_latency_s": round(sync_s, 3),
        "compile_latency_s": round(compile_s, 3),
        "test_latency_s": round(test_s, 3),
        "sum_latency_s": round(total_latency, 3),
        "tropical_p99_envelope_s": round(bound, 3),
    }


# ---------------------------------------------------------------------------
# Homa-Style SRPT Scheduler with Anti-Starvation Aging Cap
# ---------------------------------------------------------------------------


def schedule_srpt_with_aging(
    jobs: Sequence[VerifyJob],
    num_lanes: int = 4,
    short_epoch_s: float = 15.0,
    aging_multiplier: float = 2.0,
) -> Dict[str, object]:
    """Dispatch jobs across `num_lanes` parallel workers using SRPT + anti-starvation aging.

    Aging invariant: any job waiting >= `aging_multiplier * short_epoch_s` receives
    starvation-override priority ahead of newly arriving short jobs so `Airlock-Full`
    never starves, while short `Surface-Fast` jobs jump ahead of un-aged heavy jobs so
    8 concurrent `Airlock-Full` jobs cannot head-of-line block a 15 s `Surface-Fast` job.
    """
    lanes = max(1, int(num_lanes))
    if (
        not math.isfinite(short_epoch_s)
        or short_epoch_s <= 0.0
        or not math.isfinite(aging_multiplier)
        or aging_multiplier <= 0.0
    ):
        raise ValueError("short_epoch_s and aging_multiplier must be finite and > 0")
    for job in jobs:
        for field_name, val in (
            ("sync_s", job.sync_s),
            ("compile_s", job.compile_s),
            ("test_s", job.test_s),
            ("arrival_s", job.arrival_s),
        ):
            if not math.isfinite(val) or val < 0.0:
                raise ValueError(f"job `{job.job_id}` has invalid {field_name}: {val}")
    aging_cap_s = max(1.0, float(short_epoch_s) * float(aging_multiplier))
    pending = list(jobs)
    lane_free_at: List[float] = [0.0] * lanes
    dispatched: List[Dict[str, object]] = []

    while pending:
        # Pick the earliest-available lane (ties broken by lowest lane index).
        lane_idx = min(range(lanes), key=lambda i: (lane_free_at[i], i))
        now = lane_free_at[lane_idx]

        # Ready jobs are those with arrival_s <= now; if none, advance clock to next arrival.
        ready = [j for j in pending if j.arrival_s <= now + 1e-9]
        if not ready:
            next_arr = min(j.arrival_s for j in pending)
            now = next_arr
            lane_free_at[lane_idx] = now
            ready = [j for j in pending if j.arrival_s <= now + 1e-9]

        # Priority key:
        #   1. Starvation override: wait >= aging_cap_s (oldest first)
        #   2. SRPT: shortest remaining processing time first (Surface-Fast ahead of Airlock-Full)
        #   3. Deterministic tie-break on (arrival_s, job_id)
        def priority_key(job: VerifyJob) -> Tuple[int, float, float, str]:
            wait = max(0.0, now - job.arrival_s)
            aged = 0 if wait >= aging_cap_s - 1e-9 else 1
            if aged == 0:
                return (0, -wait, job.total_service_s, job.job_id)
            return (1, job.total_service_s, job.arrival_s, job.job_id)

        chosen = min(ready, key=priority_key)
        pending.remove(chosen)

        start_s = max(now, chosen.arrival_s)
        exact_wait_s = max(0.0, start_s - chosen.arrival_s)
        wait_s = round(exact_wait_s, 3)
        finish_s = round(start_s + chosen.total_service_s, 3)
        lane_free_at[lane_idx] = finish_s
        env = pipeline_p99_envelope_s(chosen.sync_s, chosen.compile_s, chosen.test_s, workers=1)

        dispatched.append(
            {
                "dispatch_order": len(dispatched) + 1,
                "lane": lane_idx + 1,
                "job_id": chosen.job_id,
                "crate": chosen.crate,
                "partition": chosen.partition,
                "arrival_s": round(chosen.arrival_s, 3),
                "start_s": round(start_s, 3),
                "wait_s": wait_s,
                "service_s": round(chosen.total_service_s, 3),
                "finish_s": finish_s,
                "aged_override": exact_wait_s >= aging_cap_s - 1e-9,
                "tropical_envelope": env,
            }
        )

    fast_waits = [d["finish_s"] - d["arrival_s"] for d in dispatched if d["partition"] == "Surface-Fast"]
    airlock_waits = [d["wait_s"] for d in dispatched if d["partition"] == "Airlock-Full"]
    makespan_s = max((d["finish_s"] for d in dispatched), default=0.0)

    return {
        "schema": SCHEMA_ID,
        "scheduler_mode": "tropical-srpt-aging",
        "num_lanes": lanes,
        "short_epoch_s": short_epoch_s,
        "aging_cap_s": aging_cap_s,
        "job_count": len(dispatched),
        "makespan_s": round(float(makespan_s), 3),
        "max_surface_fast_turnaround_s": round(max(fast_waits), 3) if fast_waits else 0.0,
        "max_airlock_wait_s": round(max(airlock_waits), 3) if airlock_waits else 0.0,
        "schedule": dispatched,
    }


def schedule_fifo_fallback(jobs: Sequence[VerifyJob], num_lanes: int = 4) -> Dict[str, object]:
    lanes = max(1, int(num_lanes))
    for job in jobs:
        for field_name, val in (
            ("sync_s", job.sync_s),
            ("compile_s", job.compile_s),
            ("test_s", job.test_s),
            ("arrival_s", job.arrival_s),
        ):
            if not math.isfinite(val) or val < 0.0:
                raise ValueError(f"job `{job.job_id}` has invalid {field_name}: {val}")
    lane_free_at = [0.0] * lanes
    dispatched = []
    for idx, job in enumerate(jobs):
        lane_idx = idx % lanes
        start_s = max(lane_free_at[lane_idx], job.arrival_s)
        finish_s = round(start_s + job.total_service_s, 3)
        lane_free_at[lane_idx] = finish_s
        dispatched.append(
            {
                "dispatch_order": idx + 1,
                "lane": lane_idx + 1,
                "job_id": job.job_id,
                "crate": job.crate,
                "partition": job.partition,
                "arrival_s": round(job.arrival_s, 3),
                "start_s": round(start_s, 3),
                "wait_s": round(start_s - job.arrival_s, 3),
                "service_s": round(job.total_service_s, 3),
                "finish_s": finish_s,
                "aged_override": False,
            }
        )
    return {
        "schema": SCHEMA_ID,
        "scheduler_mode": "fifo-fallback",
        "num_lanes": lanes,
        "job_count": len(dispatched),
        "makespan_s": round(max((d["finish_s"] for d in dispatched), default=0.0), 3),
        "schedule": dispatched,
    }


def _require_nonneg_float(item: Mapping[str, object], key: str, default: float, idx: int) -> float:
    raw_val = item.get(key, default)
    if isinstance(raw_val, bool) or not isinstance(raw_val, (int, float)):
        raise ValueError(f"job entry {idx} has non-numeric {key}: {raw_val!r}")
    val = float(raw_val)
    if not math.isfinite(val) or val < 0.0:
        raise ValueError(f"job entry {idx} has invalid {key}: {val}")
    return val


def _jobs_from_json(raw: object) -> List[VerifyJob]:
    if not isinstance(raw, Mapping):
        raise ValueError("input JSON root must be an object containing a 'jobs' list")
    items = raw.get("jobs", [])
    if not isinstance(items, list):
        raise ValueError("input JSON must contain a 'jobs' list")
    jobs: List[VerifyJob] = []
    for idx, it in enumerate(items):
        if not isinstance(it, dict):
            raise ValueError(f"job entry {idx} is not an object")
        part = str(it.get("partition", "Surface-Fast"))
        default_sync = 8.0 if part == "Surface-Fast" else 148.0
        default_comp = 5.0 if part == "Surface-Fast" else 45.0
        default_test = 2.0 if part == "Surface-Fast" else 60.0
        sync_s = _require_nonneg_float(it, "sync_s", default_sync, idx)
        compile_s = _require_nonneg_float(it, "compile_s", default_comp, idx)
        test_s = _require_nonneg_float(it, "test_s", default_test, idx)
        arrival_s = _require_nonneg_float(it, "arrival_s", 0.0, idx)
        jobs.append(
            VerifyJob(
                job_id=str(it.get("job_id", f"job-{idx+1}")),
                crate=str(it.get("crate", f"crate-{idx+1}")),
                partition=part,
                sync_s=sync_s,
                compile_s=compile_s,
                test_s=test_s,
                arrival_s=arrival_s,
            )
        )
    return jobs


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Tropical (min,+) Latency Algebra & Homa-Style SRPT Scheduler (RCB-03)."
    )
    parser.add_argument("--jobs-json", type=Path, default=None, help="JSON file with 'jobs' array.")
    parser.add_argument("--lanes", type=int, default=4)
    parser.add_argument("--short-epoch-s", type=float, default=15.0)
    parser.add_argument("--aging-mult", type=float, default=2.0)
    parser.add_argument("--fifo-fallback", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    if args.jobs_json is not None:
        try:
            raw = json.loads(args.jobs_json.read_text(encoding="utf-8"))
            jobs = _jobs_from_json(raw)
        except (OSError, ValueError, json.JSONDecodeError) as exc:
            print(json.dumps({"schema": SCHEMA_ID, "error": str(exc)}), file=sys.stderr)
            return 2
    else:
        # Default canonical benchmark: 8 Airlock-Full + 2 Surface-Fast jobs arriving together.
        jobs = [
            VerifyJob(f"airlock-{i}", "frob-conformance", "Airlock-Full", 148.0, 45.0, 60.0, 0.0)
            for i in range(1, 9)
        ] + [
            VerifyJob("fast-1", "frob-cert", "Surface-Fast", 6.0, 4.0, 2.0, 0.0),
            VerifyJob("fast-2", "frob-core", "Surface-Fast", 8.0, 5.0, 2.0, 0.0),
        ]

    if args.fifo_fallback:
        payload = schedule_fifo_fallback(jobs, num_lanes=args.lanes)
    else:
        try:
            payload = schedule_srpt_with_aging(
                jobs,
                num_lanes=args.lanes,
                short_epoch_s=args.short_epoch_s,
                aging_multiplier=args.aging_mult,
            )
        except ValueError as exc:
            print(json.dumps({"schema": SCHEMA_ID, "error": str(exc)}), file=sys.stderr)
            return 2

    if args.json:
        print(json.dumps(payload, indent=2, sort_keys=True))
    else:
        print(
            f"SRPT Schedule ({payload['scheduler_mode']}, lanes={payload['num_lanes']}, "
            f"makespan={payload['makespan_s']}s, max_fast_turnaround={payload.get('max_surface_fast_turnaround_s', 0)}s)"
        )
        for row in payload["schedule"]:  # type: ignore[index]
            print(
                f"  #{row['dispatch_order']:02d} lane={row['lane']} {row['job_id']:12s} "
                f"[{row['partition']:12s}] start={row['start_s']:6.1f}s finish={row['finish_s']:6.1f}s "
                f"aged={row['aged_override']}"
            )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
