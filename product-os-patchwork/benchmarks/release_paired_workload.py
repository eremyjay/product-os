#!/usr/bin/env python3
"""Paired committed-baseline versus release-candidate workload measurement.

Both binaries receive identical deterministic input parameters in fresh
repositories. Execution order alternates within each pair. The underlying cell
also verifies every resulting repository and checks exact Workloom bytes.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import platform
import statistics
import subprocess
import tempfile
from contextlib import nullcontext
from pathlib import Path
from typing import Any


def summary(values: list[float]) -> dict[str, float]:
    ordered = sorted(values)
    return {
        "median": statistics.median(ordered),
        "nearest_rank_p95": ordered[math.ceil(0.95 * len(ordered)) - 1],
        "min": ordered[0],
        "max": ordered[-1],
    }


def metric_values(report: dict[str, Any]) -> dict[str, float]:
    last = report["details"][-1]
    values = {
        "initial_include_wall_ms": last["initial_include"]["wall_ms"],
        "initial_include_child_cpu_ms": last["initial_include"]["child_cpu_ms"],
        "initial_include_peak_rss_kib": last["initial_include"]["peak_rss_kib"],
        "initial_record_wall_ms": last["baseline_record"]["wall_ms"],
        "initial_record_child_cpu_ms": last["baseline_record"]["child_cpu_ms"],
        "initial_record_peak_rss_kib": last["baseline_record"]["peak_rss_kib"],
        "workloom_wall_ms": last["newest_workloom_wall_ms"],
        "workloom_child_cpu_ms": last["newest_workloom_child_cpu_ms"],
        "workloom_peak_rss_kib": last["newest_workloom_peak_rss_kib"],
        "logical_repository_bytes": last["logical_repository_bytes"],
        "allocated_block_bytes_estimate": last["allocated_block_bytes_estimate"],
    }
    for row in report["details"]:
        revision = row["revision"]
        for operation in ("include", "record"):
            for source, suffix in (
                ("wall_ms", "wall_ms"),
                ("child_cpu_ms", "child_cpu_ms"),
                ("peak_rss_kib", "peak_rss_kib"),
            ):
                values[f"{operation}_r{revision}_{suffix}"] = row[
                    f"{operation}_{source}"
                ]
    return values


def run_binary(
    script: Path,
    binary: Path,
    output: Path,
    args: argparse.Namespace,
    pair: int,
    label: str,
) -> dict[str, Any]:
    command = [
        "python3",
        str(script),
        "--patchwork",
        str(binary),
        "--files",
        str(args.files),
        "--profile",
        args.profile,
        "--bytes",
        str(args.bytes),
        "--changed-percent",
        str(args.changed_percent),
        "--edit-percent",
        str(args.edit_percent),
        "--policy",
        "raw",
        "--runs",
        "1",
        "--seed",
        str(args.seed),
        "--json-out",
        str(output),
    ]
    if args.full_rewrite:
        command.append("--full-rewrite")
    try:
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
    except subprocess.CalledProcessError as error:
        raise RuntimeError(
            f"{label} failed in pair {pair + 1} with exit code {error.returncode}"
        ) from error
    report = json.loads(output.read_text())
    if not all(
        row.get("verified") and row.get("exact_materialization")
        for row in report["details"]
        if row["revision"] == 5
    ):
        raise RuntimeError(f"{label} failed verification in pair {pair + 1}")
    return report


def load_existing_binary_report(
    output: Path,
    binary: Path,
    args: argparse.Namespace,
    pair: int,
    label: str,
) -> dict[str, Any]:
    """Load a completed per-binary trial from a resumable output directory."""
    try:
        report = json.loads(output.read_text())
    except (OSError, json.JSONDecodeError) as error:
        raise RuntimeError(
            f"cannot resume {label} report for pair {pair + 1}: {error}"
        ) from error

    workload = report.get("workload", {})
    expected_workload = {
        "files": args.files,
        "profile": args.profile,
        "bytes_per_file": args.bytes,
        "changed_percent": args.changed_percent,
        "edit_percent": args.edit_percent,
        "full_rewrite": args.full_rewrite,
        "revisions": 5,
        "seed": args.seed,
    }
    mismatched = {
        name: (workload.get(name), expected)
        for name, expected in expected_workload.items()
        if workload.get(name) != expected
    }
    if mismatched:
        raise RuntimeError(
            f"{label} report for pair {pair + 1} has a different workload: {mismatched}"
        )

    expected_sha256 = hashlib.sha256(binary.read_bytes()).hexdigest()
    observed_sha256 = report.get("build", {}).get("binary_sha256")
    if observed_sha256 != expected_sha256:
        raise RuntimeError(
            f"{label} report for pair {pair + 1} used binary {observed_sha256}, "
            f"expected {expected_sha256}"
        )
    if report.get("policy") != "raw":
        raise RuntimeError(f"{label} report for pair {pair + 1} did not use raw writes")
    details = report.get("details", [])
    if [row.get("revision") for row in details] != [1, 2, 3, 4, 5]:
        raise RuntimeError(f"{label} report for pair {pair + 1} is missing revisions")
    final_revision = details[-1]
    if not final_revision.get("verified") or not final_revision.get("exact_materialization"):
        raise RuntimeError(
            f"{label} report for pair {pair + 1} lacks exact Workloom verification"
        )
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--baseline-revision", required=True)
    parser.add_argument("--files", type=int, default=1000)
    parser.add_argument("--profile", choices=("text", "mixed", "binary"), default="mixed")
    parser.add_argument("--bytes", type=int, default=4096)
    parser.add_argument("--changed-percent", type=float, default=10)
    parser.add_argument("--edit-percent", type=float, default=1)
    parser.add_argument("--full-rewrite", action="store_true")
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=20261026)
    parser.add_argument("--json-out", type=Path)
    parser.add_argument(
        "--resume-dir",
        type=Path,
        help="reuse and validate completed per-binary reports in this directory",
    )
    args = parser.parse_args()
    if args.pairs < 20:
        parser.error("release acceptance requires at least 20 alternating pairs")
    baseline = args.baseline.resolve()
    candidate = args.candidate.resolve()
    if not baseline.is_file() or not candidate.is_file():
        parser.error("baseline and candidate must be existing executable files")
    for binary in (baseline, candidate):
        if not binary.stat().st_mode & 0o111:
            parser.error(f"binary is not executable: {binary}")

    cell_script = Path(__file__).with_name("compression_change_workload.py")
    trials: list[dict[str, Any]] = []
    if args.resume_dir:
        output_root = args.resume_dir.resolve()
        output_root.mkdir(parents=True, exist_ok=True)
        temporary_context = nullcontext(output_root)
    else:
        temporary_context = tempfile.TemporaryDirectory(
            prefix="patchwork-release-paired-"
        )
    resumed_pairs: list[int] = []
    with temporary_context as temporary:
        output_root = Path(temporary)
        for pair in range(args.pairs):
            order = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
            binaries = {"baseline": baseline, "candidate": candidate}
            reports: dict[str, dict[str, Any]] = {}
            for label in order:
                report_path = output_root / f"{pair:02}-{label}.json"
                if report_path.is_file():
                    report = load_existing_binary_report(
                        report_path, binaries[label], args, pair, label
                    )
                    if pair + 1 not in resumed_pairs:
                        resumed_pairs.append(pair + 1)
                else:
                    report = run_binary(
                        cell_script,
                        binaries[label],
                        report_path,
                        args,
                        pair,
                        label,
                    )
                reports[label] = report
            baseline_metrics = metric_values(reports["baseline"])
            candidate_metrics = metric_values(reports["candidate"])
            ratios = {
                key: candidate_metrics[key] / baseline_metrics[key]
                for key in candidate_metrics
                if key.endswith(("wall_ms", "child_cpu_ms"))
                and baseline_metrics[key] > 0
            }
            trials.append(
                {
                    "pair": pair + 1,
                    "order": order,
                    "baseline": baseline_metrics,
                    "candidate": candidate_metrics,
                    "candidate_to_baseline_ratio": ratios,
                }
            )

    names = sorted(trials[0]["baseline"])
    summaries: dict[str, Any] = {"baseline": {}, "candidate": {}, "candidate_to_baseline_ratio": {}}
    for name in names:
        summaries["baseline"][name] = summary([trial["baseline"][name] for trial in trials])
        summaries["candidate"][name] = summary([trial["candidate"][name] for trial in trials])
    ratio_names = sorted(trials[0]["candidate_to_baseline_ratio"])
    for name in ratio_names:
        ratio_summary = summary(
            [trial["candidate_to_baseline_ratio"][name] for trial in trials]
        )
        baseline_p95 = summaries["baseline"][name]["nearest_rank_p95"]
        candidate_p95 = summaries["candidate"][name]["nearest_rank_p95"]
        p95_latency_ratio = candidate_p95 / baseline_p95 if baseline_p95 > 0 else 0.0
        ratio_summary["candidate_to_baseline_nearest_rank_p95_latency_ratio"] = (
            p95_latency_ratio
        )
        summaries["candidate_to_baseline_ratio"][name] = ratio_summary
        ratio_summary["within_1_25x_envelope"] = (
            ratio_summary["median"] <= 1.25 and p95_latency_ratio <= 1.25
        )

    report = {
        "schema_version": 1,
        "benchmark": "patchwork-release-paired-workload",
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "baseline": {
            "revision": args.baseline_revision,
            "binary": str(baseline),
            "sha256": hashlib.sha256(baseline.read_bytes()).hexdigest(),
        },
        "candidate": {
            "binary": str(candidate),
            "sha256": hashlib.sha256(candidate.read_bytes()).hexdigest(),
        },
        "workload": {
            "files": args.files,
            "profile": args.profile,
            "bytes_per_file": args.bytes,
            "changed_percent": args.changed_percent,
            "edit_percent": args.edit_percent,
            "full_rewrite": args.full_rewrite,
            "revisions": 5,
            "seed": args.seed,
            "writer_policy": "raw for both binaries when supported by environment setting",
        },
        "pairs": args.pairs,
        "order_alternates": True,
        "resumed_pairs": resumed_pairs,
        "verified_exact_materialization": True,
        "accepted_regression_ratio": 1.25,
        "acceptance_method": (
            "median of paired candidate/baseline ratios and candidate nearest-rank p95 "
            "latency divided by baseline nearest-rank p95 latency; nearest-rank p95 of "
            "paired ratios is reported separately as a diagnostic"
        ),
        "summaries": summaries,
        "trials": trials,
        "limitations": [
            "covers include, record, Workloom materialization, and repository logical/allocated storage only",
            "baseline is the named committed source revision and may use a different persisted codec policy",
            "weave, bundles, local checks, concurrency, and remote transfer require separate paired cells",
            "allocated-block estimates do not identify APFS shared extents",
        ],
    }
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
