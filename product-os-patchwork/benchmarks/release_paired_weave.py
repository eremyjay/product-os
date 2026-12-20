#!/usr/bin/env python3
"""Paired baseline/candidate measurements for deterministic Patchwork weaves."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import platform
import statistics
import tempfile
from pathlib import Path
from typing import Any

from content_shape_profile import invoke
from weave_resource_profile import measure


def summary(values: list[float]) -> dict[str, float]:
    ordered = sorted(values)
    return {
        "median": statistics.median(ordered),
        "nearest_rank_p95": ordered[math.ceil(0.95 * len(ordered)) - 1],
        "min": ordered[0],
        "max": ordered[-1],
    }


def trial(binary: Path, files: int, size: int, seed: int) -> dict[str, Any]:
    """Build, weave, verify and measure one fresh repository."""
    with tempfile.TemporaryDirectory(prefix="patchwork-release-weave-") as temporary:
        root = Path(temporary) / "repository"
        root.mkdir()
        paths = [f"src/module-{index:05}.txt" for index in range(files)]
        for index, relative in enumerate(paths):
            # Stable varied text keeps each input identifiable while giving
            # weave realistic multi-line files at the requested size.
            line = f"seed={seed} module={index:05} value={index * 7919}\n".encode()
            payload = (line * (size // len(line) + 1))[:size]
            destination = root / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(payload)

        invoke(str(binary), root, "init")
        invoke(str(binary), root, "include", *paths)
        invoke(str(binary), root, "record", "-m", "release weave baseline")
        invoke(str(binary), root, "thread", "create", "left")
        invoke(str(binary), root, "thread", "create", "right")

        left_paths = paths[::2]
        invoke(str(binary), root, "thread", "activate", "left")
        for relative in left_paths:
            path = root / relative
            path.write_bytes(path.read_bytes() + b"left branch edit\n")
        invoke(str(binary), root, "include", *left_paths)
        invoke(str(binary), root, "record", "-m", "left branch changes")

        right_paths = paths[1::2]
        invoke(str(binary), root, "thread", "activate", "right")
        for relative in right_paths:
            path = root / relative
            path.write_bytes(path.read_bytes() + b"right branch edit\n")
        invoke(str(binary), root, "include", *right_paths)
        invoke(str(binary), root, "record", "-m", "right branch changes")
        invoke(str(binary), root, "thread", "activate", "left")

        preview_value = json.loads(
            invoke(str(binary), root, "weave", "preview", "--from-thread", "right", "--json")
        )
        if preview_value.get("ready") is not True:
            raise RuntimeError(f"weave fixture unexpectedly conflicts: {preview_value}")
        preview = measure(
            str(binary), root, "weave", "preview", "--from-thread", "right", "--json"
        )
        apply = measure(str(binary), root, "weave", "--from-thread", "right", "--json")

        for index, relative in enumerate(paths):
            suffix = b"left branch edit\n" if index % 2 == 0 else b"right branch edit\n"
            if not (root / relative).read_bytes().endswith(suffix):
                raise RuntimeError(f"woven file differs from expected output: {relative}")
        invoke(str(binary), root, "verify")
        return {"preview": preview, "apply": apply, "verified": True}


def load_report(path: Path, binary: Path, workload: dict[str, Any]) -> dict[str, Any]:
    report = json.loads(path.read_text())
    if report.get("workload") != workload:
        raise RuntimeError(f"resume report has a different workload: {path}")
    expected = hashlib.sha256(binary.read_bytes()).hexdigest()
    if report.get("binary_sha256") != expected:
        raise RuntimeError(f"resume report has a different binary hash: {path}")
    if report.get("verified") is not True:
        raise RuntimeError(f"resume report is not verified: {path}")
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--baseline-revision", required=True)
    parser.add_argument("--files", type=int, default=1000)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=20261027)
    parser.add_argument("--report-dir", required=True, type=Path)
    parser.add_argument("--json-out", required=True, type=Path)
    args = parser.parse_args()
    if args.pairs < 20:
        parser.error("release acceptance requires at least 20 alternating pairs")
    if args.files < 2 or args.bytes_per_file < 1:
        parser.error("--files must be at least 2 and --bytes-per-file must be positive")

    binaries = {"baseline": args.baseline.resolve(), "candidate": args.candidate.resolve()}
    for binary in binaries.values():
        if not binary.is_file() or not binary.stat().st_mode & 0o111:
            parser.error(f"binary must exist and be executable: {binary}")

    args.report_dir.mkdir(parents=True, exist_ok=True)
    workload = {
        "files": args.files,
        "bytes_per_file": args.bytes_per_file,
        "seed": args.seed,
        "left_edit_paths": (args.files + 1) // 2,
        "right_edit_paths": args.files // 2,
        "edit_shape": "disjoint alternating paths with appended text edits",
        "swatch_policy": "raw",
    }
    # Raw is the first-release policy. Older baseline binaries ignore this
    # setting; newer binaries honor it for equivalent benchmark writes.
    environment = os.environ.copy()
    environment["PATCHWORK_SWATCH_COMPRESSION"] = "off"
    os.environ.update(environment)

    pair_rows: list[dict[str, Any]] = []
    resumed_pairs: list[int] = []
    for pair in range(args.pairs):
        order = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
        results: dict[str, dict[str, Any]] = {}
        for label in order:
            path = args.report_dir / f"{pair:02}-{label}.json"
            if path.is_file():
                result = load_report(path, binaries[label], workload)
                resumed_pairs.append(pair + 1)
                results[label] = result["result"]
                continue
            result = trial(binaries[label], args.files, args.bytes_per_file, args.seed)
            report = {
                "schema_version": 1,
                "benchmark": "patchwork-release-paired-weave-trial",
                "binary_sha256": hashlib.sha256(binaries[label].read_bytes()).hexdigest(),
                "workload": workload,
                "verified": True,
                "result": result,
            }
            path.write_text(json.dumps(report, indent=2) + "\n")
            results[label] = result

        metrics: dict[str, dict[str, float]] = {}
        for operation in ("preview", "apply"):
            for metric in ("wall_ms", "child_cpu_ms", "peak_rss_kib"):
                metrics[f"{operation}_{metric}"] = {
                    label: float(results[label][operation][metric]) for label in binaries
                }
        ratios = {
            key: values["candidate"] / values["baseline"]
            for key, values in metrics.items()
            if not key.endswith("peak_rss_kib") and values["baseline"] > 0
        }
        pair_rows.append({"pair": pair + 1, "order": order, "metrics": metrics, "ratios": ratios})

    summary_rows: dict[str, Any] = {}
    for key in pair_rows[0]["metrics"]:
        summary_rows[key] = {
            label: summary([row["metrics"][key][label] for row in pair_rows])
            for label in binaries
        }
    ratio_summary: dict[str, Any] = {}
    for key in pair_rows[0]["ratios"]:
        values = [row["ratios"][key] for row in pair_rows]
        tail_ratio = (
            summary_rows[key]["candidate"]["nearest_rank_p95"]
            / summary_rows[key]["baseline"]["nearest_rank_p95"]
        )
        result = summary(values)
        result["candidate_to_baseline_p95_latency_ratio"] = tail_ratio
        result["within_1_25x_envelope"] = result["median"] <= 1.25 and tail_ratio <= 1.25
        ratio_summary[key] = result

    report = {
        "schema_version": 1,
        "benchmark": "patchwork-release-paired-weave",
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "baseline": {
            "revision": args.baseline_revision,
            "binary_sha256": hashlib.sha256(binaries["baseline"].read_bytes()).hexdigest(),
        },
        "candidate": {"binary_sha256": hashlib.sha256(binaries["candidate"].read_bytes()).hexdigest()},
        "workload": workload,
        "pairs": args.pairs,
        "order_alternates": True,
        "resumed_pairs": sorted(set(resumed_pairs)),
        "verified_exact_weave": True,
        "accepted_regression_ratio": 1.25,
        "summaries": summary_rows,
        "candidate_to_baseline_ratio": ratio_summary,
        "trials": pair_rows,
        "limitations": [
            "measures disjoint text edits only; conflict and binary weaves are not included",
            "peak RSS is per command and does not measure simultaneous aggregate memory",
            "weave output is verified but repository and Workloom storage are not measured",
        ],
    }
    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    args.json_out.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
