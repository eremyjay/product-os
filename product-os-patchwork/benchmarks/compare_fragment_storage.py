#!/usr/bin/env python3
"""Compare current file swatches with experimental Patchwork fragments."""

from __future__ import annotations

import argparse
import json
import math
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any


BENCHMARK = Path(__file__).with_name("compare_with_git.py")
OPERATIONS = (
    "baseline-include",
    "baseline-record",
    "revision-include",
    "revision-record",
    "workloom-create",
    "status",
    "history",
)
METRICS = ("wall_seconds", "child_cpu_seconds", "peak_rss_kib")


def percentile(values: list[float], fraction: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(1, math.ceil(fraction * len(ordered))) - 1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--git", default="git")
    parser.add_argument("--files", type=int, default=5)
    parser.add_argument("--bytes-per-file", type=int, default=1024 * 1024)
    parser.add_argument("--revisions", type=int, default=4)
    parser.add_argument("--edited-files-per-revision", type=int, default=1)
    parser.add_argument("--worklooms", type=int, default=1)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--content-profile", choices=["mixed", "text", "binary"], default="binary")
    parser.add_argument(
        "--revision-change-mode",
        choices=["full-rewrite", "sparse-edit"],
        default="sparse-edit",
    )
    parser.add_argument("--json-out", type=Path, required=True)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("runs must be positive")

    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    pairs: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="patchwork-fragment-pairs-") as temporary:
        root = Path(temporary)
        for pair_index in range(args.runs):
            order = [True, False] if pair_index % 2 == 0 else [False, True]
            first_tool = "git" if pair_index % 2 == 0 else "patchwork"
            variants: dict[str, dict[str, Any]] = {}
            for fragment_storage in order:
                mode = "fragment" if fragment_storage else "current"
                report_path = root / f"pair-{pair_index + 1}-{mode}.json"
                command = [
                    sys.executable,
                    str(BENCHMARK),
                    "--patchwork",
                    args.patchwork,
                    "--git",
                    args.git,
                    "--files",
                    str(args.files),
                    "--bytes-per-file",
                    str(args.bytes_per_file),
                    "--revisions",
                    str(args.revisions),
                    "--edited-files-per-revision",
                    str(args.edited_files_per_revision),
                    "--worklooms",
                    str(args.worklooms),
                    "--runs",
                    "1",
                    "--first-tool",
                    first_tool,
                    "--content-profile",
                    args.content_profile,
                    "--revision-change-mode",
                    args.revision_change_mode,
                ]
                if fragment_storage:
                    command.append("--fragment-storage")
                command.extend(["--json-out", str(report_path)])
                subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
                variants[mode] = json.loads(report_path.read_text(encoding="utf-8"))
            ratios: dict[str, Any] = {}
            for operation in OPERATIONS:
                ratios[operation] = {}
                for metric in METRICS:
                    current = variants["current"]["summary"]["patchwork"].get(
                        operation, {}
                    ).get(f"median_{metric}")
                    fragment = variants["fragment"]["summary"]["patchwork"].get(
                        operation, {}
                    ).get(f"median_{metric}")
                    ratios[operation][metric] = (
                        fragment / current if current and fragment else None
                    )
            pairs.append(
                {
                    "pair": pair_index + 1,
                    "first_tool": first_tool,
                    "variant_order": ["fragment" if value else "current" for value in order],
                    "variants": variants,
                    "fragment_over_current": {
                        "operations": ratios,
                        "primary_logical_bytes": (
                            variants["fragment"]["storage_summary"]["patchwork"]
                            ["control_and_primary_working_directory"]["median_logical_bytes"]
                            / variants["current"]["storage_summary"]["patchwork"]
                            ["control_and_primary_working_directory"]["median_logical_bytes"]
                        ),
                        "primary_allocated_bytes_estimate": (
                            variants["fragment"]["storage_summary"]["patchwork"]
                            ["control_and_primary_working_directory"]
                            ["median_allocated_block_bytes_estimate"]
                            / variants["current"]["storage_summary"]["patchwork"]
                            ["control_and_primary_working_directory"]
                            ["median_allocated_block_bytes_estimate"]
                        ),
                    },
                }
            )

    summary: dict[str, Any] = {"operations": {}, "storage": {}}
    for operation in OPERATIONS:
        summary["operations"][operation] = {}
        for metric in METRICS:
            values = [
                pair["fragment_over_current"]["operations"][operation][metric]
                for pair in pairs
                if pair["fragment_over_current"]["operations"][operation][metric]
                is not None
            ]
            summary["operations"][operation][metric] = {
                "paired_median_fragment_over_current": statistics.median(values)
                if values
                else None,
                "paired_p95_fragment_over_current": percentile(values, 0.95),
                "pairs": len(values),
            }
    for metric in ("primary_logical_bytes", "primary_allocated_bytes_estimate"):
        values = [pair["fragment_over_current"][metric] for pair in pairs]
        summary["storage"][metric] = {
            "paired_median_fragment_over_current": statistics.median(values),
            "paired_p95_fragment_over_current": percentile(values, 0.95),
            "pairs": len(values),
        }

    result = {
        "schema_version": 1,
        "benchmark": "patchwork-fragment-storage-paired-comparison",
        "configuration": {
            "files": args.files,
            "bytes_per_file": args.bytes_per_file,
            "revisions": args.revisions,
            "edited_files_per_revision": args.edited_files_per_revision,
            "worklooms": args.worklooms,
            "runs": args.runs,
            "content_profile": args.content_profile,
            "revision_change_mode": args.revision_change_mode,
        },
        "method": "Each pair uses fresh repositories and identical workloads. The order of current versus fragmented storage alternates, as does Git versus Patchwork first within each benchmark run. Git packing is outside measured command time. Host cache and load remain uncontrolled.",
        "summary": summary,
        "pairs": pairs,
        "limitations": [
            "This local comparison does not measure unique physical extents, transfer, remote replication, or machine/power-loss behavior.",
            "The fragment representation is experimental and may have workload-dependent CPU and metadata costs.",
        ],
    }
    args.json_out.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"report": str(args.json_out), "summary": summary}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
