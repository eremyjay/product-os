#!/usr/bin/env python3
"""Measure Patchwork swatch-bundle memory, throughput, and size.

This is an exploratory harness, not a performance gate. It builds a disposable
Patchwork sample project, adds high-entropy payloads and/or many small pattern
paths, measures swatch-bundle create, verify, and restore in separate child
processes, and validates restored payloads and repository integrity.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from sample_fixture import copy_sample
from typing import Any


def executable(value: str) -> str:
    found = shutil.which(value) if os.path.sep not in value else value
    if not found or not Path(found).exists():
        raise SystemExit(f"could not find Patchwork executable: {value}")
    return str(Path(found).resolve())


def run_measured(
    binary: str,
    arguments: list[str],
    cwd: Path,
    environment: dict[str, str] | None = None,
) -> dict[str, Any]:
    command = [binary, *arguments]
    child_environment = os.environ.copy()
    if environment:
        child_environment.update(environment)
    started = time.perf_counter()
    with tempfile.TemporaryFile() as stdout_file, tempfile.TemporaryFile() as stderr_file:
        if not hasattr(os, "fork") or not hasattr(os, "wait4"):
            process = subprocess.Popen(
                command,
                cwd=cwd,
                stdout=stdout_file,
                stderr=stderr_file,
                env=child_environment,
            )
            return_code = process.wait()
            cpu_seconds = None
            peak_rss_kib = None
        else:
            pid = os.fork()
            if pid == 0:
                try:
                    os.chdir(cwd)
                    os.dup2(stdout_file.fileno(), 1)
                    os.dup2(stderr_file.fileno(), 2)
                    os.execvpe(command[0], command, child_environment)
                except BaseException as error:
                    os.write(2, f"benchmark launch failed: {error}\n".encode())
                    os._exit(127)
            while True:
                try:
                    _, status, usage = os.wait4(pid, 0)
                    break
                except InterruptedError:
                    continue
            return_code = os.waitstatus_to_exitcode(status)
            cpu_seconds = usage.ru_utime + usage.ru_stime
            peak_rss_kib = (
                usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
            )
        wall_seconds = time.perf_counter() - started
        stdout_file.seek(0)
        stderr_file.seek(0)
        stdout = stdout_file.read().decode(errors="replace")
        stderr = stderr_file.read().decode(errors="replace")
    if return_code != 0:
        raise RuntimeError(
            f"Patchwork command failed ({return_code}): {' '.join(command)}\n{stderr}"
        )
    return {
        "wall_seconds": wall_seconds,
        "child_cpu_seconds": cpu_seconds,
        "peak_rss_kib": peak_rss_kib,
        "stdout": stdout.strip(),
    }


def write_payload(path: Path, file_index: int, size_bytes: int) -> None:
    seed = f"patchwork-swatch-bundle-corpus-v1:{file_index}".encode()
    block = hashlib.shake_256(seed).digest(1024 * 1024)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("wb") as output:
        remaining = size_bytes
        while remaining:
            chunk = block[: min(remaining, len(block))]
            output.write(chunk)
            remaining -= len(chunk)


def file_digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while block := source.read(1024 * 1024):
            digest.update(block)
    return digest.hexdigest()


def spread_sample(paths: list[Path], limit: int = 64) -> list[Path]:
    if len(paths) <= limit:
        return paths
    if limit <= 1:
        return [paths[0]]
    indices = {round(index * (len(paths) - 1) / (limit - 1)) for index in range(limit)}
    return [paths[index] for index in sorted(indices)]


def logical_size(root: Path) -> tuple[int, int]:
    size = 0
    files = 0
    for path in root.rglob("*"):
        if path.is_symlink() or not path.is_file():
            continue
        metadata = path.stat()
        size += metadata.st_size
        files += 1
    return size, files


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/patchwork")
    )
    parser.add_argument(
        "--fixture",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "fixtures/sample-codebase",
    )
    parser.add_argument("--large-files", type=int, default=4)
    parser.add_argument("--mib-per-file", type=int, default=64)
    parser.add_argument(
        "--bundle-files",
        type=int,
        default=0,
        help="add unique small files to measure swatch-bundle manifest and path-count scaling",
    )
    parser.add_argument("--bundle-file-bytes", type=int, default=32)
    parser.add_argument(
        "--verify-worker-pairs",
        type=int,
        default=0,
        help="verify the same bundle in alternating one/eight-worker pairs",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.large_files < 0 or args.mib_per_file < 1:
        parser.error("large-files must be nonnegative and mib-per-file must be positive")
    if args.bundle_files < 0 or args.bundle_file_bytes < 1:
        parser.error("bundle-files must be nonnegative and bundle-file-bytes must be positive")
    if args.verify_worker_pairs < 0:
        parser.error("verify-worker-pairs must be nonnegative")
    if not args.fixture.is_dir():
        parser.error(f"fixture directory does not exist: {args.fixture}")
    binary = executable(args.patchwork)
    payload_size = args.large_files * args.mib_per_file * 1024 * 1024
    measurements: dict[str, Any] = {}

    with tempfile.TemporaryDirectory(prefix="patchwork-swatch-bundle-benchmark-") as temp:
        root = Path(temp)
        project = root / "project"
        copy_sample(args.fixture, project)
        project_files = [
            path.relative_to(project).as_posix()
            for path in sorted(project.rglob("*"))
            if path.is_file()
            and not path.is_symlink()
            and ".git" not in path.parts
            and "target" not in path.parts
            and ".patchwork" not in path.parts
        ]
        run_measured(binary, ["init"], project)
        run_measured(binary, ["include", *project_files], project)
        run_measured(binary, ["record", "-m", "swatch bundle benchmark baseline"], project)

        bundle_probe_files = []
        for file_index in range(args.bundle_files):
            path = project / "bundle-probes" / f"path-{file_index:06}.txt"
            path.parent.mkdir(parents=True, exist_ok=True)
            content = f"bundle path {file_index:08}\n".encode()
            if len(content) < args.bundle_file_bytes:
                content = (content * (args.bundle_file_bytes // len(content) + 1))[:args.bundle_file_bytes]
            path.write_bytes(content[: args.bundle_file_bytes])
            bundle_probe_files.append(path)

        payloads = []
        for file_index in range(args.large_files):
            path = project / "large-payloads" / f"payload-{file_index:04}.bin"
            write_payload(path, file_index, args.mib_per_file * 1024 * 1024)
            payloads.append(path)

        bundle = root / "sample-swatch-bundle"
        measurements["create"] = run_measured(
            binary, ["swatch", "bundle", "create", str(bundle)], project
        )
        verification_worker_trials = []
        verification_worker_summary = None
        if args.verify_worker_pairs:
            for pair_index in range(args.verify_worker_pairs):
                worker_order = (8, 1) if pair_index % 2 == 0 else (1, 8)
                for workers in worker_order:
                    result = run_measured(
                        binary,
                        ["swatch", "bundle", "verify", str(bundle)],
                        root,
                        {"PATCHWORK_SWATCH_BUNDLE_WORKERS": str(workers)},
                    )
                    result["workers"] = workers
                    result["pair"] = pair_index + 1
                    verification_worker_trials.append(result)
            measurements["verify"] = verification_worker_trials[0]
            one_worker = [
                result for result in verification_worker_trials if result["workers"] == 1
            ]
            eight_workers = [
                result for result in verification_worker_trials if result["workers"] == 8
            ]
            paired_wall_ratios = []
            for pair_index in range(args.verify_worker_pairs):
                serial = next(item for item in one_worker if item["pair"] == pair_index + 1)
                parallel = next(item for item in eight_workers if item["pair"] == pair_index + 1)
                paired_wall_ratios.append(serial["wall_seconds"] / parallel["wall_seconds"])
            verification_worker_summary = {
                "one_worker_median_wall_seconds": statistics.median(
                    item["wall_seconds"] for item in one_worker
                ),
                "eight_worker_median_wall_seconds": statistics.median(
                    item["wall_seconds"] for item in eight_workers
                ),
                "median_paired_one_to_eight_wall_ratio": statistics.median(
                    paired_wall_ratios
                ),
                "one_worker_median_peak_rss_kib": statistics.median(
                    item["peak_rss_kib"] for item in one_worker if item["peak_rss_kib"] is not None
                ) if any(item["peak_rss_kib"] is not None for item in one_worker) else None,
                "eight_worker_median_peak_rss_kib": statistics.median(
                    item["peak_rss_kib"]
                    for item in eight_workers
                    if item["peak_rss_kib"] is not None
                ) if any(item["peak_rss_kib"] is not None for item in eight_workers) else None,
                "paired_wall_ratios": paired_wall_ratios,
            }
        else:
            measurements["verify"] = run_measured(
                binary, ["swatch", "bundle", "verify", str(bundle)], root
            )
        restored_container = root / "restored"
        measurements["restore"] = run_measured(
            binary,
            ["swatch", "bundle", "restore", str(bundle), "--to", str(restored_container)],
            root,
        )
        restored_root = restored_container / "repository"
        run_measured(binary, ["verify"], restored_root)
        for source in payloads:
            restored = restored_root / source.relative_to(project)
            if file_digest(source) != file_digest(restored):
                raise RuntimeError(f"restored payload differs: {source.name}")
        for source in spread_sample(bundle_probe_files):
            restored = restored_root / source.relative_to(project)
            if file_digest(source) != file_digest(restored):
                raise RuntimeError(f"restored bundle probe differs: {source.name}")

        bundle_bytes, bundle_files = logical_size(bundle)
        bundle_manifest = json.loads(
            (bundle / "patchwork-swatch-bundle.json").read_text(encoding="utf-8")
        )
        included_logical_bytes = sum(
            int(entry["size"]) for entry in bundle_manifest["entries"]
        )
        bundle_storage_ratio = (
            bundle_bytes / included_logical_bytes
            if included_logical_bytes
            else 0.0
        )
        for name, result in measurements.items():
            result["payload_mib_per_second"] = round(
                payload_size / (1024 * 1024) / result["wall_seconds"], 2
            ) if payload_size else None
        report = {
            "schema_version": 1,
            "date": time.strftime("%Y-%m-%d"),
            "host": platform.platform(),
            "patchwork_executable": binary,
            "fixture": str(args.fixture.resolve()),
            "large_files": args.large_files,
            "mib_per_file": args.mib_per_file,
            "bundle_probe_files": args.bundle_files,
            "bundle_file_bytes": args.bundle_file_bytes if args.bundle_files else 0,
            "payload_bytes": payload_size,
            "included_repository_and_workloom_logical_bytes": included_logical_bytes,
            "swatch_bundle_logical_bytes": bundle_bytes,
            "swatch_bundle_storage_ratio": bundle_storage_ratio,
            "swatch_bundle_storage_ratio_max": 1.5,
            "swatch_bundle_storage_within_target": bundle_storage_ratio <= 1.5,
            "swatch_bundle_files": bundle_files,
            "measurements": measurements,
            "verification_worker_trials": verification_worker_trials,
            "verification_worker_summary": verification_worker_summary,
            "measurement_notes": [
                "Peak RSS is collected from wait4 ru_maxrss where available; null means unsupported.",
                "Throughput divides total payload bytes by operation wall time; create and restore also write files.",
                "Restored payloads are compared fully; path-count probes are checked in a spread sample of up to 64 after Patchwork verifies the complete bundle.",
                "This harness measures one run and does not control filesystem cache state.",
                "When verification worker pairs are requested, each pair verifies the same immutable bundle in alternating one/eight-worker order.",
            ],
        }
    encoded = json.dumps(report, indent=2, sort_keys=True)
    print(encoded)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(encoded + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
