#!/usr/bin/env python3
"""Measure paired concurrent records from Git working directories and Worklooms."""

from __future__ import annotations

import argparse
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

from compare_with_git import executable, warm_files, write_corpus


def invoke(binary: str, args: list[str], cwd: Path, env: dict[str, str] | None = None) -> str:
    result = subprocess.run(
        [binary, *args], cwd=cwd, env=env, capture_output=True, text=True
    )
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {binary} {' '.join(args)}\n{result.stderr}"
        )
    return result.stdout


def percentile(values: list[float], percent: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    position = max(0, min(len(ordered) - 1, int((percent / 100) * len(ordered) + 0.999999) - 1))
    return ordered[position]


def run_parallel(
    commands: list[tuple[str, list[str], Path, dict[str, str] | None]],
) -> dict[str, Any]:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("parallel child CPU/RSS measurement currently requires POSIX wait4")

    started = time.perf_counter()
    children: dict[int, tuple[float, str, tempfile._TemporaryFileWrapper[Any] | Any]] = {}
    for binary, args, cwd, env in commands:
        stderr_file = tempfile.TemporaryFile()
        pid = os.fork()
        if pid == 0:
            try:
                os.chdir(cwd)
                with open(os.devnull, "wb") as sink:
                    os.dup2(sink.fileno(), 1)
                os.dup2(stderr_file.fileno(), 2)
                os.execvpe(binary, [binary, *args], env or os.environ)
            except BaseException as error:
                os.write(2, f"benchmark launch failed: {error}\n".encode())
                os._exit(127)
        children[pid] = (time.perf_counter(), " ".join([binary, *args]), stderr_file)

    process_results = []
    failures = []
    active = set(children)
    while active:
        try:
            pid, status, usage = os.wait4(-1, 0)
        except InterruptedError:
            continue
        if pid not in active:
            continue
        active.remove(pid)
        process_started, command, stderr_file = children[pid]
        stderr_file.seek(0)
        stderr = stderr_file.read().decode(errors="replace")
        stderr_file.close()
        return_code = os.waitstatus_to_exitcode(status)
        rss = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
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
        process_results.append({
            "wall_seconds": time.perf_counter() - process_started,
            "child_cpu_seconds": usage.ru_utime + usage.ru_stime,
            "peak_rss_kib": rss,
            "durability_sync_counts": sync_counts,
            "durability_sync_elapsed_ns": sync_elapsed_ns,
        })
        if return_code:
            failures.append(f"parallel command failed ({return_code}): {command}\n{stderr}")

    if failures:
        raise RuntimeError("\n".join(failures))

    result = {
        "total_wall_seconds": time.perf_counter() - started,
        "child_cpu_seconds_sum": sum(item["child_cpu_seconds"] for item in process_results),
        "sum_child_peak_rss_kib": sum(item["peak_rss_kib"] for item in process_results),
        "max_child_peak_rss_kib": max(item["peak_rss_kib"] for item in process_results),
        "child_wall_seconds": [item["wall_seconds"] for item in process_results],
    }
    sync_counts: dict[str, int] = {}
    sync_elapsed_ns: dict[str, int] = {}
    for item in process_results:
        for kind, count in item["durability_sync_counts"].items():
            sync_counts[kind] = sync_counts.get(kind, 0) + count
        for kind, elapsed_ns in item["durability_sync_elapsed_ns"].items():
            sync_elapsed_ns[kind] = sync_elapsed_ns.get(kind, 0) + elapsed_ns
    if sync_counts:
        result["durability_sync_counts"] = sync_counts
        result["durability_sync_elapsed_ns"] = sync_elapsed_ns
    return result


def parse_parallelism(value: str) -> list[int]:
    try:
        levels = [int(item) for item in value.split(",")]
    except ValueError as error:
        raise argparse.ArgumentTypeError("parallelism must be comma-separated positive integers") from error
    if not levels or any(level < 1 for level in levels) or len(set(levels)) != len(levels):
        raise argparse.ArgumentTypeError("parallelism levels must be unique positive integers")
    return levels


def summarize(measurements: list[dict[str, Any]], levels: list[int]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for tool in ("git", "patchwork"):
        one_writer = [
            item["total_wall_seconds"]
            for item in measurements
            if item["tool"] == tool and item["parallelism"] == 1
        ]
        baseline = percentile(one_writer, 50)
        result[tool] = {}
        for level in levels:
            items = [
                item for item in measurements
                if item["tool"] == tool and item["parallelism"] == level
            ]
            total_wall = [item["total_wall_seconds"] for item in items]
            child_wall = [
                child_wall
                for item in items
                for child_wall in item["child_wall_seconds"]
            ]
            child_cpu = [item["child_cpu_seconds_sum"] for item in items]
            max_rss = [item["max_child_peak_rss_kib"] for item in items]
            result[tool][str(level)] = {
                "runs": len(items),
                "median_total_wall_seconds": percentile(total_wall, 50),
                "p95_total_wall_seconds": percentile(total_wall, 95),
                "median_child_wall_seconds": percentile(child_wall, 50),
                "p95_child_wall_seconds": percentile(child_wall, 95),
                "median_child_cpu_seconds_sum": percentile(child_cpu, 50),
                "median_max_child_peak_rss_kib": percentile(max_rss, 50),
                "throughput_speedup_vs_one_writer": (
                    level * baseline / percentile(total_wall, 50)
                    if baseline and percentile(total_wall, 50)
                    else None
                ),
            }
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=str(Path(__file__).resolve().parents[1] / "target/release/patchwork"))
    parser.add_argument("--git", default="git")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--parallelism", type=parse_parallelism, default=parse_parallelism("1,2,4,8"))
    parser.add_argument("--files", type=int, default=50)
    parser.add_argument("--bytes-per-file", type=int, default=4096)
    parser.add_argument("--payload-bytes", type=int, default=4096)
    parser.add_argument("--content-profile", choices=["mixed", "text", "binary"], default="mixed")
    parser.add_argument(
        "--trace-durability",
        action="store_true",
        help="aggregate Patchwork file and directory sync counts and cumulative time; trace overhead is diagnostic",
    )
    parser.add_argument(
        "--fixture",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "examples/sample-codebase",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.runs < 1 or args.files < 1 or args.bytes_per_file < 1 or args.payload_bytes < 1:
        parser.error("runs, files, bytes-per-file, and payload-bytes must be positive")
    if 1 not in args.parallelism:
        parser.error("parallelism must include 1 to compute throughput speedup")
    if not args.fixture.is_dir():
        parser.error(f"fixture directory does not exist: {args.fixture}")
    patchwork = executable(args.patchwork, "Patchwork")
    git = executable(args.git, "Git")
    git_env = os.environ.copy()
    for name in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY"):
        git_env.pop(name, None)
    git_env.update({
        "GIT_AUTHOR_NAME": "Patchwork Benchmark",
        "GIT_AUTHOR_EMAIL": "benchmark@example.invalid",
        "GIT_COMMITTER_NAME": "Patchwork Benchmark",
        "GIT_COMMITTER_EMAIL": "benchmark@example.invalid",
    })
    patchwork_env = os.environ.copy()
    if args.trace_durability:
        patchwork_env["PATCHWORK_TRACE_DURABILITY"] = "1"
    else:
        patchwork_env.pop("PATCHWORK_TRACE_DURABILITY", None)

    measurements: list[dict[str, Any]] = []
    for run_index in range(args.runs):
        with tempfile.TemporaryDirectory(prefix=f"patchwork-parallel-{run_index + 1}-") as temp:
            root = Path(temp)
            git_root = root / "git-repository"
            patchwork_root = root / "patchwork-repository"
            git_root.mkdir()
            patchwork_root.mkdir()
            # This scenario writes independent new worker files; full-rewrite
            # selects the stable revision-zero baseline for the shared corpus
            # writer, and no existing corpus file is mutated during the run.
            paths = write_corpus(
                git_root,
                args.files,
                args.bytes_per_file,
                args.fixture,
                args.content_profile,
                "full-rewrite",
            )
            write_corpus(
                patchwork_root,
                args.files,
                args.bytes_per_file,
                args.fixture,
                args.content_profile,
                "full-rewrite",
            )
            invoke(git, ["init", "-q"], git_root, git_env)
            invoke(git, ["config", "core.autocrlf", "false"], git_root, git_env)
            invoke(git, ["add", "--all"], git_root, git_env)
            invoke(git, ["commit", "-q", "-m", "baseline"], git_root, git_env)
            invoke(patchwork, ["init"], patchwork_root)
            invoke(patchwork, ["include", *paths], patchwork_root)
            invoke(patchwork, ["record", "-m", "baseline"], patchwork_root)
            git_tip = invoke(git, ["rev-parse", "HEAD"], git_root, git_env).strip()
            base_thread_revisions = invoke(patchwork, ["thread", "list", "--json"], patchwork_root)
            base_revision = next(
                item["revision"] for item in json.loads(base_thread_revisions)["threads"]
                if item["name"] == "weft"
            )

            cohorts: dict[int, dict[str, list[Path]]] = {
                level: {"git": [], "patchwork": []} for level in args.parallelism
            }
            workloom_roots: list[Path] = []
            git_worktree_roots: list[Path] = []
            worker_index = 0
            for level in args.parallelism:
                for _ in range(level):
                    worker_name = f"agent-{worker_index:03}"
                    git_path = root / "git-workspaces" / worker_name
                    patchwork_path = root / "patchwork-worklooms" / worker_name
                    git_path.parent.mkdir(parents=True, exist_ok=True)
                    patchwork_path.parent.mkdir(parents=True, exist_ok=True)
                    invoke(git, ["worktree", "add", "--quiet", "--detach", str(git_path), git_tip], git_root, git_env)
                    invoke(patchwork, ["thread", "create", worker_name], patchwork_root)
                    invoke(
                        patchwork,
                        ["loom", "create", "--name", worker_name, "--from-thread", worker_name, "--path", str(patchwork_path)],
                        patchwork_root,
                    )
                    relative = f"parallel/worker-{worker_index:03}.txt"
                    line = f"worker={worker_index}\n".encode()
                    payload = (line * ((args.payload_bytes + len(line) - 1) // len(line)))[:args.payload_bytes]
                    for worker_root in (git_path, patchwork_path):
                        file_path = worker_root / relative
                        file_path.parent.mkdir(parents=True, exist_ok=True)
                        file_path.write_bytes(payload)
                    invoke(git, ["add", relative], git_path, git_env)
                    invoke(patchwork, ["include", relative], patchwork_path)
                    cohorts[level]["git"].append(git_path)
                    cohorts[level]["patchwork"].append(patchwork_path)
                    git_worktree_roots.append(git_path)
                    workloom_roots.append(patchwork_path)
                    worker_index += 1

            for level_index, level in enumerate(args.parallelism):
                warmed_roots = tuple([git_root, *git_worktree_roots, patchwork_root, *workloom_roots])
                warm_files(warmed_roots)
                order = (run_index + level_index) % 2
                tools = ["git", "patchwork"] if order == 0 else ["patchwork", "git"]
                for tool in tools:
                    binary = git if tool == "git" else patchwork
                    environment = git_env if tool == "git" else patchwork_env
                    commands = [
                        (
                            binary,
                            ["commit", "-q", "-m", f"parallel {level} worker {index}"]
                            if tool == "git"
                            else ["record", "-m", f"parallel {level} worker {index}"],
                            directory,
                            environment,
                        )
                        for index, directory in enumerate(cohorts[level][tool])
                    ]
                    result = run_parallel(commands)
                    measurements.append({
                        "run": run_index + 1,
                        "tool": tool,
                        "parallelism": level,
                        "first_tool": tools[0],
                        **result,
                    })

            verification = json.loads(invoke(patchwork, ["thread", "list", "--json"], patchwork_root))["threads"]
            revisions = {item["name"]: item["revision"] for item in verification}
            for worker_name in revisions:
                if worker_name.startswith("agent-"):
                    if not revisions[worker_name] or revisions[worker_name] == base_revision:
                        raise RuntimeError(f"Patchwork worker thread did not advance: {worker_name}")
            invoke(patchwork, ["verify"], patchwork_root)
            invoke(git, ["fsck", "--full"], git_root, git_env)

    payload = {
        "schema_version": 1,
        "benchmark": "patchwork-vs-git-parallel-independent-records",
        "environment": {
            "platform": platform.platform(),
            "python": sys.version.split()[0],
            "git_version": subprocess.run([git, "--version"], check=True, text=True, capture_output=True).stdout.strip(),
            "patchwork_cli": subprocess.run([patchwork, "help"], check=True, text=True, capture_output=True).stdout.splitlines()[0],
            "cache_protocol": "all repository and working-directory files are read before each paired group; page-cache eviction and residency remain uncontrolled",
            "durability_trace_enabled": args.trace_durability,
        },
        "configuration": {
            "runs": args.runs,
            "parallelism": args.parallelism,
            "files": args.files,
            "bytes_per_file": args.bytes_per_file,
            "payload_bytes_per_worker": args.payload_bytes,
            "content_profile": args.content_profile,
            "fixture_files": sum(1 for path in args.fixture.rglob("*") if path.is_file() and "target" not in path.parts and not path.name.startswith(".")),
        },
        "measurements": measurements,
        "summary": summarize(measurements, args.parallelism),
        "limitations": [
        "Each worker records to an independent thread and Workloom; same-thread contention is covered by integration tests, not this throughput benchmark.",
            "The benchmark measures command-group wall time, aggregate child CPU, and per-child peak RSS; summed child peak RSS is not simultaneous process-group memory.",
            "Page-cache residency cannot be controlled on this host, and results include filesystem and process-startup costs.",
            "Transfer, energy, and unique physical extents are not measured.",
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
