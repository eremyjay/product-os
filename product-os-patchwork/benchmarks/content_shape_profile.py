#!/usr/bin/env python3
"""Profile Patchwork include/record across separated file-content shapes."""

from __future__ import annotations

import argparse
import collections
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any


def invoke(binary: str, cwd: Path, *args: str) -> str:
    result = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{result.stderr}")
    return result.stdout


def measure(
    binary: str,
    cwd: Path,
    *args: str,
    trace_durability: bool = False,
) -> dict[str, Any]:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("per-process CPU/RSS measurement requires POSIX wait4")
    with tempfile.TemporaryFile() as stderr_file:
        started = time.perf_counter()
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(cwd)
                if trace_durability:
                    os.environ["PATCHWORK_TRACE_DURABILITY"] = "1"
                with open(os.devnull, "wb") as sink:
                    os.dup2(sink.fileno(), 1)
                os.dup2(stderr_file.fileno(), 2)
                os.execv(binary, [binary, *args])
            except BaseException as error:
                os.write(2, f"command launch failed: {error}\n".encode())
                os._exit(127)
        _, status, usage = os.wait4(pid, 0)
        wall_ms = (time.perf_counter() - started) * 1000
        code = os.waitstatus_to_exitcode(status)
        stderr_file.seek(0)
        stderr = stderr_file.read().decode(errors="replace")
    if code:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{stderr}")
    rss_kib = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
    result: dict[str, Any] = {
        "wall_ms": wall_ms,
        "child_cpu_ms": (usage.ru_utime + usage.ru_stime) * 1000,
        "peak_rss_kib": rss_kib,
    }
    if trace_durability:
        syncs: dict[str, dict[str, int]] = {}
        for kind, elapsed_ns in re.findall(
            r"patchwork durability_sync kind=([^ ]+) elapsed_ns=(\d+)", stderr
        ):
            item = syncs.setdefault(kind, {"count": 0, "elapsed_ns": 0})
            item["count"] += 1
            item["elapsed_ns"] += int(elapsed_ns)
        result["durability_syncs"] = syncs
    return result


def content(kind: str, index: int, size: int) -> bytes:
    if kind == "small-text":
        return (f"pub const UNIT_{index}: usize = {index};\n".encode() * size)[:size]
    if kind == "large-source":
        prefix = f"pub fn unit_{index}() -> usize {{ {index} }}\n".encode()
        padding = b"// source fixture content\n"
        return prefix + (padding * ((size - len(prefix) + len(padding) - 1) // len(padding)))[: size - len(prefix)]
    state = (index + 1) * 0x9E3779B1
    result = bytearray(size)
    for offset in range(size):
        state = (state * 1_664_525 + 1_013_904_223) & 0xFFFFFFFF
        result[offset] = state >> 24
    return bytes(result)


def summarize(values: list[float]) -> dict[str, float]:
    return {
        "median": statistics.median(values),
        "min": min(values),
        "max": max(values),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--files", type=int, default=100)
    parser.add_argument("--small-bytes", type=int, default=64)
    parser.add_argument("--large-bytes", type=int, default=65536)
    parser.add_argument(
        "--shapes",
        choices=("small-text", "large-source", "binary"),
        nargs="+",
        default=("small-text", "large-source", "binary"),
    )
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    if not Path(binary).is_file():
        raise SystemExit(f"Patchwork binary does not exist: {binary}")

    profile_sizes = {
        "small-text": args.small_bytes,
        "large-source": args.large_bytes,
        "binary": args.large_bytes,
    }
    profiles = [(kind, profile_sizes[kind]) for kind in args.shapes]
    details: dict[str, list[dict[str, Any]]] = {name: [] for name, _ in profiles}
    for kind, size in profiles:
        for _ in range(args.runs):
            with tempfile.TemporaryDirectory(prefix=f"patchwork-{kind}-profile-") as temporary:
                root = Path(temporary) / "repo"
                root.mkdir()
                paths = []
                for index in range(args.files):
                    relative = Path("src") / "generated" / f"unit-{index:05}.rs"
                    destination = root / relative
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    destination.write_bytes(content(kind, index, size))
                    paths.append(relative.as_posix())
                invoke(binary, root, "init")
                include = measure(binary, root, "include", *paths)
                record = measure(binary, root, "record", "-m", f"{kind} profile")
                invoke(binary, root, "verify")
                details[kind].append({"include": include, "record": record})

    summary = {}
    for kind, trials in details.items():
        summary[kind] = {
            operation: {
                metric: summarize([trial[operation][metric] for trial in trials])
                for metric in ("wall_ms", "child_cpu_ms", "peak_rss_kib")
            }
            for operation in ("include", "record")
        }
    report = {
        "schema_version": 1,
        "benchmark": "patchwork-content-shape-include-record",
        "binary": binary,
        "files": args.files,
        "profiles": {kind: {"bytes_per_file": size, "payload_bytes": size * args.files}
                     for kind, size in profiles},
        "runs": args.runs,
        "setup_outside_timing": True,
        "details": details,
        "summary": summary,
        "limitations": [
            "single macOS arm64 host and APFS filesystem; cache residency is uncontrolled",
            "three runs are exploratory and min/max are not stable tail estimates",
            "Patchwork-only profiles; no Git comparison or physical-extent measurement",
            "content fixtures are generated and do not represent a complete application codebase",
        ],
    }
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
