#!/usr/bin/env python3
"""Measure concurrent Workloom creation on a disposable Patchwork repository."""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run(binary: str, cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    result = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{result.stderr}")
    return result


def prepare(binary: str, root: Path, files: int, size: int) -> None:
    paths: list[str] = []
    payload = ("// Patchwork parallel Workloom benchmark fixture.\n" * ((size + 48) // 49))[:size]
    for index in range(files):
        relative = Path("src") / "generated" / f"unit-{index:05}.rs"
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(f"pub const UNIT_{index}: &str = {json.dumps(payload)};\n")
        paths.append(relative.as_posix())
    run(binary, root, "init")
    run(binary, root, "include", *paths)
    run(binary, root, "record", "-m", "parallel Workloom benchmark base")


def measure(binary: str, root: Path, parallelism: int, materialization_workers: int, trace_durability: bool) -> dict[str, object]:
    process_results: list[tuple[int, float, float | None, float | None, str, str]] = []
    started = time.perf_counter()
    if hasattr(os, "fork") and hasattr(os, "wait4"):
        children: dict[int, tuple[float, object, object]] = {}
        for index in range(parallelism):
            name = f"worker-{index:02}"
            destination = root.parent / f"{root.name}-{name}"
            stdout_file = tempfile.TemporaryFile()
            stderr_file = tempfile.TemporaryFile()
            child_started = time.perf_counter()
            pid = os.fork()
            if pid == 0:
                try:
                    os.chdir(root)
                    os.dup2(stdout_file.fileno(), 1)
                    os.dup2(stderr_file.fileno(), 2)
                    environment = os.environ.copy()
                    if trace_durability:
                        environment["PATCHWORK_TRACE_DURABILITY"] = "1"
                    else:
                        environment.pop("PATCHWORK_TRACE_DURABILITY", None)
                    environment["PATCHWORK_EXPERIMENTAL_LOOM_MATERIALIZATION_WORKERS"] = str(materialization_workers)
                    os.execve(binary, [binary, "loom", "create", "--name", name,
                                      "--from-thread", "weft", "--path", str(destination)], environment)
                except BaseException as error:
                    os.write(2, f"benchmark launch failed: {error}\n".encode())
                    os._exit(127)
            children[pid] = (child_started, stdout_file, stderr_file)
        while children:
            while True:
                try:
                    pid, status, usage = os.wait4(-1, 0)
                    break
                except InterruptedError:
                    continue
            child_started, stdout_file, stderr_file = children.pop(pid)
            stdout_file.seek(0)
            stderr_file.seek(0)
            stdout = stdout_file.read().decode(errors="replace")
            stderr = stderr_file.read().decode(errors="replace")
            return_code = os.waitstatus_to_exitcode(status)
            child_wall = time.perf_counter() - child_started
            cpu_seconds = usage.ru_utime + usage.ru_stime
            peak_rss = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
            process_results.append((return_code, child_wall, cpu_seconds, peak_rss, stdout, stderr))
            stdout_file.close()
            stderr_file.close()
    else:
        commands: list[tuple[subprocess.Popen[str], float]] = []
        for index in range(parallelism):
            name = f"worker-{index:02}"
            destination = root.parent / f"{root.name}-{name}"
            environment = os.environ.copy()
            if trace_durability:
                environment["PATCHWORK_TRACE_DURABILITY"] = "1"
            else:
                environment.pop("PATCHWORK_TRACE_DURABILITY", None)
            environment["PATCHWORK_EXPERIMENTAL_LOOM_MATERIALIZATION_WORKERS"] = str(materialization_workers)
            child_started = time.perf_counter()
            command = subprocess.Popen(
                [binary, "loom", "create", "--name", name, "--from-thread", "weft", "--path", str(destination)],
                cwd=root, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=environment,
            )
            commands.append((command, child_started))
        def collect_child(command: subprocess.Popen[str], child_started: float) -> tuple[int, float, None, None, str, str]:
            stdout, stderr = command.communicate()
            return (
                command.returncode or 0,
                time.perf_counter() - child_started,
                None,
                None,
                stdout,
                stderr,
            )

        with concurrent.futures.ThreadPoolExecutor(max_workers=parallelism) as executor:
            process_results.extend(
                executor.map(lambda item: collect_child(*item), commands)
            )

    elapsed = time.perf_counter() - started
    failures = [f"exit {code}: {stderr}\n{stdout}" for code, _, _, _, stdout, stderr in process_results if code]
    if failures:
        raise RuntimeError("concurrent Workloom creation failed:\n" + "\n".join(failures))

    sync_counts: dict[str, int] = {}
    sync_elapsed_ns: dict[str, int] = {}
    materialization_counts: dict[str, int] = {}
    materialization_elapsed_ns: dict[str, int] = {}
    for _, _, _, _, _, stderr in process_results:
        for line in stderr.splitlines():
            match = re.fullmatch(r"patchwork durability_sync kind=([a-z0-9_-]+) elapsed_ns=([0-9]+)", line.strip())
            if match:
                kind, elapsed_ns = match.groups()
                sync_counts[kind] = sync_counts.get(kind, 0) + 1
                sync_elapsed_ns[kind] = sync_elapsed_ns.get(kind, 0) + int(elapsed_ns)
            materialization = re.fullmatch(r"patchwork materialization kind=([a-z0-9_-]+) elapsed_ns=([0-9]+)", line.strip())
            if materialization:
                kind, elapsed_ns = materialization.groups()
                materialization_counts[kind] = materialization_counts.get(kind, 0) + 1
                materialization_elapsed_ns[kind] = materialization_elapsed_ns.get(kind, 0) + int(elapsed_ns)

    run(binary, root, "recover")
    listing = json.loads(run(binary, root, "loom", "list", "--json").stdout)
    if len(listing["worklooms"]) != parallelism:
        raise RuntimeError(f"expected {parallelism} Worklooms, found {len(listing['worklooms'])}")
    for index in range(parallelism):
        destination = root.parent / f"{root.name}-worker-{index:02}"
        run(binary, destination, "verify")
    result: dict[str, object] = {
        "wall_seconds": elapsed,
        "aggregate_child_cpu_seconds": (
            sum(cpu for _, _, cpu, _, _, _ in process_results if cpu is not None)
            if all(cpu is not None for _, _, cpu, _, _, _ in process_results)
            else None
        ),
        "max_child_peak_rss_kib": max((rss for _, _, _, rss, _, _ in process_results if rss is not None), default=None),
        "child_wall_seconds": [child_wall for _, child_wall, _, _, _, _ in process_results],
    }
    if sync_counts:
        result["durability_sync_counts"] = sync_counts
        result["durability_sync_elapsed_ns"] = sync_elapsed_ns
    if materialization_counts:
        result["materialization_counts"] = materialization_counts
        result["materialization_elapsed_ns"] = materialization_elapsed_ns
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--files", type=int, default=500)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--parallelism", type=int, nargs="+", default=[1, 2, 4, 8])
    parser.add_argument("--materialization-workers", type=int, nargs="+", default=[1, 2, 4])
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--trace-durability", action="store_true")
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    if not Path(binary).is_file():
        raise SystemExit(f"Patchwork binary does not exist: {binary}")
    measurements: list[dict[str, object]] = []
    for materialization_workers in args.materialization_workers:
        for parallelism in args.parallelism:
            trials = []
            for trial in range(args.runs):
                with tempfile.TemporaryDirectory(prefix="patchwork-parallel-") as temporary:
                    root = Path(temporary) / f"repo-{materialization_workers}-{parallelism}-{trial}"
                    root.mkdir()
                    prepare(binary, root, args.files, args.bytes_per_file)
                    trials.append(measure(binary, root, parallelism, materialization_workers, args.trace_durability))
            walls = [float(trial["wall_seconds"]) for trial in trials]
            cpus = [float(trial["aggregate_child_cpu_seconds"]) for trial in trials if trial["aggregate_child_cpu_seconds"] is not None]
            rss = [float(trial["max_child_peak_rss_kib"]) for trial in trials if trial["max_child_peak_rss_kib"] is not None]
            measurements.append({
                "materialization_workers": materialization_workers,
                "parallelism": parallelism,
                "trials": trials,
                "median_wall_seconds": statistics.median(walls),
                "median_aggregate_child_cpu_seconds": statistics.median(cpus) if cpus else None,
                "median_max_child_peak_rss_kib": statistics.median(rss) if rss else None,
                "median_worklooms_per_second": parallelism / statistics.median(walls),
            })
    report = {
        "schema_version": 1,
        "binary": binary,
        "files": args.files,
        "bytes_per_file": args.bytes_per_file,
        "materialization_workers": args.materialization_workers,
        "runs": args.runs,
        "trace_durability": args.trace_durability,
        "results": measurements,
    }
    rendered = json.dumps(report, indent=2)
    if args.json_out:
        args.json_out.write_text(rendered + "\n")
    print(rendered)


if __name__ == "__main__":
    main()
