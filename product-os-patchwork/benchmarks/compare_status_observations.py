#!/usr/bin/env python3
"""Compare repeated observed and forced-hash status calls on one Patchwork Workloom."""

from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any


def run(binary: Path, args: list[str], cwd: Path) -> dict[str, float | None]:
    started = time.perf_counter()
    command = [str(binary), *args]
    if hasattr(os, "fork") and hasattr(os, "wait4"):
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(cwd)
                null = os.open(os.devnull, os.O_WRONLY)
                os.dup2(null, 1)
                os.dup2(null, 2)
                os.execv(str(binary), command)
            except BaseException:
                os._exit(127)
        _, status, usage = os.wait4(pid, 0)
        elapsed = time.perf_counter() - started
        return_code = os.waitstatus_to_exitcode(status)
        if return_code:
            raise RuntimeError(f"{' '.join(args)} failed with exit code {return_code}")
        rss_kib = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
        return {
            "wall_ms": elapsed * 1000,
            "child_cpu_ms": (usage.ru_utime + usage.ru_stime) * 1000,
            "peak_rss_kib": float(rss_kib),
        }
    result = subprocess.run(
        command,
        cwd=cwd,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        check=False,
    )
    elapsed = time.perf_counter() - started
    if result.returncode:
        raise RuntimeError(f"{' '.join(args)} failed: {result.stderr.strip()}")
    return {"wall_ms": elapsed * 1000, "child_cpu_ms": None, "peak_rss_kib": None}


def measure(
    binary: Path,
    files: int,
    bytes_per_file: int,
    runs: int,
    status_calls: int,
    shared_content: bool,
) -> dict[str, Any]:
    trials = []
    for trial in range(runs):
        with tempfile.TemporaryDirectory(prefix="patchwork-status-observations-") as temp:
            root = Path(temp)
            paths = []
            for index in range(files):
                path = root / "src" / "corpus" / f"item-{index:05}.dat"
                path.parent.mkdir(parents=True, exist_ok=True)
                line = (
                    f"item={0 if shared_content else index:05} revision=0000 source=sample module=workflow row=0000\n"
                ).encode()
                if shared_content and index:
                    os.link(root / "src" / "corpus" / "item-00000.dat", path)
                else:
                    path.write_bytes(
                        (line * ((bytes_per_file + len(line) - 1) // len(line)))[
                            :bytes_per_file
                        ]
                    )
                paths.append(path.relative_to(root).as_posix())

            run(binary, ["init"], root)
            include_result = run(binary, ["include", *paths], root)
            run(
                binary,
                ["record", "-m", "baseline", "--expect-thread-tip", "empty"],
                root,
            )

            order = ["observed", "fresh"] * status_calls
            if trial % 2:
                order.reverse()
            timings: dict[str, list[dict[str, float | None]]] = {"observed": [], "fresh": []}
            for kind in order:
                args = ["status"] if kind == "observed" else ["status", "--fresh"]
                timings[kind].append(run(binary, args, root))
            observation_cache = root / ".patchwork" / "loom-observations.zst"
            trials.append(
                {
                    "trial": trial + 1,
                    "observation_cache_bytes": (
                        observation_cache.stat().st_size if observation_cache.exists() else 0
                    ),
                    "include_ms": round(include_result["wall_ms"] or 0, 3),
                    "observed_status_total_ms": round(sum(value["wall_ms"] or 0 for value in timings["observed"]), 3),
                    "fresh_status_total_ms": round(sum(value["wall_ms"] or 0 for value in timings["fresh"]), 3),
                    "observed_status": timings["observed"],
                    "fresh_status": timings["fresh"],
                }
            )

    observed = [trial["observed_status_total_ms"] for trial in trials]
    fresh = [trial["fresh_status_total_ms"] for trial in trials]
    includes = [trial["include_ms"] for trial in trials]
    observed_runs = [trial["observed_status"] for trial in trials]
    fresh_runs = [trial["fresh_status"] for trial in trials]

    def median_metric(runs_by_trial, field: str, total: bool = False):
        samples = []
        for run in runs_by_trial:
            values = [item[field] for item in run if item[field] is not None]
            if values:
                samples.append(sum(values) if total else statistics.median(values))
        return round(statistics.median(samples), 3) if samples else None

    return {
        "workload": {
            "files": files,
            "bytes_per_file": bytes_per_file,
            "runs": runs,
            "status_calls_per_form": status_calls,
            "status_order": "alternates by trial",
            "repository": "fresh per trial; one include and record before status calls",
            "shared_content_hardlinks": shared_content,
        },
        "trials": trials,
        "median_observed_status_total_ms": statistics.median(observed),
        "median_fresh_status_total_ms": statistics.median(fresh),
        "median_include_ms": statistics.median(includes),
        "median_observation_cache_bytes": statistics.median(
            trial["observation_cache_bytes"] for trial in trials
        ),
        "median_observed_status_child_cpu_total_ms": median_metric(observed_runs, "child_cpu_ms", total=True),
        "median_fresh_status_child_cpu_total_ms": median_metric(fresh_runs, "child_cpu_ms", total=True),
        "median_observed_status_peak_rss_kib": median_metric(observed_runs, "peak_rss_kib"),
        "median_fresh_status_peak_rss_kib": median_metric(fresh_runs, "peak_rss_kib"),
        "peak_rss_measurement": "POSIX wait4 per child; unavailable on other platforms",
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--files", type=int, default=500)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--status-calls", type=int, default=5)
    parser.add_argument(
        "--shared-content",
        action="store_true",
        help="hard-link all tracked paths to one payload to reduce fixture disk use",
    )
    parser.add_argument("--json-out")
    args = parser.parse_args()
    binary = Path(args.patchwork).resolve()
    if not binary.is_file():
        parser.error(f"Patchwork executable not found: {binary}")
    if min(args.files, args.bytes_per_file, args.runs, args.status_calls) < 1:
        parser.error("files, bytes-per-file, runs, and status-calls must all be positive")

    result = measure(
        binary,
        args.files,
        args.bytes_per_file,
        args.runs,
        args.status_calls,
        args.shared_content,
    )
    rendered = json.dumps(result, indent=2) + "\n"
    if args.json_out:
        Path(args.json_out).write_text(rendered, encoding="utf-8")
    print(rendered, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
