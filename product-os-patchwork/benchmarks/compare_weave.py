#!/usr/bin/env python3
"""Compare native Patchwork weaving with Git merging on a large Rust source."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from compare_with_git import median, run as measure_command, summarize, warm_files
from smoke_sample_codebase import require_clean_status


PACKAGE_ROOT = Path(__file__).resolve().parents[1]


def executable(value: str, label: str) -> str:
    found = shutil.which(value) if os.path.sep not in value else value
    if not found or not Path(found).is_file():
        raise SystemExit(f"could not find {label} executable: {value}")
    return str(Path(found).resolve())


def command(
    arguments: list[str], cwd: Path, environment: dict[str, str]
) -> str:
    result = subprocess.run(
        arguments,
        cwd=cwd,
        env=environment,
        text=True,
        capture_output=True,
    )
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(arguments)}\n{result.stderr}"
        )
    return result.stdout


def add_function_markers(
    source: bytes, description: str, fractions: tuple[int, int], path: str
) -> tuple[bytes, list[str]]:
    lines = source.decode("utf-8").splitlines(keepends=True)
    anchors = [
        index
        for index, line in enumerate(lines)
        if line.lstrip().startswith(("fn ", "pub fn ", "pub(crate) fn "))
    ]
    if len(anchors) < 5:
        raise RuntimeError(f"not enough function anchors in {path}")
    selected = sorted({anchors[fraction * len(anchors) // 5] for fraction in fractions})
    markers = [
        f"// weave-benchmark {description} edit {number} in {path}.\n"
        for number in range(len(selected))
    ]
    for anchor, marker in reversed(list(zip(selected, markers))):
        lines.insert(anchor, marker)
    return "".join(lines).encode("utf-8"), [marker.rstrip("\n") for marker in markers]


def prepare_git(
    root: Path,
    files: dict[str, tuple[bytes, bytes, bytes]],
    git: str,
    environment: dict[str, str],
) -> None:
    root.mkdir(parents=True)
    for relative, (baseline, _, _) in files.items():
        destination = root / "src" / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(baseline)
    command([git, "init", "--quiet", "--initial-branch=main"], root, environment)
    paths = [f"src/{relative}" for relative in files]
    command([git, "add", *paths], root, environment)
    command([git, "commit", "--quiet", "-m", "baseline"], root, environment)
    command([git, "switch", "--quiet", "--create", "topic"], root, environment)
    for relative, (_, _, topic_change) in files.items():
        (root / "src" / relative).write_bytes(topic_change)
    command([git, "add", *paths], root, environment)
    command([git, "commit", "--quiet", "-m", "topic edit"], root, environment)
    command([git, "switch", "--quiet", "main"], root, environment)
    for relative, (_, main_change, _) in files.items():
        (root / "src" / relative).write_bytes(main_change)
    command([git, "add", *paths], root, environment)
    command([git, "commit", "--quiet", "-m", "main edit"], root, environment)


def prepare_patchwork(
    root: Path,
    workloom: Path,
    files: dict[str, tuple[bytes, bytes, bytes]],
    patchwork: str,
    environment: dict[str, str],
) -> None:
    root.mkdir(parents=True)
    paths = [f"src/{relative}" for relative in files]
    for relative, (baseline, _, _) in files.items():
        destination = root / "src" / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(baseline)

    def pw(cwd: Path, *arguments: str) -> None:
        command([patchwork, *arguments], cwd, environment)

    pw(root, "init")
    pw(root, "include", *paths)
    pw(root, "record", "-m", "baseline")
    pw(root, "thread", "create", "topic")
    pw(
        root,
        "loom",
        "create",
        "--name",
        "topic",
        "--from-thread",
        "topic",
        "--path",
        str(workloom),
    )
    for relative, (_, main_change, _) in files.items():
        (root / "src" / relative).write_bytes(main_change)
    pw(root, "include", *paths)
    pw(root, "record", "-m", "main edit")
    for relative, (_, _, topic_change) in files.items():
        (workloom / "src" / relative).write_bytes(topic_change)
    pw(workloom, "include", *paths)
    pw(workloom, "record", "-m", "topic edit")
    require_clean_status(Path(patchwork), workloom, environment)


def verify_result(
    git_root: Path,
    patchwork_root: Path,
    git: str,
    patchwork: str,
    git_environment: dict[str, str],
    patchwork_environment: dict[str, str],
    files: dict[str, tuple[bytes, bytes, bytes]],
    markers: list[str],
) -> int:
    rendered: dict[str, bytes] = {}
    for relative in files:
        git_bytes = (git_root / "src" / relative).read_bytes()
        patchwork_bytes = (patchwork_root / "src" / relative).read_bytes()
        if git_bytes != patchwork_bytes:
            raise RuntimeError(
                f"Git merge and Patchwork weave produced different contents for {relative}"
            )
        rendered[relative] = git_bytes
    combined_text = "\n".join(contents.decode("utf-8") for contents in rendered.values())
    missing = [marker for marker in markers if marker not in combined_text]
    if missing:
        raise RuntimeError(f"woven code lost independent edits: {missing}")
    git_status = command([git, "status", "--porcelain"], git_root, git_environment)
    if git_status:
        raise RuntimeError(f"Git merge left a dirty repository: {git_status}")
    command([patchwork, "verify"], patchwork_root, patchwork_environment)
    require_clean_status(Path(patchwork), patchwork_root, patchwork_environment)
    return sum(map(len, rendered.values()))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patchwork", default=PACKAGE_ROOT / "target/release/pw", type=Path)
    parser.add_argument("--git", default="git")
    parser.add_argument("--source", default=PACKAGE_ROOT / "src/lib.rs", type=Path)
    parser.add_argument(
        "--files",
        type=int,
        default=1,
        help="number of equivalent large source files to weave in each fresh pair",
    )
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument(
        "--trace-durability",
        action="store_true",
        help="include Patchwork sync counts and cumulative durations; traced wall time is diagnostic",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    patchwork = executable(str(args.patchwork.expanduser()), "Patchwork")
    git = executable(args.git, "Git")
    if args.runs < 1:
        parser.error("--runs must be at least one")
    if args.files < 1:
        parser.error("--files must be at least one")
    source_path = args.source.expanduser().resolve()
    if not source_path.is_file():
        parser.error(f"source file does not exist: {source_path}")
    baseline = source_path.read_bytes()
    files: dict[str, tuple[bytes, bytes, bytes]] = {}
    markers: list[str] = []
    for file_index in range(args.files):
        relative = source_path.name
        if file_index:
            relative = (
                f"{source_path.stem}-weave-{file_index:03d}{source_path.suffix}"
            )
        main_change, main_markers = add_function_markers(
            baseline, "main", (1, 2), relative
        )
        topic_change, topic_markers = add_function_markers(
            baseline, "topic", (3, 4), relative
        )
        files[relative] = (baseline, main_change, topic_change)
        markers.extend(main_markers + topic_markers)
    git_environment = os.environ.copy()
    git_environment.update(
        {
            "GIT_AUTHOR_NAME": "Patchwork Weave Benchmark",
            "GIT_AUTHOR_EMAIL": "benchmark@example.invalid",
            "GIT_COMMITTER_NAME": "Patchwork Weave Benchmark",
            "GIT_COMMITTER_EMAIL": "benchmark@example.invalid",
            "GIT_TERMINAL_PROMPT": "0",
        }
    )
    patchwork_environment = os.environ.copy()
    patchwork_environment.pop("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE", None)
    if args.trace_durability:
        patchwork_environment["PATCHWORK_TRACE_DURABILITY"] = "1"
    else:
        patchwork_environment.pop("PATCHWORK_TRACE_DURABILITY", None)

    measurements: list[dict[str, Any]] = []
    result_sizes: list[int] = []
    with tempfile.TemporaryDirectory(prefix="patchwork-weave-compare-") as temporary:
        root = Path(temporary)
        for run_index in range(args.runs):
            pair_start = len(measurements)
            git_root = root / f"git-{run_index}"
            patchwork_root = root / f"patchwork-{run_index}"
            workloom = root / f"workloom-{run_index}"
            prepare_git(
                git_root,
                files,
                git,
                git_environment,
            )
            prepare_patchwork(
                patchwork_root,
                workloom,
                files,
                patchwork,
                patchwork_environment,
            )
            warm_files((git_root, patchwork_root))
            operations = [
                (
                    "git",
                    git,
                    ["merge", "--quiet", "--no-edit", "--no-ff", "topic"],
                    git_root,
                    git_environment,
                    "merge",
                ),
                (
                    "patchwork",
                    patchwork,
                    ["weave", "--from-thread", "topic"],
                    patchwork_root,
                    patchwork_environment,
                    "weave",
                ),
            ]
            if run_index % 2 == 0:
                operations.reverse()
            for tool, binary, arguments, cwd, environment, operation in operations:
                measure_command(
                    measurements,
                    tool,
                    operation,
                    binary,
                    arguments,
                    cwd,
                    environment,
                )
            for measurement in measurements[pair_start:]:
                measurement["pair"] = run_index + 1
            result_sizes.append(
                verify_result(
                    git_root,
                    patchwork_root,
                    git,
                    patchwork,
                    git_environment,
                    patchwork_environment,
                    files,
                    markers,
                )
            )

    paired: dict[str, Any] = {}
    by_pair: dict[int, dict[str, dict[str, Any]]] = {}
    for measurement in measurements:
        by_pair.setdefault(measurement["pair"], {})[measurement["tool"]] = measurement
    for metric in ("wall_seconds", "child_cpu_seconds", "peak_rss_kib"):
        ratios = [
            values["patchwork"][metric] / values["git"][metric]
            for values in by_pair.values()
            if values["patchwork"].get(metric) is not None
            and values["git"].get(metric) not in (None, 0)
        ]
        paired[metric] = {
            "runs": len(ratios),
            "median_patchwork_over_git": median(ratios),
            "min_patchwork_over_git": min(ratios) if ratios else None,
            "max_patchwork_over_git": max(ratios) if ratios else None,
        }
    report = {
        "schema_version": 1,
        "workflow": "patchwork-native-weave-vs-git-merge",
        "source": str(source_path),
        "source_bytes": len(baseline),
        "files_per_history": args.files,
        "file_bytes": len(baseline),
        "markers_per_history": len(markers),
        "runs": args.runs,
        "tool_order": "alternating",
        "result_bytes": result_sizes,
        "measurements": summarize(measurements),
        "paired_ratios": paired,
        "raw_measurements": measurements,
        "cache_state": "warmed immediately before each paired operation; OS cache remains uncontrolled",
        "interpretation": "end-to-end process measurements; each tool prepares and verifies equivalent independent edits",
    }
    rendered = json.dumps(report, indent=2, sort_keys=True)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(rendered + "\n", encoding="utf-8")
    print(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
