#!/usr/bin/env python3
"""Measure recovery resources after selected interrupted Patchwork record stages."""

from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any


def invoke(binary: str, cwd: Path, *args: str, env: dict[str, str] | None = None) -> str:
    result = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True, env=env)
    if result.returncode:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{result.stderr}")
    return result.stdout


def measure(binary: str, cwd: Path, *args: str) -> dict[str, float]:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("per-process CPU/RSS measurement requires POSIX wait4")
    with tempfile.TemporaryFile() as stderr_file:
        started = time.perf_counter()
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(cwd)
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
    return {
        "wall_ms": wall_ms,
        "child_cpu_ms": (usage.ru_utime + usage.ru_stime) * 1000,
        "peak_rss_kib": rss_kib,
    }


def summarize(values: list[float]) -> dict[str, float]:
    return {
        "median": statistics.median(values),
        "min": min(values),
        "max": max(values),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/pw"))
    parser.add_argument("--debug-patchwork", default=str(Path(__file__).resolve().parents[1] / "target/dev-debug/patchwork"))
    parser.add_argument("--files", type=int, default=100)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument(
        "--crash-boundaries",
        nargs="+",
        choices=(
            "after-swatch",
            "after-intent",
            "after-revision",
            "after-seam",
            "record-final-metadata-published-1",
            "record-final-metadata-directory-sync",
            "after-pending-change-clear",
            "after-cleanup",
        ),
        default=("after-intent",),
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    debug_binary = str(Path(args.debug_patchwork).resolve())
    for candidate in (binary, debug_binary):
        if not Path(candidate).is_file():
            raise SystemExit(f"Patchwork binary does not exist: {candidate}")

    trials: dict[str, list[dict[str, Any]]] = {}
    summaries: dict[str, dict[str, dict[str, float]]] = {}
    for boundary in args.crash_boundaries:
        boundary_trials = []
        for _ in range(args.runs):
            with tempfile.TemporaryDirectory(prefix="patchwork-recovery-resources-") as temporary:
                root = Path(temporary) / "repo"
                root.mkdir()
                paths = []
                payload = b"// record recovery resource profile fixture\n"
                for index in range(args.files):
                    relative = Path("src") / "generated" / f"unit-{index:05}.rs"
                    target = root / relative
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_bytes((payload * ((args.bytes_per_file + len(payload) - 1) // len(payload)))[:args.bytes_per_file])
                    paths.append(relative.as_posix())
                invoke(binary, root, "init")
                invoke(binary, root, "include", *paths)
                interrupted = subprocess.run(
                    [debug_binary, "record", "-m", "interrupted recovery profile"],
                    cwd=root,
                    text=True,
                    capture_output=True,
                    env={**os.environ, "PATCHWORK_CRASH_AT": boundary},
                )
                if interrupted.returncode != 86:
                    raise RuntimeError(
                        f"record did not crash at {boundary}: {interrupted.stderr}"
                    )

                recovery = measure(binary, root, "recover")
                status = json.loads(invoke(binary, root, "status", "--json"))
                expected_pending = (
                    args.files if boundary in {"after-swatch", "after-intent"} else 0
                )
                if len(status["pending"]) != expected_pending:
                    raise RuntimeError(
                        f"recovery at {boundary} left {len(status['pending'])} pending paths; "
                        f"expected {expected_pending}"
                    )
                invoke(binary, root, "verify")
                boundary_trials.append(recovery)

        trials[boundary] = boundary_trials
        summaries[boundary] = {
            metric: summarize([trial[metric] for trial in boundary_trials])
            for metric in ("wall_ms", "child_cpu_ms", "peak_rss_kib")
        }
    report = {
        "schema_version": 1,
        "benchmark": "patchwork-record-stage-recovery-resources",
        "release_binary": binary,
        "crash_injector": debug_binary,
        "crash_boundary": args.crash_boundaries[0] if len(args.crash_boundaries) == 1 else None,
        "crash_boundaries": args.crash_boundaries,
        "files": args.files,
        "bytes_per_file": args.bytes_per_file,
        "runs": args.runs,
        "setup_and_crash_outside_timing": True,
        "recovery": trials,
        "summary": summaries,
        "limitations": [
            "single macOS arm64 host and APFS filesystem; cache residency is uncontrolled",
            "three runs are exploratory and min/max are not stable tail estimates",
            "measures selected process-crash boundaries in record, not device failure or power loss",
            "verification and pending-path checks are outside the timed recovery command",
        ],
    }
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
