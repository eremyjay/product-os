#!/usr/bin/env python3
"""Profile competing Workloom records that share one thread pointer."""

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


def invoke(binary: str, cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    result = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{result.stderr}")
    return result


def percentile(values: list[float], percent: float) -> float:
    ordered = sorted(values)
    index = max(0, min(len(ordered) - 1, int((percent / 100) * len(ordered) + 0.999999) - 1))
    return ordered[index]


def prepare(
    binary: str,
    root: Path,
    parent: Path,
    files: int,
    size: int,
    writers: int,
    edit_mode: str,
) -> list[Path]:
    paths: list[str] = []
    payload = ("// Shared-thread record contention fixture.\n" * ((size + 45) // 46))[:size]
    for index in range(files):
        relative = Path("src") / "generated" / f"unit-{index:05}.rs"
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(f"pub const UNIT_{index}: &str = {json.dumps(payload)};\n")
        paths.append(relative.as_posix())
    invoke(binary, root, "init")
    invoke(binary, root, "include", *paths)
    invoke(binary, root, "record", "-m", "shared-thread contention base")

    worklooms: list[Path] = []
    for index in range(writers):
        name = f"worker-{index:02}"
        workloom = parent / f"{root.name}-{name}"
        invoke(binary, root, "loom", "create", "--name", name,
               "--from-thread", "weft", "--path", str(workloom))
        if edit_mode == "same-path":
            relative = "src/generated/unit-00000.rs"
            change = workloom / relative
            change.write_text(f"pub const COMPETING_VERSION: &str = {json.dumps(name)};\n")
        else:
            relative = f"worker-{index:02}.txt"
            change = workloom / relative
            change.write_text(f"pending workload from {name}\n")
        invoke(binary, workloom, "include", relative)
        worklooms.append(workloom)
    return worklooms


def contend(binary: str, root: Path, worklooms: list[Path], edit_mode: str) -> dict[str, Any]:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("per-process CPU/RSS measurement requires POSIX wait4")
    started = time.perf_counter()
    children: dict[int, tuple[float, int, Any]] = {}
    for index, workloom in enumerate(worklooms):
        stderr_file = tempfile.TemporaryFile()
        child_started = time.perf_counter()
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(workloom)
                with open(os.devnull, "wb") as sink:
                    os.dup2(sink.fileno(), 1)
                os.dup2(stderr_file.fileno(), 2)
                os.execv(binary, [binary, "record", "-m", f"competing record {index:02}"])
            except BaseException as error:
                os.write(2, f"record launch failed: {error}\n".encode())
                os._exit(127)
        children[pid] = (child_started, index, stderr_file)

    processes = []
    while children:
        try:
            pid, status, usage = os.wait4(-1, 0)
        except InterruptedError:
            continue
        child_started, index, stderr_file = children.pop(pid)
        stderr_file.seek(0)
        stderr = stderr_file.read().decode(errors="replace")
        stderr_file.close()
        code = os.waitstatus_to_exitcode(status)
        rss = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
        processes.append({
            "writer": index,
            "exit_code": code,
            "wall_seconds": time.perf_counter() - child_started,
            "child_cpu_seconds": usage.ru_utime + usage.ru_stime,
            "peak_rss_kib": rss,
            "stderr": stderr,
        })

    successes = [item for item in processes if item["exit_code"] == 0]
    failures = [item for item in processes if item["exit_code"] != 0]
    if len(successes) != 1 or len(failures) != len(worklooms) - 1:
        raise RuntimeError(f"expected one winning record and {len(worklooms) - 1} conflicts: {processes}")
    group_wall = time.perf_counter() - started
    winner = successes[0]["writer"]
    pending_losers = []
    for index, workloom in enumerate(worklooms):
        status = json.loads(invoke(binary, workloom, "status", "--json").stdout)
        pending_path = (
            "src/generated/unit-00000.rs"
            if edit_mode == "same-path"
            else f"worker-{index:02}.txt"
        )
        expected = [] if index == winner else [pending_path]
        if status["pending"] != expected:
            raise RuntimeError(f"writer {index} pending paths {status['pending']!r} != {expected!r}")
        if index != winner and status["stale"] is not True:
            raise RuntimeError(f"losing writer {index} was not reported stale")
        if index != winner:
            pending_losers.extend(status["pending"])
    invoke(binary, root, "verify")
    for workloom in worklooms:
        invoke(binary, workloom, "verify")
    return {
        "parallelism": len(worklooms),
        "edit_mode": edit_mode,
        "group_wall_seconds": group_wall,
        "throughput_records_per_second": 1 / group_wall,
        "winner": winner,
        "conflict_count": len(failures),
        "pending_loser_paths": pending_losers,
        "aggregate_child_cpu_seconds": sum(item["child_cpu_seconds"] for item in processes),
        "sum_child_peak_rss_kib_upper_bound": sum(item["peak_rss_kib"] for item in processes),
        "max_child_peak_rss_kib": max(item["peak_rss_kib"] for item in processes),
        "child_wall_seconds": [item["wall_seconds"] for item in processes],
        "processes": processes,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--files", type=int, default=100)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--parallelism", type=int, nargs="+", default=[1, 4, 8])
    parser.add_argument(
        "--edit-mode",
        choices=("distinct-paths", "same-path"),
        default="distinct-paths",
    )
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    if not Path(binary).is_file():
        raise SystemExit(f"Patchwork binary does not exist: {binary}")

    measurements = []
    for parallelism in args.parallelism:
        trials = []
        for trial in range(args.runs):
            with tempfile.TemporaryDirectory(prefix="patchwork-shared-thread-") as temporary:
                parent = Path(temporary)
                root = parent / "repo"
                root.mkdir()
                worklooms = prepare(
                    binary,
                    root,
                    parent,
                    args.files,
                    args.bytes_per_file,
                    parallelism,
                    args.edit_mode,
                )
                trials.append(contend(binary, root, worklooms, args.edit_mode))
        walls = [trial["group_wall_seconds"] for trial in trials]
        measurements.append({
            "parallelism": parallelism,
            "edit_mode": args.edit_mode,
            "runs": len(trials),
            "median_group_wall_seconds": statistics.median(walls),
            "p95_group_wall_seconds_nearest_rank": percentile(walls, 95),
            "median_records_per_second": statistics.median(
                trial["throughput_records_per_second"] for trial in trials
            ),
            "median_conflicts": statistics.median(trial["conflict_count"] for trial in trials),
            "median_aggregate_child_cpu_seconds": statistics.median(
                trial["aggregate_child_cpu_seconds"] for trial in trials
            ),
            "median_max_child_peak_rss_kib": statistics.median(
                trial["max_child_peak_rss_kib"] for trial in trials
            ),
            "trials": trials,
        })

    report = {
        "schema_version": 1,
        "benchmark": "patchwork-shared-thread-record-contention",
        "binary": binary,
        "files": args.files,
        "bytes_per_file": args.bytes_per_file,
        "parallelism": args.parallelism,
        "edit_mode": args.edit_mode,
        "runs": args.runs,
        "setup_outside_timing": True,
        "results": measurements,
        "limitations": [
            "single macOS host and filesystem; cache residency is uncontrolled",
            f"{args.runs} runs per setting make group p95 an observed tail estimate, not a cross-day or cross-host bound",
            "summed per-process peak RSS is an upper bound, not simultaneous group RSS",
            "each run allows exactly one record to win; remaining writers conflict and keep pending work",
        ],
    }
    rendered = json.dumps(report, indent=2)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered + "\n")
    print(rendered)


if __name__ == "__main__":
    main()
