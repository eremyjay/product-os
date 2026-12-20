#!/usr/bin/env python3
"""Measure Patchwork weave after compression-policy histories.

Creates a side thread at the baseline, advances the main thread, records identical
side-thread edits in a side Workloom, then previews/applies the weave.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import statistics
import tempfile
from pathlib import Path

from compression_change_workload import content, filesystem_type, invoke


def edited(data: bytes, label: str) -> bytes:
    lines = data.splitlines(keepends=True)
    target = min(2, len(lines) - 1)
    newline = b"\n" if lines[target].endswith(b"\n") else b""
    lines[target] = f"// weave workload {label}".encode() + newline
    return b"".join(lines)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--patchwork", required=True)
    ap.add_argument("--files", type=int, default=1000)
    ap.add_argument("--bytes", type=int, default=4096)
    ap.add_argument("--case", choices=("disjoint", "overlap"), required=True)
    ap.add_argument("--policy", choices=("raw", "selective", "full"), required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--seed", type=int, default=73191)
    ap.add_argument("--json-out", type=Path, required=True)
    a = ap.parse_args()
    binary = str(Path(a.patchwork).resolve())
    if not Path(binary).is_file():
        ap.error(f"Patchwork binary does not exist: {binary}")
    details = []
    for trial in range(a.runs):
        with tempfile.TemporaryDirectory(prefix="patchwork-weave-compression-") as temp:
            root = Path(temp) / "repo"
            root.mkdir()
            files = [Path("src") / f"unit-{i:06}.rs" for i in range(a.files)]
            baseline = [content(a.seed + i, a.bytes, "mixed") for i in range(a.files)]
            for path, payload in zip(files, baseline):
                destination = root / path
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes(payload)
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
            rels = [p.as_posix() for p in files]
            invoke(binary, root, "init", env=env)
            invoke(binary, root, "include", *rels, env=env)
            invoke(binary, root, "record", "-m", "baseline", env=env)
            invoke(binary, root, "thread", "create", "side", env=env)
            side_loom = Path(temp) / "side-loom"
            invoke(binary, root, "loom", "create", "--name", "side", "--from-thread", "side",
                   "--path", str(side_loom), env=env)

            # The fixed seed makes odd-numbered units text and even-numbered units binary.
            main_index = 1
            side_index = 3 if a.case == "disjoint" else 1
            main_change = edited(baseline[main_index], "main")
            side_change = edited(baseline[side_index], "side")
            (root / files[main_index]).write_bytes(main_change)
            invoke(binary, root, "include", rels[main_index], env=env)
            invoke(binary, root, "record", "-m", "main edit", env=env)
            (side_loom / files[side_index]).write_bytes(side_change)
            invoke(binary, side_loom, "include", rels[side_index], env=env)
            invoke(binary, side_loom, "record", "-m", "side edit", env=env)

            preview = invoke(binary, root, "weave", "preview", "--from-thread", "side", "--json",
                             env=env, capture_stdout=True)
            try:
                preview_data = json.loads(preview["stdout"])
            except json.JSONDecodeError as error:
                raise RuntimeError(f"weave preview did not return JSON: {preview['stdout'][:500]}") from error
            ready = bool(preview_data.get("ready"))
            expected_ready = a.case == "disjoint"
            if ready != expected_ready:
                raise RuntimeError(f"unexpected {a.case} weave preview outcome: {preview_data}")
            weave = None
            if ready:
                weave = invoke(binary, root, "weave", "--from-thread", "side", env=env)
                expected = {main_index: main_change, side_index: side_change}
                if any((root / files[index]).read_bytes() != payload for index, payload in expected.items()):
                    raise RuntimeError("woven files did not preserve both independent edits")
            verify = invoke(binary, root, "verify", env=env)
            details.append({"trial": trial, "case": a.case, "policy": a.policy,
                            "preview_wall_ms": preview["wall_ms"], "preview_child_cpu_ms": preview["child_cpu_ms"],
                            "preview_peak_rss_kib": preview["peak_rss_kib"],
                            "preview_ready": ready,
                            "preview_conflicts": preview_data.get("conflicts", []),
                            "weave_wall_ms": weave["wall_ms"] if weave else None,
                            "weave_child_cpu_ms": weave["child_cpu_ms"] if weave else None,
                            "weave_peak_rss_kib": weave["peak_rss_kib"] if weave else None,
                            "outcome": "clean" if ready else "conflict",
                            "expected_outcome": "clean" if expected_ready else "conflict",
                            "verified": True,
                            "compression_counters": {"preview": preview["compression_metrics"],
                                "weave": weave["compression_metrics"] if weave else None,
                                "verify": verify["compression_metrics"]}})
    weave_times = [x["weave_wall_ms"] for x in details if x["weave_wall_ms"] is not None]
    report = {"schema_version": 1, "benchmark": "patchwork-compression-weave-workload",
        "policy": a.policy,
        "compression_policy": {"codec": "Zstandard", "level": 1,
            "selected_environment": {"PATCHWORK_SWATCH_COMPRESSION": "off" if a.policy == "raw" else "default",
                "PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION": "on" if a.policy == "selective" else "off",
                "PATCHWORK_BENCHMARK_FULL_SWATCH_COMPRESSION": "on" if a.policy == "full" else "off"},
            "full_threshold": "compressed payload plus single-swatch header must be smaller; packed payload must be smaller"},
        "workload": {"files": a.files, "bytes_per_file": a.bytes,
            "case": a.case, "seed": a.seed, "runs": a.runs},
        "codec": "Zstandard level 1", "host": {"platform": platform.platform(),
            "machine": platform.machine(), "filesystem": filesystem_type(Path(tempfile.gettempdir()))},
        "build": {"profile": "release", "cargo_flags": "--offline --release --bin pw",
            "binary_sha256": hashlib.sha256(Path(binary).read_bytes()).hexdigest()},
        "details": details, "summary": {"preview_wall_ms_median": statistics.median(x["preview_wall_ms"] for x in details),
            "weave_wall_ms_median": statistics.median(weave_times) if weave_times else None},
        "limitations": ["weave timing is not an isolated microbenchmark; generated text fixture only"]}
    rendered = json.dumps(report, indent=2) + "\n"
    a.json_out.parent.mkdir(parents=True, exist_ok=True)
    a.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
