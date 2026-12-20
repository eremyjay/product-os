#!/usr/bin/env python3
"""Compare one- and two-character swatch shards in alternating paired runs."""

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
    "status-repeat",
    "history",
)


def percentile(values: list[float], fraction: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    rank = max(1, math.ceil(fraction * len(ordered)))
    return ordered[rank - 1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--git", default="git")
    parser.add_argument("--files", type=int, default=100)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--revisions", type=int, default=4)
    parser.add_argument("--edited-files-per-revision", type=int, default=10)
    parser.add_argument("--worklooms", type=int, default=2)
    parser.add_argument("--runs", type=int, default=10, help="paired runs per content profile")
    parser.add_argument(
        "--fragment-storage",
        action="store_true",
        help="compare shard widths with experimental fragmented file storage enabled",
    )
    parser.add_argument("--content-profile", choices=["mixed", "text", "binary"], default="mixed")
    parser.add_argument(
        "--revision-change-mode",
        choices=["full-rewrite", "sparse-edit"],
        default="full-rewrite",
    )
    parser.add_argument("--json-out", type=Path, required=True)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("runs must be positive")

    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    pairs: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="patchwork-swatch-shard-pairs-") as temporary:
        temporary_root = Path(temporary)
        for run_index in range(args.runs):
            widths = [2, 1] if run_index % 2 == 0 else [1, 2]
            first_tool = "git" if run_index % 2 == 0 else "patchwork"
            variants: dict[str, dict[str, Any]] = {}
            for width in widths:
                report_path = temporary_root / f"pair-{run_index + 1}-width-{width}.json"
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
                    "--swatch-shard-width",
                    str(width),
                    "--content-profile",
                    args.content_profile,
                    "--revision-change-mode",
                    args.revision_change_mode,
                    *(["--fragment-storage"] if args.fragment_storage else []),
                    "--json-out",
                    str(report_path),
                ]
                subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
                report = json.loads(report_path.read_text(encoding="utf-8"))
                variants[str(width)] = {
                    "summary": report["summary"],
                    "storage_summary": report["storage_summary"],
                }
            ratios: dict[str, dict[str, float | None]] = {}
            for operation in OPERATIONS:
                ratios[operation] = {}
                for metric in ("wall_seconds", "child_cpu_seconds", "peak_rss_kib"):
                    width_1 = variants["1"]["summary"]["patchwork"].get(operation, {}).get(
                        f"median_{metric}"
                    )
                    width_2 = variants["2"]["summary"]["patchwork"].get(operation, {}).get(
                        f"median_{metric}"
                    )
                    ratios[operation][metric] = (
                        width_1 / width_2 if width_1 and width_2 else None
                    )
            pairs.append(
                {
                    "pair": run_index + 1,
                    "first_tool": first_tool,
                    "width_order": widths,
                    "variants": variants,
                    "patchwork_ratio_width1_over_width2": ratios,
                }
            )

    aggregate: dict[str, Any] = {}
    for operation in OPERATIONS:
        aggregate[operation] = {}
        for metric in ("wall_seconds", "child_cpu_seconds", "peak_rss_kib"):
            values = [
                pair["patchwork_ratio_width1_over_width2"][operation][metric]
                for pair in pairs
                if pair["patchwork_ratio_width1_over_width2"][operation][metric] is not None
            ]
            aggregate[operation][metric] = {
                "paired_median_width1_over_width2": statistics.median(values)
                if values
                else None,
                "paired_p95_width1_over_width2": percentile(values, 0.95),
                "paired_min_width1_over_width2": min(values) if values else None,
                "paired_max_width1_over_width2": max(values) if values else None,
                "pairs": len(values),
            }

    output = {
        "schema_version": 1,
        "benchmark": "patchwork-swatch-shard-width-paired-comparison",
        "configuration": {
            "files": args.files,
            "bytes_per_file": args.bytes_per_file,
            "revisions": args.revisions,
            "edited_files_per_revision": args.edited_files_per_revision,
            "worklooms": args.worklooms,
            "runs": args.runs,
            "content_profile": args.content_profile,
            "revision_change_mode": args.revision_change_mode,
            "fragment_storage": args.fragment_storage,
            "widths": [1, 2],
        },
        "method": "Each pair uses fresh repositories and the same workload. Width order alternates by pair, as does which tool runs first. Warm-cache reads are outside measured intervals, but cache residency and host load remain uncontrolled.",
        "summary": aggregate,
        "pairs": pairs,
        "limitations": [
            "This comparison measures local commands, not transfer, unique physical extents, or machine/power-loss recovery.",
            "A result here is exploratory and does not by itself justify changing the repository-format default.",
        ],
    }
    args.json_out.write_text(json.dumps(output, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"report": str(args.json_out), "summary": aggregate}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
