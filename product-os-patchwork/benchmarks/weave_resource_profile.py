#!/usr/bin/env python3
"""Measure native Patchwork weave preview/apply wall time, CPU, and peak RSS."""

from __future__ import annotations

import argparse
import json
import statistics
import tempfile
from pathlib import Path
from typing import Any

from content_shape_profile import invoke, measure


PACKAGE_ROOT = Path(__file__).resolve().parents[1]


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
    parser.add_argument("--files", type=int, default=100)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    if not Path(binary).is_file():
        raise SystemExit(f"Patchwork binary does not exist: {binary}")
    if args.files < 2 or args.bytes_per_file < 1 or args.runs < 2:
        parser.error("--files and --runs must be at least 2; --bytes-per-file must be positive")

    details: list[dict[str, Any]] = []
    for run_number in range(args.runs):
        with tempfile.TemporaryDirectory(prefix="patchwork-weave-resource-") as temporary:
            root = Path(temporary) / "repository"
            root.mkdir()
            paths = [f"src/module-{index:05}.rs" for index in range(args.files)]
            for index, relative in enumerate(paths):
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                body = f"pub const MODULE_{index}: usize = {index};\n".encode()
                repeated = body * ((args.bytes_per_file + len(body) - 1) // len(body))
                path.write_bytes(repeated[:args.bytes_per_file])

            invoke(binary, root, "init")
            invoke(binary, root, "include", *paths)
            invoke(binary, root, "record", "-m", "weave profile baseline")
            invoke(binary, root, "thread", "create", "left")
            invoke(binary, root, "thread", "create", "right")

            left_paths = paths[::2]
            invoke(binary, root, "thread", "activate", "left")
            for relative in left_paths:
                (root / relative).write_bytes((root / relative).read_bytes() + b"// left edit\n")
            invoke(binary, root, "include", *left_paths)
            invoke(binary, root, "record", "-m", "left edits")

            right_paths = paths[1::2]
            invoke(binary, root, "thread", "activate", "right")
            for relative in right_paths:
                (root / relative).write_bytes((root / relative).read_bytes() + b"// right edit\n")
            invoke(binary, root, "include", *right_paths)
            invoke(binary, root, "record", "-m", "right edits")
            invoke(binary, root, "thread", "activate", "left")

            preview_args = ["weave", "preview", "--from-thread", "right", "--json"]
            preview_value = json.loads(invoke(binary, root, *preview_args))
            if preview_value.get("ready") is not True:
                raise RuntimeError(f"weave fixture unexpectedly conflicts: {preview_value}")
            preview = measure(binary, root, "weave", "preview", "--from-thread", "right", "--json")
            apply = measure(binary, root, "weave", "--from-thread", "right", "--json")
            for index, relative in enumerate(paths):
                expected_suffix = b"// left edit\n" if index % 2 == 0 else b"// right edit\n"
                if not (root / relative).read_bytes().endswith(expected_suffix):
                    raise RuntimeError(f"woven path does not contain its branch edit: {relative}")
            invoke(binary, root, "verify")
            details.append({"run": run_number + 1, "preview": preview, "apply": apply})

    report = {
        "schema_version": 1,
        "benchmark": "patchwork-native-weave-preview-apply-resources",
        "binary": binary,
        "files": args.files,
        "bytes_per_file": args.bytes_per_file,
        "runs": args.runs,
        "setup_outside_timing": True,
        "workload": (
            "two child threads edit disjoint alternating paths; "
            "preview and apply weave right into left"
        ),
        "details": details,
        "summary": {
            operation: {
                metric: summary([trial[operation][metric] for trial in details])
                for metric in ("wall_ms", "child_cpu_ms", "peak_rss_kib")
            }
            for operation in ("preview", "apply")
        },
        "limitations": [
            "Patchwork-only on one host; no Git comparison",
            "cache residency is uncontrolled; p95 is an observed tail estimate from a small sample",
            "the disjoint-edit synthetic workload does not represent other weave shapes",
            "peak RSS is per command, not simultaneous aggregate process memory",
        ],
    }
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
