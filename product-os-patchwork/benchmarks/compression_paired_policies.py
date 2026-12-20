#!/usr/bin/env python3
"""Alternating paired raw-vs-Zstandard Patchwork workload measurement.

This measures a compression-policy change in the same binary. It does not
compare release commits or close the broader release workload budget.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import statistics
import subprocess
import tempfile
from pathlib import Path


def summary(values: list[float]) -> dict[str, float]:
    ordered = sorted(values)
    return {
        "median": statistics.median(ordered),
        "nearest_rank_p95": ordered[max(0, math.ceil(0.95 * len(ordered)) - 1)],
        "min": ordered[0],
        "max": ordered[-1],
    }


def run_cell(script: Path, binary: Path, output: Path, args: argparse.Namespace, pair: int, policy: str) -> dict:
    command = [
        "python3", str(script), "--patchwork", str(binary),
        "--files", str(args.files), "--profile", args.profile,
        "--bytes", str(args.bytes), "--changed-percent", str(args.changed_percent),
        "--edit-percent", str(args.edit_percent), "--policy", policy,
        "--runs", "1", "--seed", str(args.seed), "--json-out", str(output),
    ]
    if args.full_rewrite:
        command.append("--full-rewrite")
    subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
    return json.loads(output.read_text())


def flatten(report: dict) -> dict[str, float]:
    last = report["details"][-1]
    metrics = {
        "include_initial_wall_ms": last["initial_include"]["wall_ms"],
        "include_initial_cpu_ms": last["initial_include"]["child_cpu_ms"],
        "include_initial_peak_rss_kib": last["initial_include"]["peak_rss_kib"],
        "record_initial_wall_ms": last["baseline_record"]["wall_ms"],
        "record_initial_cpu_ms": last["baseline_record"]["child_cpu_ms"],
        "record_initial_peak_rss_kib": last["baseline_record"]["peak_rss_kib"],
        "workloom_wall_ms": last["newest_workloom_wall_ms"],
        "workloom_cpu_ms": last["newest_workloom_child_cpu_ms"],
        "workloom_peak_rss_kib": last["newest_workloom_peak_rss_kib"],
        "logical_repository_bytes": last["logical_repository_bytes"],
        "allocated_block_bytes_estimate": last["allocated_block_bytes_estimate"],
    }
    for row in report["details"]:
        revision = row["revision"]
        for operation in ("include", "record"):
            for field in ("wall_ms", "child_cpu_ms", "peak_rss_kib"):
                metrics[f"{operation}_r{revision}_{field}"] = row[f"{operation}_{field}"]
    return metrics


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", required=True, type=Path)
    parser.add_argument("--files", type=int, default=1000)
    parser.add_argument("--profile", choices=("text", "mixed", "binary"), default="mixed")
    parser.add_argument("--bytes", type=int, default=4096)
    parser.add_argument("--changed-percent", type=float, default=1)
    parser.add_argument("--edit-percent", type=float, default=1)
    parser.add_argument("--full-rewrite", action="store_true")
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=20261025)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.pairs < 20:
        parser.error("acceptance runs require at least 20 paired trials")
    binary = args.patchwork.resolve()
    script = Path(__file__).with_name("compression_change_workload.py")
    trials = []
    with tempfile.TemporaryDirectory(prefix="patchwork-paired-compression-") as temporary:
        temporary_path = Path(temporary)
        for pair in range(args.pairs):
            order = ("raw", "full") if pair % 2 == 0 else ("full", "raw")
            pair_result = {"pair": pair, "order": order, "policies": {}}
            for policy in order:
                report = run_cell(
                    script, binary, temporary_path / f"{pair}-{policy}.json", args, pair, policy
                )
                pair_result["policies"][policy] = flatten(report)
                final = report["details"][-1]
                if not final.get("verified") or not final.get("exact_materialization"):
                    raise RuntimeError(f"{policy} policy pair {pair} did not verify/materialize exactly")
            trials.append(pair_result)

    metric_names = sorted(trials[0]["policies"]["raw"])
    summaries = {}
    for metric in metric_names:
        baseline = [trial["policies"]["raw"][metric] for trial in trials]
        candidate = [trial["policies"]["full"][metric] for trial in trials]
        ratios = [new / old if old else 0.0 for old, new in zip(baseline, candidate)]
        summaries[metric] = {
            "raw": summary(baseline),
            "full_zstandard": summary(candidate),
            "candidate_to_baseline_ratio": summary(ratios),
        }
    result = {
        "schema_version": 1,
        "benchmark": "patchwork-paired-raw-vs-full-zstandard-policy",
        "scope": "single binary, generated workload, codec-policy comparison only",
        "workload": {
            "files": args.files, "profile": args.profile, "bytes_per_file": args.bytes,
            "changed_percent": args.changed_percent, "edit_percent": args.edit_percent,
            "full_rewrite": args.full_rewrite, "seed": args.seed, "pairs": args.pairs,
        },
        "order": "alternating within matched fresh-repository pairs",
        "metric_units": {"wall_time": "ms", "cpu": "ms", "rss": "KiB", "storage": "bytes; allocated blocks estimated using st_blocks*512"},
        "acceptance_note": "This cell does not cover weave, bundles, checks, concurrent Worklooms, remote transfer, or a clean release commit.",
        "summaries": summaries,
        "trials": trials,
    }
    text = json.dumps(result, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(text)
    print(text, end="")


if __name__ == "__main__":
    main()
