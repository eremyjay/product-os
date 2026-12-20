#!/usr/bin/env python3
"""Compare tracked-only and full status with many untracked paths."""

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


def prepare(command: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, check=False)
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {command!r}\n"
            f"{result.stderr.decode(errors='replace')}"
        )


def measure(command: list[str], cwd: Path) -> dict[str, float]:
    if not hasattr(os, "fork") or not hasattr(os, "wait4"):
        raise RuntimeError("per-child CPU/RSS measurements require POSIX wait4")
    started = time.perf_counter()
    pid = os.fork()
    if pid == 0:
        try:
            os.chdir(cwd)
            null = os.open(os.devnull, os.O_WRONLY)
            os.dup2(null, 1)
            os.dup2(null, 2)
            os.execvpe(command[0], command, os.environ)
        except BaseException:
            os._exit(127)
    _, status, usage = os.wait4(pid, 0)
    wall = time.perf_counter() - started
    return_code = os.waitstatus_to_exitcode(status)
    if return_code:
        raise RuntimeError(f"command exited {return_code}: {command!r}")
    rss_kib = usage.ru_maxrss / 1024 if sys.platform == "darwin" else usage.ru_maxrss
    return {
        "wall_seconds": wall,
        "child_cpu_seconds": usage.ru_utime + usage.ru_stime,
        "peak_rss_kib": float(rss_kib),
    }


def create_fixture(pw: Path, git: Path, files: int) -> tuple[tempfile.TemporaryDirectory, Path, Path]:
    temp = tempfile.TemporaryDirectory(prefix="patchwork-untracked-status-")
    root = Path(temp.name)
    pw_root = root / "patchwork"
    git_root = root / "git"
    pw_root.mkdir()
    git_root.mkdir()
    payload = "generated status workload\n"
    (pw_root / "tracked.txt").write_text("tracked baseline\n")
    (git_root / "tracked.txt").write_text("tracked baseline\n")
    prepare([str(pw), "init"], pw_root)
    prepare([str(pw), "include", "tracked.txt"], pw_root)
    prepare([str(pw), "record", "-m", "baseline"], pw_root)
    prepare([str(git), "init", "--quiet", "-b", "main"], git_root)
    git_env = os.environ | {
        "GIT_AUTHOR_NAME": "Patchwork Benchmark",
        "GIT_AUTHOR_EMAIL": "benchmark@example.invalid",
        "GIT_COMMITTER_NAME": "Patchwork Benchmark",
        "GIT_COMMITTER_EMAIL": "benchmark@example.invalid",
    }
    prepare([str(git), "add", "tracked.txt"], git_root, git_env)
    prepare([str(git), "commit", "--quiet", "-m", "baseline"], git_root, git_env)
    for index in range(files):
        relative = Path("generated") / f"file-{index:06}.txt"
        for repo in (pw_root, git_root):
            target = repo / relative
            target.parent.mkdir(exist_ok=True)
            target.write_text(payload)
    return temp, pw_root, git_root


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", type=Path, required=True, help="pw executable")
    parser.add_argument("--git", type=Path, required=True, help="Git executable")
    parser.add_argument("--shim", type=Path, required=True, help="optional Patchwork git shim")
    parser.add_argument("--files", type=int, default=5000)
    parser.add_argument("--runs", type=int, default=7)
    args = parser.parse_args()
    if min(args.files, args.runs) < 1:
        parser.error("files and runs must be positive")

    pw = args.patchwork.resolve()
    git = args.git.resolve()
    shim = args.shim.resolve()
    _temp, pw_root, git_root = create_fixture(pw, git, args.files)
    commands = {
        "patchwork_tracked_only": ([str(shim), "status", "--porcelain=v1", "--untracked-files=no"], pw_root),
        "git_tracked_only": ([str(git), "status", "--porcelain=v1", "--untracked-files=no"], git_root),
        "patchwork_all": ([str(shim), "status", "--porcelain=v1"], pw_root),
        "git_all": ([str(git), "status", "--porcelain=v1"], git_root),
    }
    results = {name: [] for name in commands}
    names = list(commands)
    for name in names:
        command, cwd = commands[name]
        measure(command, cwd)
    for run in range(args.runs):
        order = names[run % len(names) :] + names[: run % len(names)]
        for name in order:
            command, cwd = commands[name]
            results[name].append(measure(command, cwd))

    summary = {
        name: {
            metric: round(statistics.median(sample[metric] for sample in samples), 6)
            for metric in ("wall_seconds", "child_cpu_seconds", "peak_rss_kib")
        }
        for name, samples in results.items()
    }
    print(json.dumps({"files": args.files, "runs": args.runs, "warmup_per_command": 1, "median": summary, "samples": results}, indent=2))


if __name__ == "__main__":
    main()
