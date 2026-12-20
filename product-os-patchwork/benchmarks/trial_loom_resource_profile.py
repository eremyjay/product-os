#!/usr/bin/env python3
"""Measure Patchwork trial-loom commands with per-process CPU and peak RSS."""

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


def invoke(binary: str, cwd: Path, *args: str) -> str:
    result = subprocess.run([binary, *args], cwd=cwd, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{result.stderr}")
    return result.stdout


def measure(binary: str, cwd: Path, *args: str) -> dict[str, Any]:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("per-process CPU/RSS measurement requires POSIX wait4")
    with tempfile.TemporaryFile() as stdout_file, tempfile.TemporaryFile() as stderr_file:
        started = time.perf_counter()
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(cwd)
                os.dup2(stdout_file.fileno(), 1)
                os.dup2(stderr_file.fileno(), 2)
                os.execv(binary, [binary, *args])
            except BaseException as error:
                os.write(2, f"command launch failed: {error}\n".encode())
                os._exit(127)
        _, status, usage = os.wait4(pid, 0)
        wall_seconds = time.perf_counter() - started
        code = os.waitstatus_to_exitcode(status)
        stdout_file.seek(0)
        stdout = stdout_file.read().decode(errors="replace")
        stderr_file.seek(0)
        stderr = stderr_file.read().decode(errors="replace")
    if code:
        raise RuntimeError(f"command failed: {binary} {' '.join(args)}\n{stderr}")
    rss_kib = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
    return {
        "wall_ms": wall_seconds * 1000,
        "child_cpu_ms": (usage.ru_utime + usage.ru_stime) * 1000,
        "peak_rss_kib": rss_kib,
        "stdout": stdout,
    }


def add_trial_change(binary: str, trial: Path) -> None:
    target = trial / "src/generated/unit-00000.rs"
    target.write_text(target.read_text() + "// trial edit\n")
    invoke(binary, trial, "include", "src/generated/unit-00000.rs")
    invoke(binary, trial, "record", "-m", "trial edit")


def initialize_repo(binary: str, root: Path, files: int, size: int) -> None:
    root.mkdir()
    relative_paths = []
    payload = ("// Trial-loom resource profile fixture.\n" * ((size + 42) // 43))[:size]
    for index in range(files):
        relative = Path("src") / "generated" / f"unit-{index:05}.rs"
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(f"pub const UNIT_{index}: &str = {json.dumps(payload)};\n")
        relative_paths.append(relative.as_posix())
    invoke(binary, root, "init")
    invoke(binary, root, "include", *relative_paths)
    invoke(binary, root, "record", "-m", "resource profile base")


def start_trial(binary: str, root: Path, trial: Path) -> None:
    invoke(
        binary,
        root,
        "loom",
        "trial",
        "start",
        "--name",
        "profile",
        "--from-thread",
        "weft",
        "--path",
        str(trial),
    )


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
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    binary = str(Path(args.patchwork).resolve())
    if not Path(binary).is_file():
        raise SystemExit(f"Patchwork binary does not exist: {binary}")

    operations: dict[str, list[dict[str, Any]]] = {
        "start": [],
        "compare": [],
        "promote": [],
        "discard_preview": [],
        "discard_apply": [],
        "prune_preview": [],
        "prune_apply": [],
    }
    for _ in range(args.runs):
        with tempfile.TemporaryDirectory(prefix="patchwork-trial-resources-") as temporary:
            parent = Path(temporary)
            root = parent / "lifecycle-repo"
            initialize_repo(binary, root, args.files, args.bytes_per_file)
            trial = parent / "lifecycle-trial"

            operations["start"].append(measure(
                binary, root, "loom", "trial", "start", "--name", "profile",
                "--from-thread", "weft", "--path", str(trial),
            ))
            add_trial_change(binary, trial)
            operations["compare"].append(measure(
                binary, root, "loom", "trial", "compare", "profile", "--json",
            ))
            operations["promote"].append(measure(
                binary, root, "loom", "trial", "promote", "profile", "--into-thread", "weft",
            ))
            invoke(binary, root, "verify")

        with tempfile.TemporaryDirectory(prefix="patchwork-trial-discard-resources-") as temporary:
            parent = Path(temporary)
            root = parent / "repo"
            initialize_repo(binary, root, args.files, args.bytes_per_file)
            trial = parent / "trial"
            start_trial(binary, root, trial)
            add_trial_change(binary, trial)
            preview = measure(binary, root, "loom", "trial", "discard", "profile", "--preview", "--json")
            fingerprint = json.loads(preview["stdout"])["fingerprint"]
            operations["discard_preview"].append(preview)
            operations["discard_apply"].append(measure(
                binary, root, "loom", "trial", "discard", "profile", "--apply", "--expect", fingerprint,
            ))
            invoke(binary, root, "verify")

        with tempfile.TemporaryDirectory(prefix="patchwork-trial-prune-resources-") as temporary:
            parent = Path(temporary)
            root = parent / "repo"
            initialize_repo(binary, root, args.files, args.bytes_per_file)
            trial = parent / "trial"
            start_trial(binary, root, trial)
            discarded = invoke(binary, root, "loom", "trial", "discard", "profile", "--preview", "--json")
            fingerprint = json.loads(discarded)["fingerprint"]
            invoke(binary, root, "loom", "trial", "discard", "profile", "--apply", "--expect", fingerprint)
            record_path = root / ".patchwork/trial-looms/profile.json"
            record = json.loads(record_path.read_text())
            record["updated_at"] = 1
            record_path.write_text(json.dumps(record))
            preview = measure(binary, root, "loom", "trial", "prune", "profile", "--preview", "--json")
            preview_json = json.loads(preview["stdout"])
            if preview_json["retention_elapsed"] is not True or preview_json["ready"] is not True:
                raise RuntimeError("aged disposable trial was not eligible for pruning")
            fingerprint = preview_json["fingerprint"]
            operations["prune_preview"].append(preview)
            operations["prune_apply"].append(measure(
                binary, root, "loom", "trial", "prune", "profile", "--apply",
                "--confirm-permanent", "--expect", fingerprint,
            ))
            invoke(binary, root, "verify")

    metrics = ("wall_ms", "child_cpu_ms", "peak_rss_kib")
    summary = {
        operation: {
            metric: summarize([run[metric] for run in runs])
            for metric in metrics
        }
        for operation, runs in operations.items()
    }
    report = {
        "schema_version": 1,
        "benchmark": "patchwork-trial-loom-process-resources",
        "binary": binary,
        "files": args.files,
        "bytes_per_file": args.bytes_per_file,
        "runs": args.runs,
        "setup_outside_timing": True,
        "retention_simulation": "disposable trial record updated_at set to 1 before prune",
        "operations": {key: [{metric: row[metric] for metric in metrics} for row in value]
                       for key, value in operations.items()},
        "summary": summary,
        "limitations": [
            "single macOS arm64 host and APFS filesystem; cache residency is uncontrolled",
            "three runs are exploratory and min/max are not stable tail estimates",
            "prune retention expiry is simulated on a disposable repository",
            "per-command peak RSS does not measure simultaneous workflow or group memory",
            "Patchwork-only measurements are not a Git comparison",
        ],
    }
    rendered = json.dumps(report, indent=2) + "\n"
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered)
    print(rendered, end="")


if __name__ == "__main__":
    main()
