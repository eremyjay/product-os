#!/usr/bin/env python3
"""Measure Patchwork include, record, and cached status on the source crate."""

from __future__ import annotations

import argparse
import json
import shutil
import statistics
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from content_shape_profile import measure


PACKAGE_ROOT = Path(__file__).resolve().parents[1]


def ignore_generated(directory: str, names: list[str]) -> set[str]:
    ignored = {
        name
        for name in names
        if name
        in {
            "target",
            ".git",
            "__pycache__",
            "node_modules",
            ".next",
            "dist",
            "build",
            "vendor",
            ".venv",
        }
    }
    if Path(directory).name == "benchmarks" and "results" in names:
        ignored.add("results")
    return ignored


def invoke(binary: str, cwd: Path, *args: str) -> None:
    result = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(
            f"command failed: {binary} {' '.join(args)}\n{result.stderr}"
        )


def summary(values: list[float]) -> dict[str, float]:
    ordered = sorted(values)
    return {
        "median": statistics.median(ordered),
        "nearest_rank_p95": ordered[max(0, (95 * len(ordered) + 99) // 100 - 1)],
        "min": ordered[0],
        "max": ordered[-1],
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(PACKAGE_ROOT / "target/release/pw"))
    parser.add_argument("--source-tree", type=Path, default=PACKAGE_ROOT)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument(
        "--trace-include-durability",
        action="store_true",
        help="collect sync counts and cumulative durations for include; trace adds overhead",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    source_tree = args.source_tree.expanduser().resolve()
    if not Path(binary).is_file():
        raise SystemExit(f"Patchwork binary does not exist: {binary}")
    if not source_tree.is_dir():
        raise SystemExit(f"source tree does not exist: {source_tree}")
    if args.runs < 2:
        parser.error("--runs must be at least 2")

    details: list[dict[str, Any]] = []
    for run_number in range(args.runs):
        with tempfile.TemporaryDirectory(prefix="patchwork-application-profile-") as tmp:
            root = Path(tmp) / "repository"
            shutil.copytree(source_tree, root, ignore=ignore_generated)
            paths = sorted(
                path.relative_to(root).as_posix()
                for path in root.rglob("*")
                if path.is_file() and ".patchwork" not in path.parts
            )
            input_bytes = sum((root / relative).stat().st_size for relative in paths)
            invoke(binary, root, "init")
            include = measure(
                binary,
                root,
                "include",
                *paths,
                trace_durability=args.trace_include_durability,
            )
            record = measure(binary, root, "record", "-m", "application codebase profile")
            observation_cache = root / ".patchwork" / "loom-observations.zst"
            observation_cache.unlink(missing_ok=True)
            uncached_status = measure(binary, root, "status", "--json")
            if not observation_cache.is_file():
                raise RuntimeError("uncached status did not create its observation cache")
            invoke(binary, root, "status", "--json")
            cached_status = measure(binary, root, "status", "--json")
            invoke(binary, root, "verify")
            details.append({"run": run_number + 1, "file_count": len(paths),
                            "input_bytes": input_bytes,
                            "include": include, "record": record,
                            "uncached_status": uncached_status,
                            "cached_status": cached_status})

    report = {
        "schema_version": 1,
        "benchmark": "patchwork-application-codebase-include-record-cached-status",
        "binary": binary,
        "source_tree": str(source_tree),
        "runs": args.runs,
        "setup_outside_timing": True,
        "details": details,
        "summary": {
            operation: {
                metric: summary([trial[operation][metric] for trial in details])
                for metric in ("wall_ms", "child_cpu_ms", "peak_rss_kib")
            }
            for operation in ("include", "record", "uncached_status", "cached_status")
        },
        "limitations": [
            "single macOS arm64 host and APFS filesystem; cache residency is uncontrolled",
            "uncached_status starts with the disposable Patchwork observation cache removed; this does not clear the operating-system page cache",
            "one application codebase and Patchwork-only; no Git comparison",
            f"nearest-rank p95 from {args.runs} runs is an observed tail estimate; cross-day stability is unmeasured",
            "allocated bytes and unique physical extents are not measured",
        ],
    }
    if args.trace_include_durability:
        report["limitations"].append(
            "include durability tracing adds diagnostic overhead; traced timings are not comparable to untraced profiles"
        )
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
