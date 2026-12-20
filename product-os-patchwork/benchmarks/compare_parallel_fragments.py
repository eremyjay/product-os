#!/usr/bin/env python3
"""Compare parallel file inclusion with whole-file and fragment swatches."""

from __future__ import annotations

import argparse
import hashlib
import json
import statistics
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from compare_parallel_records import parse_parallelism, run_parallel
from compare_with_git import executable, storage_usage, warm_files


def invoke(binary: str, args: list[str], cwd: Path) -> str:
    result = subprocess.run([binary, *args], cwd=cwd, capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {binary} {' '.join(args)}\n{result.stderr}"
        )
    return result.stdout


def prepare_files(root: Path, files: int, bytes_per_file: int) -> list[str]:
    base = hashlib.shake_256(b"patchwork-parallel-fragment-corpus-v1").digest(
        bytes_per_file
    )
    paths: list[str] = []
    for index in range(files):
        payload = bytearray(base)
        offset = ((index + 1) * 8191) % max(1, bytes_per_file - 64)
        payload[offset : offset + 64] = bytes(
            value ^ 0xFF for value in payload[offset : offset + 64]
        )
        relative = f"payloads/item-{index:04}.bin"
        destination = root / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(payload)
        paths.append(relative)
    return paths


def measure(
    binary: str,
    parent: Path,
    files: int,
    bytes_per_file: int,
    parallelism: int,
    fragment_storage: bool,
) -> dict[str, Any]:
    root = parent / "repository"
    root.mkdir()
    paths = prepare_files(root, files, bytes_per_file)
    invoke(binary, ["init"], root)
    environment = None
    if fragment_storage:
        import os

        environment = os.environ.copy()
        environment["PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE"] = "1"
    else:
        import os

        environment = os.environ.copy()
        environment.pop("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE", None)

    commands: list[tuple[str, list[str], Path, dict[str, str] | None]] = [
        (binary, ["include", relative], root, environment) for relative in paths
    ]
    warm_files((root,))
    batches: list[dict[str, Any]] = []
    for start in range(0, len(commands), parallelism):
        batches.append(run_parallel(commands[start : start + parallelism]))

    status = json.loads(invoke(binary, ["status", "--json"], root))
    if len(status.get("pending", [])) != files:
        raise RuntimeError(
            f"expected {files} included paths, found {len(status.get('pending', []))}"
        )
    invoke(binary, ["record", "-m", "parallel fragment profile"], root)
    invoke(binary, ["verify"], root)
    return {
        "fragment_storage": fragment_storage,
        "parallelism": parallelism,
        "batch_wall_seconds": sum(batch["total_wall_seconds"] for batch in batches),
        "longest_batch_wall_seconds": max(
            batch["total_wall_seconds"] for batch in batches
        ),
        "child_cpu_seconds_sum": sum(
            batch["child_cpu_seconds_sum"] for batch in batches
        ),
        "max_child_peak_rss_kib": max(
            batch["max_child_peak_rss_kib"] for batch in batches
        ),
        "batches": batches,
        "storage": storage_usage([root / ".patchwork"]),
    }


def summarize(pairs: list[dict[str, Any]], parallelism: list[int]) -> dict[str, Any]:
    summary: dict[str, Any] = {}
    for level in parallelism:
        selected = [pair for pair in pairs if pair["parallelism"] == level]
        summary[str(level)] = {}
        for mode in ("current", "fragment"):
            key = f"{mode}_batch_wall_seconds"
            values = [pair[mode]["batch_wall_seconds"] for pair in selected]
            summary[str(level)][key] = statistics.median(values)
        current_items = [pair["current"] for pair in selected]
        fragment_items = [pair["fragment"] for pair in selected]
        paired_wall_ratios = [
            pair["fragment"]["batch_wall_seconds"] / pair["current"]["batch_wall_seconds"]
            for pair in selected
        ]
        paired_cpu_ratios = [
            pair["fragment"]["child_cpu_seconds_sum"] / pair["current"]["child_cpu_seconds_sum"]
            for pair in selected
        ]
        paired_storage_ratios = [
            pair["fragment"]["storage"]["logical_bytes"]
            / pair["current"]["storage"]["logical_bytes"]
            for pair in selected
        ]
        summary[str(level)].update({
            "fragment_over_current_wall_ratio": statistics.median(paired_wall_ratios),
            "fragment_over_current_wall_ratio_p95": percentile(paired_wall_ratios, 0.95),
            "current_child_cpu_seconds": statistics.median(
                item["child_cpu_seconds_sum"] for item in current_items
            ),
            "fragment_child_cpu_seconds": statistics.median(
                item["child_cpu_seconds_sum"] for item in fragment_items
            ),
            "fragment_over_current_cpu_ratio": statistics.median(paired_cpu_ratios),
            "fragment_over_current_cpu_ratio_p95": percentile(paired_cpu_ratios, 0.95),
            "current_max_child_peak_rss_kib": statistics.median(
                item["max_child_peak_rss_kib"] for item in current_items
            ),
            "fragment_max_child_peak_rss_kib": statistics.median(
                item["max_child_peak_rss_kib"] for item in fragment_items
            ),
            "fragment_over_current_primary_logical_bytes": statistics.median(paired_storage_ratios),
        })
    return summary


def percentile(values: list[float], fraction: float) -> float:
    ordered = sorted(values)
    position = max(1, int(len(ordered) * fraction + 0.999999)) - 1
    return ordered[position]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--parallelism", type=parse_parallelism, default=parse_parallelism("1,2,4,8"))
    parser.add_argument("--files", type=int, default=8)
    parser.add_argument("--bytes-per-file", type=int, default=1024 * 1024)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.runs < 1 or args.files < 1 or args.bytes_per_file < 1:
        parser.error("runs, files, and bytes-per-file must be positive")
    if any(args.files % level for level in args.parallelism):
        parser.error("files must be divisible by each parallelism level")
    binary = executable(args.patchwork, "Patchwork")
    pairs: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="patchwork-parallel-fragment-profile-") as temporary:
        temporary_root = Path(temporary)
        for run in range(args.runs):
            for level in args.parallelism:
                order = ("fragment", "current") if (run + level) % 2 == 0 else ("current", "fragment")
                measured: dict[str, Any] = {}
                for mode in order:
                    run_root = temporary_root / f"run-{run + 1}-parallel-{level}-{mode}"
                    run_root.mkdir()
                    measured[mode] = measure(
                        binary,
                        run_root,
                        args.files,
                        args.bytes_per_file,
                        level,
                        mode == "fragment",
                    )
                pairs.append({"run": run + 1, "parallelism": level, **measured})

    report = {
        "schema_version": 1,
        "benchmark": "patchwork-parallel-fragment-includes",
        "configuration": {
            "runs": args.runs,
            "parallelism": args.parallelism,
            "files": args.files,
            "bytes_per_file": args.bytes_per_file,
        },
        "method": "Each variant uses a fresh repository with related high-entropy files. All paths are included exactly once; concurrency levels divide the paths into concurrent batches. Variant order alternates. The recorded repository is verified before storage measurement.",
        "summary": summarize(pairs, args.parallelism),
        "pairs": pairs,
        "limitations": [
            "This measures concurrent include publication, not Workloom materialization or remote transfer.",
            "Cache residency and host load remain uncontrolled; process-group memory is not summed from per-child peak RSS.",
            "Small run counts are exploratory and do not establish platform-independent scaling.",
        ],
    }
    rendered = json.dumps(report, indent=2, sort_keys=True)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered + "\n")
    print(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
