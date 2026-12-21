#!/usr/bin/env python3
"""Compare equivalent local history and shared-workspace workloads.

This is a first-pass, dependency-free benchmark harness. It reports measured
results without setting pass/fail budgets; use several runs on controlled
hardware before drawing conclusions.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any


def executable(value: str, label: str) -> str:
    found = shutil.which(value) if os.path.sep not in value else value
    if not found or not Path(found).exists():
        raise SystemExit(f"could not find {label} executable: {value}")
    return str(Path(found).resolve())


def run(measurements: list[dict[str, Any]], tool: str, operation: str,
        executable_path: str, args: list[str], cwd: Path,
        env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    command = [executable_path, *args]
    started = time.perf_counter()
    with tempfile.TemporaryFile() as stdout_file, tempfile.TemporaryFile() as stderr_file:
        if not hasattr(os, "fork") or not hasattr(os, "wait4"):
            process = subprocess.Popen(
                command,
                cwd=cwd,
                env=env,
                stdout=stdout_file,
                stderr=stderr_file,
            )
            process.wait()
            return_code = process.returncode
            cpu_seconds = None
            peak_rss_kib = None
        else:
            pid = os.fork()
            if pid == 0:
                try:
                    os.chdir(cwd)
                    os.dup2(stdout_file.fileno(), 1)
                    os.dup2(stderr_file.fileno(), 2)
                    os.execvpe(command[0], command, env or os.environ)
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
            peak_rss_kib = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
        elapsed = time.perf_counter() - started
        stdout_file.seek(0)
        stderr_file.seek(0)
        stdout = stdout_file.read().decode(errors="replace")
        stderr = stderr_file.read().decode(errors="replace")
    if return_code != 0:
        rendered = " ".join(command)
        raise RuntimeError(
            f"{tool} {operation} failed ({return_code}): {rendered}\n{stderr}"
        )
    measurement = {
        "tool": tool,
        "operation": operation,
        "wall_seconds": elapsed,
        "child_cpu_seconds": cpu_seconds,
        "peak_rss_kib": peak_rss_kib,
        "stdout_bytes": len(stdout.encode()),
        "stderr_bytes": len(stderr.encode()),
    }
    sync_counts: dict[str, int] = {}
    sync_elapsed_ns: dict[str, int] = {}
    for line in stderr.splitlines():
        match = re.fullmatch(
            r"patchwork durability_sync kind=([a-z0-9_-]+) elapsed_ns=([0-9]+)",
            line.strip(),
        )
        if match:
            kind, elapsed_ns = match.groups()
            sync_counts[kind] = sync_counts.get(kind, 0) + 1
            sync_elapsed_ns[kind] = sync_elapsed_ns.get(kind, 0) + int(elapsed_ns)
    if sync_counts:
        measurement["durability_sync_counts"] = sync_counts
        measurement["durability_sync_elapsed_ns"] = sync_elapsed_ns
    measurements.append(measurement)
    return subprocess.CompletedProcess(command, return_code, stdout, stderr)


def run_pair(
    measurements: list[dict[str, Any]],
    patchwork_first: bool,
    git: tuple[str, list[str], Path, dict[str, str] | None, str],
    patchwork: tuple[str, list[str], Path, dict[str, str] | None, str],
) -> dict[str, subprocess.CompletedProcess[str]]:
    warm_files((git[2], patchwork[2]))
    commands = [("git", git), ("patchwork", patchwork)]
    if patchwork_first:
        commands.reverse()
    results: dict[str, subprocess.CompletedProcess[str]] = {}
    for tool, (binary, arguments, cwd, environment, operation) in commands:
        results[tool] = run(
            measurements, tool, operation, binary, arguments, cwd, environment
        )
    return results


def warm_files(roots: tuple[Path, Path]) -> None:
    """Read repository files before each pair to establish a warm-cache trial."""
    for root in roots:
        for current, dirs, files in os.walk(root, followlinks=False):
            current_path = Path(current)
            dirs[:] = [
                name
                for name in dirs
                if not (current_path / name).is_symlink()
            ]
            for name in files:
                path = current_path / name
                if path.is_symlink():
                    continue
                try:
                    with path.open("rb") as source:
                        while source.read(1024 * 1024):
                            pass
                except OSError as error:
                    raise RuntimeError(f"could not warm benchmark file {path}: {error}") from error


def file_payload(
    index: int, revision: int, size: int, profile: str, change_mode: str
) -> bytes:
    selected_profile = profile
    if profile == "mixed":
        selected_profile = "binary" if index % 4 == 0 else "text"
    if selected_profile == "binary":
        base_revision = revision if change_mode == "full-rewrite" else 0
        seed = f"patchwork-corpus-v1:{index}:revision:{base_revision}".encode()
        payload = bytearray(hashlib.shake_256(seed).digest(size))
        if change_mode == "sparse-edit" and revision:
            edit_length = min(64, size)
            offset = (revision * 4093 + index * 257) % max(1, size - edit_length + 1)
            edit = hashlib.shake_256(
                f"patchwork-sparse-edit-v1:{index}:{revision}".encode()
            ).digest(edit_length)
            payload[offset : offset + edit_length] = edit
        return bytes(payload)

    if change_mode == "full-rewrite":
        line = f"item={index} revision={revision} source=sample module=workflow\n".encode()
        return (line * ((size + len(line) - 1) // len(line)))[:size]

    line = f"item={index:05} revision=0000 source=sample module=workflow row={{row:04}}\n"
    line_length = len(line.format(row=0).encode())
    line_count = max(1, (size + line_length - 1) // line_length)
    lines = [
        f"item={index:05} revision=0000 source=sample module=workflow row={row:04}\n"
        for row in range(line_count)
    ]
    if revision:
        selected_row = (revision * 7 + index) % line_count
        lines[selected_row] = (
            f"item={index:05} revision={revision:04} source=sample module=workflow row={selected_row:04}\n"
        )
    payload = "".join(lines).encode()
    return payload[:size]


def write_corpus(
    root: Path,
    files: int,
    bytes_per_file: int,
    fixture: Path,
    profile: str,
    change_mode: str,
) -> list[str]:
    paths: list[str] = []
    for index in range(files):
        relative = Path("src") / "corpus" / f"item-{index:05}.dat"
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(file_payload(index, 0, bytes_per_file, profile, change_mode))
        paths.append(relative.as_posix())
    for source in sorted(fixture.rglob("*")):
        if not source.is_file() or "target" in source.parts or source.name.startswith("."):
            continue
        relative = Path("sample-codebase") / source.relative_to(fixture)
        if relative.name in ("Cargo.toml.in", "Cargo.lock.in"):
            relative = relative.with_suffix("")
        target = root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        paths.append(relative.as_posix())
    return paths


def mutate_corpus(root: Path, paths: list[str], selected: list[int], revision: int,
                  bytes_per_file: int, profile: str, change_mode: str) -> None:
    for index in selected:
        path = root / paths[index]
        path.write_bytes(file_payload(index, revision, bytes_per_file, profile, change_mode))


def storage_usage(paths: list[Path]) -> dict[str, int]:
    logical_bytes = 0
    allocated_block_bytes = 0
    for root in paths:
        if not root.exists():
            continue
        if root.is_symlink():
            metadata = root.lstat()
            logical_bytes += len(os.readlink(root).encode())
            allocated_block_bytes += getattr(metadata, "st_blocks", 0) * 512
            continue
        if root.is_file():
            metadata = root.stat()
            logical_bytes += metadata.st_size
            allocated_block_bytes += getattr(metadata, "st_blocks", 0) * 512
            continue
        for current, dirs, files in os.walk(root, followlinks=False):
            current_path = Path(current)
            dirs[:] = [name for name in dirs if not (current_path / name).is_symlink()]
            for name in files:
                path = current_path / name
                try:
                    if path.is_symlink():
                        logical_bytes += len(os.readlink(path).encode())
                        metadata = path.lstat()
                    else:
                        metadata = path.stat()
                        logical_bytes += metadata.st_size
                    allocated_block_bytes += getattr(metadata, "st_blocks", 0) * 512
                except OSError:
                    pass
    return {
        "logical_bytes": logical_bytes,
        "allocated_block_bytes_estimate": allocated_block_bytes,
    }


def storage_breakdown(root: Path, control_name: str) -> dict[str, dict[str, int]]:
    control = root / control_name
    total = storage_usage([root])
    control_usage = storage_usage([control]) if control.is_dir() else {
        "logical_bytes": 0,
        "allocated_block_bytes_estimate": 0,
    }
    result = {
        "working_files": {
            metric: total[metric] - control_usage[metric]
            for metric in total
        },
        "control_total": control_usage,
    }
    if control.is_dir():
        for item in sorted(control.iterdir(), key=lambda path: path.name):
            result[f"control/{item.name}"] = storage_usage([item])
            if item.is_dir() and not item.is_symlink():
                for nested in sorted(item.iterdir(), key=lambda path: path.name):
                    result[f"control/{item.name}/{nested.name}"] = storage_usage([nested])
    return result


def median(values: list[float]) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    middle = len(ordered) // 2
    if len(ordered) % 2:
        return ordered[middle]
    return (ordered[middle - 1] + ordered[middle]) / 2


def percentile(values: list[float], percent: float) -> float | None:
    """Return a nearest-rank percentile, matching the parallel benchmark reports."""
    if not values:
        return None
    ordered = sorted(values)
    position = max(0, min(len(ordered) - 1, int((percent / 100) * len(ordered) + 0.999999) - 1))
    return ordered[position]


def summarize(measurements: list[dict[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    keys = sorted({(item["tool"], item["operation"]) for item in measurements})
    for tool, operation in keys:
        items = [item for item in measurements if item["tool"] == tool and item["operation"] == operation]
        metrics = {
            "wall_seconds": [item["wall_seconds"] for item in items],
            "child_cpu_seconds": [
                item["child_cpu_seconds"]
                for item in items
                if item["child_cpu_seconds"] is not None
            ],
            "peak_rss_kib": [
                item["peak_rss_kib"]
                for item in items
                if item["peak_rss_kib"] is not None
            ],
        }
        result.setdefault(tool, {})[operation] = {
            "runs": len(items),
            **{
                f"median_{name}": median(values)
                for name, values in metrics.items()
            },
            **{
                f"p95_{name}": percentile(values, 95)
                for name, values in metrics.items()
            },
            **{
                f"min_{name}": min(values) if values else None
                for name, values in metrics.items()
            },
            **{
                f"max_{name}": max(values) if values else None
                for name, values in metrics.items()
            },
        }
    return result


def summarize_storage(storage_runs: list[dict[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for tool in ("git", "patchwork"):
        result[tool] = {}
        for category in ("control_and_primary_working_directory", "additional_isolated_workspaces"):
            result[tool][category] = {}
            for metric in ("logical_bytes", "allocated_block_bytes_estimate"):
                values = [
                    run["storage_bytes"][tool][category][metric]
                    for run in storage_runs
                ]
                result[tool][category][f"median_{metric}"] = median(values)
                result[tool][category][f"min_{metric}"] = min(values)
                result[tool][category][f"max_{metric}"] = max(values)
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/patchwork"))
    parser.add_argument("--git", default="git")
    parser.add_argument("--files", type=int, default=500)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--revisions", type=int, default=8)
    parser.add_argument("--edited-files-per-revision", type=int, default=10)
    parser.add_argument("--worklooms", type=int, default=8)
    parser.add_argument(
        "--runs",
        type=int,
        default=3,
        help="independent repository runs; matched operations alternate which tool runs first",
    )
    parser.add_argument("--content-profile", choices=["mixed", "text", "binary"], default="mixed")
    parser.add_argument(
        "--revision-change-mode",
        choices=["full-rewrite", "sparse-edit"],
        default="full-rewrite",
        help="rewrite selected files or change a small deterministic region per revision",
    )
    parser.add_argument(
        "--swatch-shard-width",
        type=int,
        choices=[1, 2],
        default=1,
        help="Patchwork single-swatch directory width in hexadecimal ID characters (default: current one-character layout)",
    )
    parser.add_argument(
        "--swatch-pack-threshold-bytes",
        type=int,
        choices=[4096, 16384, 65536],
        default=65536,
        help="experimental minimum file/symlink size stored in a swatch pack",
    )
    parser.add_argument(
        "--swatch-sync-workers",
        type=int,
        choices=[1, 2, 4, 8, 16, 32],
        help="experimental Patchwork worker cap for syncing individual swatches",
    )
    parser.add_argument(
        "--sync-swatch-collection",
        action="store_true",
        help="experimental conservative mode that also syncs the swatch collection after publication",
    )
    parser.add_argument(
        "--fragment-storage",
        action="store_true",
        help="write large file swatches using experimental content-defined fragments",
    )
    parser.add_argument(
        "--small-file-fragments",
        action="store_true",
        help="experiment with 4–64 KiB file swatches using smaller content-defined fragments",
    )
    parser.add_argument(
        "--loom-source-reuse",
        choices=["on", "off"],
        default="on",
        help="enable or disable verified reuse of matching source Workloom files",
    )
    parser.add_argument(
        "--first-tool",
        choices=["git", "patchwork"],
        default="git",
        help="tool order for the first run; subsequent runs alternate order",
    )
    parser.add_argument(
        "--trace-durability",
        action="store_true",
        help="include per-command sync counts and elapsed time; traced wall times are diagnostic only",
    )
    parser.add_argument(
        "--fixture",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "fixtures/sample-codebase",
        help="small real codebase copied into both benchmark repositories",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if (
        args.files < 1
        or args.bytes_per_file < 1
        or args.revisions < 0
        or args.worklooms < 0
        or args.runs < 1
    ):
        parser.error(
            "files, bytes-per-file, and runs must be positive; revisions and worklooms cannot be negative"
        )
    if not args.fixture.is_dir():
        parser.error(f"fixture directory does not exist: {args.fixture}")
    patchwork = executable(args.patchwork, "Patchwork")
    git = executable(args.git, "Git")
    patchwork_env = os.environ.copy()
    patchwork_env["PATCHWORK_EXPERIMENTAL_SWATCH_SHARD_WIDTH"] = str(
        args.swatch_shard_width
    )
    patchwork_env["PATCHWORK_EXPERIMENTAL_SWATCH_PACK_THRESHOLD_BYTES"] = str(
        args.swatch_pack_threshold_bytes
    )
    if args.fragment_storage:
        patchwork_env["PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE"] = "1"
    else:
        patchwork_env.pop("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE", None)
    if args.small_file_fragments:
        patchwork_env["PATCHWORK_EXPERIMENTAL_SMALL_FILE_FRAGMENTS"] = "1"
    else:
        patchwork_env.pop("PATCHWORK_EXPERIMENTAL_SMALL_FILE_FRAGMENTS", None)
    patchwork_env["PATCHWORK_EXPERIMENTAL_LOOM_SOURCE_REUSE"] = args.loom_source_reuse
    if args.trace_durability:
        patchwork_env["PATCHWORK_TRACE_DURABILITY"] = "1"
    else:
        patchwork_env.pop("PATCHWORK_TRACE_DURABILITY", None)
    if args.sync_swatch_collection:
        patchwork_env["PATCHWORK_EXPERIMENTAL_SYNC_SWATCH_COLLECTION"] = "always"
    else:
        patchwork_env.pop("PATCHWORK_EXPERIMENTAL_SYNC_SWATCH_COLLECTION", None)
    if args.swatch_sync_workers is not None:
        patchwork_env["PATCHWORK_SWATCH_SYNC_WORKERS"] = str(
            args.swatch_sync_workers
        )
    else:
        patchwork_env.pop("PATCHWORK_SWATCH_SYNC_WORKERS", None)
    edited_count = min(args.files, max(1, args.edited_files_per_revision))
    selected = list(range(edited_count))
    measurements: list[dict[str, Any]] = []
    storage_runs: list[dict[str, Any]] = []
    for run_index in range(args.runs):
        patchwork_first = (run_index % 2 == 0) == (args.first_tool == "patchwork")
        run_measurements_start = len(measurements)
        with tempfile.TemporaryDirectory(prefix=f"patchwork-benchmark-{run_index + 1}-") as temp:
            root = Path(temp)
            git_root = root / "git-repository"
            patchwork_root = root / "patchwork-repository"
            git_root.mkdir()
            patchwork_root.mkdir()
            paths = write_corpus(
                git_root,
                args.files,
                args.bytes_per_file,
                args.fixture,
                args.content_profile,
                args.revision_change_mode,
            )
            write_corpus(
                patchwork_root,
                args.files,
                args.bytes_per_file,
                args.fixture,
                args.content_profile,
                args.revision_change_mode,
            )
            git_env = os.environ.copy()
            git_env.update({
                "GIT_AUTHOR_NAME": "Patchwork Benchmark",
                "GIT_AUTHOR_EMAIL": "benchmark@example.invalid",
                "GIT_COMMITTER_NAME": "Patchwork Benchmark",
                "GIT_COMMITTER_EMAIL": "benchmark@example.invalid",
            })

            run_pair(
                measurements, patchwork_first,
                (git, ["init", "-q"], git_root, git_env, "initialize"),
                (patchwork, ["init"], patchwork_root, patchwork_env, "initialize"),
            )
            run(measurements, "git", "configure", git,
                ["config", "core.autocrlf", "false"], git_root, git_env)
            run_pair(
                measurements, patchwork_first,
                (git, ["add", "--all"], git_root, git_env, "baseline-add"),
                (patchwork, ["include", *paths], patchwork_root, patchwork_env, "baseline-include"),
            )
            run_pair(
                measurements, patchwork_first,
                (git, ["commit", "-q", "-m", "baseline"], git_root, git_env, "baseline-record"),
                (patchwork, ["record", "-m", "baseline"], patchwork_root, patchwork_env, "baseline-record"),
            )

            for revision in range(1, args.revisions + 1):
                mutate_corpus(
                    git_root,
                    paths,
                    selected,
                    revision,
                    args.bytes_per_file,
                    args.content_profile,
                    args.revision_change_mode,
                )
                mutate_corpus(
                    patchwork_root,
                    paths,
                    selected,
                    revision,
                    args.bytes_per_file,
                    args.content_profile,
                    args.revision_change_mode,
                )
                run_pair(
                    measurements, patchwork_first,
                    (git, ["add", "--all"], git_root, git_env, "revision-add"),
                    (patchwork, ["include", *[paths[index] for index in selected]], patchwork_root, patchwork_env, "revision-include"),
                )
                run_pair(
                    measurements, patchwork_first,
                    (git, ["commit", "-q", "-m", f"revision {revision}"], git_root, git_env, "revision-record"),
                    (patchwork, ["record", "-m", f"revision {revision}"], patchwork_root, patchwork_env, "revision-record"),
                )

            git_workers: list[Path] = []
            patchwork_workers: list[Path] = []
            git_head = run(measurements, "git", "head", git, ["rev-parse", "HEAD"], git_root, git_env).stdout.strip()
            for index in range(args.worklooms):
                git_path = root / "git-workspaces" / f"worker-{index:03}"
                patchwork_path = root / "patchwork-worklooms" / f"worker-{index:03}"
                git_path.parent.mkdir(parents=True, exist_ok=True)
                patchwork_path.parent.mkdir(parents=True, exist_ok=True)
                run_pair(
                    measurements, patchwork_first,
                    (git, ["worktree", "add", "--quiet", "--detach", str(git_path), git_head], git_root, git_env, "workspace-create"),
                    (patchwork, ["loom", "create", "--name", f"worker-{index:03}", "--from-thread", "weft", "--path", str(patchwork_path)], patchwork_root, patchwork_env, "workloom-create"),
                )
                git_workers.append(git_path)
                patchwork_workers.append(patchwork_path)

            run_pair(
                measurements, patchwork_first,
                (git, ["status", "--porcelain"], git_root, git_env, "status"),
                (patchwork, ["status", "--json"], patchwork_root, patchwork_env, "status"),
            )
            run_pair(
                measurements, patchwork_first,
                (git, ["status", "--porcelain"], git_root, git_env, "status-repeat"),
                (patchwork, ["status", "--json"], patchwork_root, patchwork_env, "status-repeat"),
            )
            edited_path = paths[selected[0]]
            status_payload = hashlib.shake_256(
                f"patchwork-status-edit:{run_index}:{edited_path}".encode()
            ).digest(args.bytes_per_file)
            (git_root / edited_path).write_bytes(status_payload)
            (patchwork_root / edited_path).write_bytes(status_payload)
            run_pair(
                measurements, patchwork_first,
                (git, ["status", "--porcelain"], git_root, git_env, "status-after-edit"),
                (patchwork, ["status", "--json"], patchwork_root, patchwork_env, "status-after-edit"),
            )
            run_pair(
                measurements, patchwork_first,
                (git, ["status", "--porcelain"], git_root, git_env, "status-repeat-after-edit"),
                (patchwork, ["status", "--json"], patchwork_root, patchwork_env, "status-repeat-after-edit"),
            )
            run_pair(
                measurements, patchwork_first,
                (git, ["log", "--all", "--format=%H%x09%P%x09%ct%x09%s"], git_root, git_env, "history"),
                (patchwork, ["history", "--summary", "--json", "--limit", "50"], patchwork_root, patchwork_env, "history"),
            )

            # Storage comparison should include Git's packed representation,
            # not leave its history as one loose compressed object per version.
            subprocess.run(
                [git, "gc", "--prune=now", "--quiet"],
                cwd=git_root,
                env=git_env,
                check=True,
                capture_output=True,
                text=True,
            )

            storage_runs.append({
                "run": run_index + 1,
                "first_tool": "patchwork" if patchwork_first else "git",
                "storage_bytes": {
                    "git": {
                        "control_and_primary_working_directory": storage_usage([git_root]),
                        "additional_isolated_workspaces": storage_usage(git_workers),
                    },
                    "patchwork": {
                        "control_and_primary_working_directory": storage_usage([patchwork_root]),
                        "additional_isolated_workspaces": storage_usage(patchwork_workers),
                    },
                },
                "storage_breakdown": {
                    "git": storage_breakdown(git_root, ".git"),
                    "patchwork": storage_breakdown(patchwork_root, ".patchwork"),
                },
            })
        for item in measurements[run_measurements_start:]:
            item["run"] = run_index + 1
            item["first_tool"] = "patchwork" if patchwork_first else "git"

    patchwork_help = subprocess.run(
        [patchwork, "help"], check=True, text=True, capture_output=True
    ).stdout.splitlines()[0]
    payload = {
        "schema_version": 2,
        "benchmark": "patchwork-vs-git-local-history-and-workloom-baseline",
        "environment": {
            "platform": platform.platform(),
            "python": sys.version.split()[0],
            "git_version": subprocess.run([git, "--version"], check=True, text=True, capture_output=True).stdout.strip(),
            "durability_trace_enabled": args.trace_durability,
            "swatch_shard_width": args.swatch_shard_width,
            "swatch_pack_threshold_bytes": args.swatch_pack_threshold_bytes,
            "swatch_sync_workers": args.swatch_sync_workers,
            "sync_swatch_collection": args.sync_swatch_collection,
            "fragment_storage": args.fragment_storage,
            "small_file_fragments": args.small_file_fragments,
            "loom_source_reuse": args.loom_source_reuse,
            "single_swatch_compression": os.environ.get(
                "PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION", "off (default)"
            ),
            "loom_materialization_workers": (
                "disabled; 2 (single swatches)"
                if args.loom_source_reuse == "off"
                else os.environ.get(
                    "PATCHWORK_EXPERIMENTAL_LOOM_MATERIALIZATION_WORKERS",
                    "8 (source reuse), 2 (single swatches)",
                )
            ),
            "first_tool": args.first_tool,
            "git_storage_maintenance": "git gc --prune=now --quiet after all timed operations and before storage measurement",
            "patchwork_cli": patchwork_help,
            "filesystem_and_cache_state": "before each matched command pair the harness reads all regular files in both repositories with a 1 MiB buffer to attempt a warm-cache baseline; host page-cache eviction and residency remain uncontrolled; command order alternates across runs",
        },
        "configuration": {
            "runs": args.runs,
            "files": args.files,
            "fixture_files": sum(1 for path in args.fixture.rglob("*") if path.is_file() and "target" not in path.parts and not path.name.startswith(".")),
            "bytes_per_file": args.bytes_per_file,
            "content_profile": args.content_profile,
            "revision_change_mode": args.revision_change_mode,
            "swatch_shard_width": args.swatch_shard_width,
            "swatch_pack_threshold_bytes": args.swatch_pack_threshold_bytes,
            "swatch_sync_workers": args.swatch_sync_workers,
            "sync_swatch_collection": args.sync_swatch_collection,
            "fragment_storage": args.fragment_storage,
            "small_file_fragments": args.small_file_fragments,
            "loom_source_reuse": args.loom_source_reuse,
            "first_tool": args.first_tool,
            "revisions": args.revisions,
            "edited_files_per_revision": edited_count,
            "worklooms": args.worklooms,
            "workload_note": "Each run uses fresh repositories with the same latest revision; matched operations alternate tool order by run; workers are not edited concurrently",
        },
        "storage_bytes": storage_runs[-1]["storage_bytes"],
        "storage_by_run": storage_runs,
        "storage_summary": summarize_storage(storage_runs),
        "measurements": measurements,
        "summary": summarize(measurements),
        "limitations": [
            "Before each matched pair, all regular files in both repositories are read outside the measured interval to attempt a warm-cache baseline; the host may still evict pages, so cache residency is not controlled.",
            "Generated corpus is deterministic mixed text and high-entropy data by default; fixture files add a small real source project.",
            "Peak RSS and child CPU use wait4 on POSIX; fallback platforms report these values as unavailable.",
            "Transfer, remote replication, energy, and concurrent edit throughput are not measured.",
            "Git storage is measured after git gc --prune=now --quiet, outside the timed command sequence, so it represents packed history rather than only loose objects.",
            "Allocated block bytes use st_blocks where available; copy-on-write and compression accounting varies by filesystem and may not represent unique physical extents.",
            "Git and Patchwork storage encodings differ; this measures current prototypes, not the final format.",
        ],
    }
    rendered = json.dumps(payload, indent=2, sort_keys=True)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered + "\n")
    print(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
