#!/usr/bin/env python3
"""Reproducible Patchwork raw/selective/full compression change workload.

Run one independently repeatable cell, for example:
  python3 compression_change_workload.py --patchwork target/release/pw \
    --files 1000 --profile mixed --bytes 4096 --changed-percent 10 \
    --edit-percent 1 --policy raw --runs 3 --json-out results/cell.json
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import random
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

def content(seed: int, size: int, profile: str) -> bytes:
    rng = random.Random(seed)
    if profile == "binary":
        return rng.randbytes(size)
    prefix = f"// deterministic source unit {seed}\n".encode()
    pattern = (prefix + b"pub fn workload() { /* repeatable source */ }\n")
    if profile == "mixed" and seed % 2:
        return rng.randbytes(size)
    return (pattern * (size // len(pattern) + 1))[:size]


def invoke(binary: str, root: Path, *args: str, env: dict[str, str] | None = None,
           capture_stdout: bool = False) -> dict:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("per-process CPU/RSS measurement requires POSIX wait4")
    child_env = os.environ.copy() if env is None else env.copy()
    child_env["PATCHWORK_BENCHMARK_COMPRESSION_METRICS"] = "on"
    with tempfile.TemporaryFile() as stderr_file, tempfile.TemporaryFile() as stdout_file:
        started = time.perf_counter()
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(root)
                with open(os.devnull, "wb") as sink:
                    os.dup2(stdout_file.fileno() if capture_stdout else sink.fileno(), 1)
                os.dup2(stderr_file.fileno(), 2)
                os.execve(binary, [binary, *args], child_env)
            except BaseException as error:
                os.write(2, f"command launch failed: {error}\n".encode())
                os._exit(127)
        _, status, usage = os.wait4(pid, 0)
        wall_ms = (time.perf_counter() - started) * 1000
        code = os.waitstatus_to_exitcode(status)
        stderr_file.seek(0)
        stderr = stderr_file.read().decode(errors="replace")
        stdout_file.seek(0)
        stdout = stdout_file.read().decode(errors="replace") if capture_stdout else ""
    if code:
        raise RuntimeError(f"pw {' '.join(args)} failed: {stderr}")
    rss_kib = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
    match = re.search(r"patchwork_compression_metrics (.*)", stderr)
    counters = {}
    if match:
        counters = {key: int(value) for key, value in re.findall(r"(\w+)=(\d+)", match.group(1))}
    return {"wall_ms": wall_ms, "child_cpu_ms": (usage.ru_utime + usage.ru_stime) * 1000,
            "peak_rss_kib": rss_kib, "compression_metrics": counters, "stdout": stdout}


def logical_bytes(root: Path) -> int:
    storage_root = root / ".patchwork"
    return sum(p.stat().st_size for p in storage_root.rglob("*") if p.is_file())


def tree_logical_bytes(root: Path) -> int:
    return sum(
        path.stat().st_size
        for path in root.rglob("*")
        if path.is_file() and not path.is_symlink()
    )


def allocated_bytes_estimate(root: Path) -> int | None:
    if not hasattr(os.stat_result, "st_blocks"):
        return None
    storage_root = root / ".patchwork"
    return sum(p.stat().st_blocks * 512 for p in storage_root.rglob("*") if p.is_file())


def filesystem_type(path: Path) -> str | None:
    if sys.platform == "darwin":
        df = subprocess.run(["df", "-P", str(path)], capture_output=True, text=True)
        if df.returncode:
            return None
        mountpoint = df.stdout.splitlines()[-1].split()[-1]
        mounted = subprocess.run(["mount"], capture_output=True, text=True)
        for line in mounted.stdout.splitlines():
            marker = f" on {mountpoint} ("
            if marker in line:
                return line.split(marker, 1)[1].split(",", 1)[0]
        return None
    command = ["stat", "-f", "-c", "%T", str(path)]
    try:
        result = subprocess.run(command, capture_output=True, text=True, check=True)
    except (OSError, subprocess.CalledProcessError):
        return None
    return result.stdout.strip()


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--patchwork", required=True)
    ap.add_argument("--files", type=int, default=1000)
    ap.add_argument("--profile", choices=("text", "mixed", "binary"), default="mixed")
    ap.add_argument("--bytes", type=int, default=4096)
    ap.add_argument("--changed-percent", type=float, default=1)
    ap.add_argument("--edit-percent", type=float, default=1, help="fractional bytes replaced per changed file")
    ap.add_argument("--edit-bytes", type=int, help="override edit size per file (for the 64-byte edit case)")
    ap.add_argument("--full-rewrite", action="store_true")
    ap.add_argument("--policy", choices=("raw", "selective", "full"), required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--seed", type=int, default=73191)
    ap.add_argument("--json-out", type=Path)
    a = ap.parse_args()
    binary = str(Path(a.patchwork).resolve())
    if not Path(binary).is_file():
        ap.error(f"Patchwork binary does not exist: {binary}")
    if a.edit_bytes is not None and not 1 <= a.edit_bytes <= a.bytes:
        ap.error("--edit-bytes must be between 1 and --bytes")
    rows = []
    for trial in range(a.runs):
        trial_metrics: dict[str, int] = {}
        with tempfile.TemporaryDirectory(prefix="patchwork-compression-cell-") as temp:
            root = Path(temp) / "repo"
            root.mkdir()
            paths = []
            originals = []
            for i in range(a.files):
                rel = Path("src") / f"unit-{i:06}.dat"
                data = content(a.seed + i, a.bytes, a.profile)
                destination = root / rel
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes(data)
                paths.append(rel.as_posix())
                originals.append(data)
            unique_history_contents = {
                hashlib.sha256(data).digest(): len(data) for data in originals
            }
            invoke(binary, root, "init")
            env = os.environ.copy()
            for key in ("PATCHWORK_SWATCH_COMPRESSION",
                        "PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION",
                        "PATCHWORK_BENCHMARK_FULL_SWATCH_COMPRESSION",
                        "PATCHWORK_EXPERIMENTAL_SWATCH_PACK_THRESHOLD_BYTES",
                        "PATCHWORK_EXPERIMENTAL_SWATCH_SHARD_WIDTH",
                        "PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE"):
                env.pop(key, None)
            if a.policy == "raw":
                env["PATCHWORK_SWATCH_COMPRESSION"] = "off"
            elif a.policy == "selective":
                env["PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION"] = "on"
            elif a.policy == "full":
                env["PATCHWORK_BENCHMARK_FULL_SWATCH_COMPRESSION"] = "on"
            initial_include = invoke(binary, root, "include", *paths, env=env)
            baseline_record = invoke(binary, root, "record", "-m", "baseline", env=env)
            for operation in (initial_include, baseline_record):
                for key, value in operation["compression_metrics"].items():
                    trial_metrics[key] = trial_metrics.get(key, 0) + value
            baseline_bytes = logical_bytes(root)
            baseline_allocated = allocated_bytes_estimate(root)
            previous_bytes = baseline_bytes
            changed_n = max(1, round(a.files * a.changed_percent / 100))
            changed = list(range(a.files))[:changed_n]
            changed_paths = [paths[i] for i in changed]
            edit_bytes = a.bytes if a.full_rewrite else (
                a.edit_bytes if a.edit_bytes is not None else max(1, round(a.bytes * a.edit_percent / 100))
            )
            for revision in range(1, 6):
                for i in changed:
                    old = bytearray(originals[i])
                    start = ((i * 7919 + revision * 104729) % max(1, a.bytes - edit_bytes + 1))
                    replacement = content(a.seed + i + revision * 1_000_003, edit_bytes, a.profile)
                    old[start:start + edit_bytes] = replacement
                    originals[i] = bytes(old)
                    unique_history_contents.setdefault(
                        hashlib.sha256(originals[i]).digest(), len(originals[i])
                    )
                    rel = root / "src" / f"unit-{i:06}.dat"
                    rel.write_bytes(old)
                inc = invoke(binary, root, "include", *changed_paths, env=env)
                rec = invoke(binary, root, "record", "-m", f"revision {revision}", env=env)
                for operation in (inc, rec):
                    for key, value in operation["compression_metrics"].items():
                        trial_metrics[key] = trial_metrics.get(key, 0) + value
                repository_bytes = logical_bytes(root)
                rows.append({"trial": trial, "revision": revision,
                             "include_wall_ms": inc["wall_ms"], "include_child_cpu_ms": inc["child_cpu_ms"],
                             "include_peak_rss_kib": inc["peak_rss_kib"],
                             "record_wall_ms": rec["wall_ms"], "record_child_cpu_ms": rec["child_cpu_ms"],
                             "record_peak_rss_kib": rec["peak_rss_kib"],
                             "logical_repository_bytes": repository_bytes,
                             "logical_bytes_added": repository_bytes - previous_bytes,
                             "allocated_block_bytes_estimate": allocated_bytes_estimate(root)})
                previous_bytes = repository_bytes
            with tempfile.TemporaryDirectory(prefix="patchwork-compression-loom-") as loom_temp:
                loom_path = Path(loom_temp) / "materialized"
                loom = invoke(binary, root, "loom", "create", "--name", "compression-bench",
                              "--path", str(loom_path), env=env)
                for key, value in loom["compression_metrics"].items():
                    trial_metrics[key] = trial_metrics.get(key, 0) + value
                mismatches = [p for p, expected in zip(paths, originals)
                              if (loom_path / p).read_bytes() != expected]
                if mismatches:
                    raise RuntimeError(f"Workloom content mismatch: {mismatches[:3]}")
                tracked_head_tree_content_bytes = sum(map(len, originals))
                workloom_logical_bytes = tree_logical_bytes(loom_path)
                workloom_storage_ratio = (
                    workloom_logical_bytes / tracked_head_tree_content_bytes
                    if tracked_head_tree_content_bytes
                    else 0.0
                )
            verify = invoke(binary, root, "verify", env=env)
            for key, value in verify["compression_metrics"].items():
                trial_metrics[key] = trial_metrics.get(key, 0) + value
            rows[-1].update({"initial_include": initial_include, "baseline_record": baseline_record,
                             "baseline_logical_bytes": baseline_bytes,
                             "baseline_allocated_block_bytes_estimate": baseline_allocated,
                             "newest_workloom_wall_ms": loom["wall_ms"],
                             "newest_workloom_child_cpu_ms": loom["child_cpu_ms"],
                             "newest_workloom_peak_rss_kib": loom["peak_rss_kib"],
                             "tracked_head_tree_content_bytes": tracked_head_tree_content_bytes,
                             "workloom_logical_bytes": workloom_logical_bytes,
                             "workloom_storage_ratio": workloom_storage_ratio,
                             "unique_history_content_bytes": sum(unique_history_contents.values()),
                             "repository_storage_ratio": (
                                 logical_bytes(root) / sum(unique_history_contents.values())
                                 if unique_history_contents else 0.0
                             ),
                             "compression_counters": trial_metrics,
                             "verified": True, "exact_materialization": True})
    summary = {}
    for revision in range(1, 6):
        subset = [row for row in rows if row["revision"] == revision]
        summary[str(revision)] = {
            key: {"median": statistics.median(r[key] for r in subset),
                  "min": min(r[key] for r in subset), "max": max(r[key] for r in subset)}
            for key in ("logical_repository_bytes", "logical_bytes_added", "allocated_block_bytes_estimate",
                        "include_wall_ms", "include_child_cpu_ms", "include_peak_rss_kib",
                        "record_wall_ms", "record_child_cpu_ms", "record_peak_rss_kib")
        }
    last_rows = [row for row in rows if row["revision"] == 5]
    for title, source, keys in (
        ("workloom_creation", last_rows, ("newest_workloom_wall_ms", "newest_workloom_child_cpu_ms", "newest_workloom_peak_rss_kib")),
        ("baseline_include", last_rows, ("initial_include",)),
        ("baseline_record", last_rows, ("baseline_record",)),
    ):
        summary[title] = {}
        for key in keys:
            values = ([row[key] for row in source] if key not in ("initial_include", "baseline_record")
                      else [row[key]["wall_ms"] for row in source])
            summary[title][key] = {"median": statistics.median(values), "min": min(values), "max": max(values)}
    metric_keys = sorted({key for row in last_rows for key in row["compression_counters"]})
    summary["compression_counters"] = {
        key: {"median": statistics.median(row["compression_counters"].get(key, 0) for row in last_rows),
              "min": min(row["compression_counters"].get(key, 0) for row in last_rows),
              "max": max(row["compression_counters"].get(key, 0) for row in last_rows)}
        for key in metric_keys
    }
    report = {
        "schema_version": 1, "benchmark": "patchwork-compression-change-workload",
        "policy": a.policy, "compression_policy": {
            "codec": "Zstandard", "level": 1,
            "zstd_version": "1.5.7 (bundled zstd-sys)",
            "selected_environment": {
                "PATCHWORK_SWATCH_COMPRESSION": "off" if a.policy == "raw" else "default",
                "PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION": "on" if a.policy == "selective" else "off",
                "PATCHWORK_BENCHMARK_FULL_SWATCH_COMPRESSION": "on" if a.policy == "full" else "off",
            },
            "full_threshold": "store when compressed payload is smaller; single-swatch envelope overhead included",
            "selective_threshold": "16 KiB source minimum and 4 KiB minimum savings",
        },
        "workload": {"files": a.files, "profile": a.profile, "bytes_per_file": a.bytes,
                     "changed_percent": a.changed_percent, "edit_percent": a.edit_percent,
                     "edit_bytes": a.bytes if a.full_rewrite else (a.edit_bytes if a.edit_bytes is not None else max(1, round(a.bytes * a.edit_percent / 100))),
                     "full_rewrite": a.full_rewrite, "revisions": 5, "seed": a.seed},
        "host": {"platform": platform.platform(), "machine": platform.machine(),
                 "python": platform.python_version(), "filesystem": filesystem_type(Path(tempfile.gettempdir())),
                 "temporary_directory": str(Path(tempfile.gettempdir()))},
        "build": {"profile": "release", "cargo_flags": "--offline --release --bin pw",
                  "binary_sha256": hashlib.sha256(Path(binary).read_bytes()).hexdigest()},
        "resource_budget_targets": {
            "repository_storage_ratio_max": 1.5,
            "workloom_storage_ratio_max": 1.1,
        },
        "resource_budget_observations": {
            "repository_storage_ratio_median": statistics.median(
                row["repository_storage_ratio"] for row in last_rows
            ),
            "repository_storage_ratio_max": max(
                row["repository_storage_ratio"] for row in last_rows
            ),
            "workloom_storage_ratio_median": statistics.median(
                row["workloom_storage_ratio"] for row in last_rows
            ),
            "workloom_storage_ratio_max": max(
                row["workloom_storage_ratio"] for row in last_rows
            ),
            "within_targets": all(
                row["repository_storage_ratio"] <= 1.5
                and row["workloom_storage_ratio"] <= 1.1
                for row in last_rows
            ),
        },
        "runs": a.runs, "details": rows, "summary_by_revision": summary,
        "compression_counters_by_trial": [
            {"trial": row["trial"], **row["compression_counters"]}
            for row in rows if row["revision"] == 5
        ],
        "compression_counters": "per-process counters summed across include, record, Workloom creation, and verify in each trial",
        "limitations": ["logical bytes include repository metadata", "weave and bundle operations are not part of this cell",
                        "allocated bytes use st_blocks * 512 where available and are estimates, not unique or shared APFS extents"],
    }
    out = json.dumps(report, indent=2) + "\n"
    if a.json_out:
        a.json_out.parent.mkdir(parents=True, exist_ok=True)
        a.json_out.write_text(out)
    print(out, end="")


if __name__ == "__main__":
    main()
