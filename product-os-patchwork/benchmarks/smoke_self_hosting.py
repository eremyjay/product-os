#!/usr/bin/env python3
"""Exercise Patchwork on a disposable copy of its own Rust package."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import statistics
import tempfile
import time
from pathlib import Path

from smoke_sample_codebase import require_clean_status, run, run_json


PACKAGE_ROOT = Path(__file__).resolve().parents[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--patchwork",
        type=Path,
        default=PACKAGE_ROOT / "target" / "debug" / "pw",
        help="Patchwork executable (defaults to the package debug alias)",
    )
    args = parser.parse_args()
    patchwork = args.patchwork.expanduser().resolve()
    if not patchwork.is_file():
        parser.error(f"Patchwork executable does not exist: {patchwork}")

    with tempfile.TemporaryDirectory(prefix="patchwork-self-host-") as temporary:
        container = Path(temporary)
        project = container / "product-os-patchwork"
        workloom = container / "worklooms" / "selfhost-agent"
        shutil.copytree(
            PACKAGE_ROOT,
            project,
            ignore=shutil.ignore_patterns("target", "__pycache__"),
        )
        (project / ".patchworkignore").write_text(
            "/target/\n__pycache__/\n", encoding="utf-8"
        )

        environment = os.environ.copy()
        environment.pop("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE", None)
        environment["CARGO_TARGET_DIR"] = str(container / "cargo-target")
        environment.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
        environment.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))

        def pw(cwd: Path, *arguments: str) -> str:
            return run([str(patchwork), *arguments], cwd, environment)

        def pw_json(cwd: Path, *arguments: str) -> dict[str, object]:
            return run_json([str(patchwork), *arguments], cwd, environment)

        pw(project, "init")
        files = sorted(
            path.relative_to(project).as_posix()
            for path in project.rglob("*")
            if path.is_file()
            and ".patchwork" not in path.parts
            and "target" not in path.parts
            and "__pycache__" not in path.parts
        )
        if not files:
            raise RuntimeError("self-hosting package copy contains no files")
        # Keep the command line bounded while exercising bulk inclusion.
        for start in range(0, len(files), 64):
            pw(project, "include", *files[start : start + 64])
        pw(project, "record", "-m", "self-hosting baseline")
        baseline_revisions = pw_json(project, "history", "--limit", "1", "--json").get(
            "revisions", []
        )
        if not baseline_revisions or not isinstance(baseline_revisions[0], dict):
            raise RuntimeError("self-hosting baseline history omitted its revision")
        baseline_revision = baseline_revisions[0]
        baseline_piece_id = baseline_revision.get("piece_id")
        baseline_revision_id = baseline_revision.get("id")
        if not isinstance(baseline_piece_id, str) or not isinstance(
            baseline_revision_id, str
        ):
            raise RuntimeError("self-hosting baseline omitted its patch-piece identity")
        readme = project / "README.md"
        readme.write_text(
            readme.read_text(encoding="utf-8")
            + "\n<!-- self-hosting patch-piece evolution -->\n",
            encoding="utf-8",
        )
        pw(project, "include", "README.md")
        pw(
            project,
            "piece",
            "evolve",
            baseline_piece_id,
            "-m",
            "evolve self-hosting baseline",
            "--expect-thread-tip",
            baseline_revision_id,
        )
        evolved_piece = pw_json(project, "piece", "show", baseline_piece_id, "--json")
        evolved_revisions = evolved_piece.get("revisions", [])
        if (
            evolved_piece.get("piece_id") != baseline_piece_id
            or len(evolved_revisions) != 2
            or any(
                item.get("revision", {}).get("piece_id") != baseline_piece_id
                for item in evolved_revisions
            )
        ):
            raise RuntimeError(
                f"self-hosting patch-piece evolution changed identity: {evolved_piece}"
            )
        original_readme = readme.read_text(encoding="utf-8")
        readme.write_text(
            original_readme + "\n<!-- self-hosting exclude probe -->\n",
            encoding="utf-8",
        )
        pw(project, "include", "README.md")
        pw(project, "exclude", "README.md")
        if "self-hosting exclude probe" not in readme.read_text(encoding="utf-8"):
            raise RuntimeError("exclude changed Workloom file contents")
        excluded_status = pw_json(project, "status", "--json")
        if excluded_status.get("pending") or "README.md" not in excluded_status.get(
            "modified", []
        ):
            raise RuntimeError(f"exclude did not leave the file as a Workloom edit: {excluded_status}")
        seam_history = pw_json(project, "seam", "history", "--json")
        exclude_seam = next(
            (
                seam
                for seam in seam_history.get("seams", [])
                if seam.get("seam_kind") == "exclude"
                and "README.md" in seam.get("paths", [])
            ),
            None,
        )
        if not exclude_seam or not isinstance(exclude_seam.get("seam_id"), str):
            raise RuntimeError("self-hosting exclude seam was not recorded")
        undo_preview = pw_json(
            project,
            "seam",
            "undo",
            exclude_seam["seam_id"],
            "--preview",
            "--json",
        )
        if undo_preview.get("ready") is not True or undo_preview.get(
            "source_seam_kind"
        ) != "exclude":
            raise RuntimeError(f"exclude undo preview was not ready: {undo_preview}")
        pw(project, "seam", "undo", exclude_seam["seam_id"], "--json")
        readme.write_text(original_readme, encoding="utf-8")
        pw(project, "exclude", "README.md")
        clean_probe_status = pw_json(project, "status", "--json")
        if clean_probe_status.get("pending") or clean_probe_status.get("modified"):
            raise RuntimeError(f"self-hosting exclude/undo cleanup was not clean: {clean_probe_status}")
        base_status = run_json([str(patchwork), "status", "--json"], project, environment)
        base_revision = base_status.get("thread_revision")
        if not isinstance(base_revision, str) or not base_revision:
            raise RuntimeError(f"status did not expose the baseline revision: {base_status}")

        pw(project, "thread", "create", "selfhost-agent")
        pw(
            project,
            "loom",
            "create",
            "--name",
            "selfhost-agent",
            "--from-thread",
            "selfhost-agent",
            "--path",
            str(workloom),
        )
        base_paths = ["src/lib.rs", "src/protected_threads.rs"]

        def add_disjoint_function_markers(
            path: Path, description: str, fractions: tuple[int, int]
        ) -> list[str]:
            lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
            candidates = [
                index
                for index, line in enumerate(lines)
                if line.lstrip().startswith(("fn ", "pub fn ", "pub(crate) fn "))
            ]
            if len(candidates) < 2:
                raise RuntimeError(f"not enough function anchors in {path}")
            if len(candidates) < 4:
                selected = [candidates[fractions[0] * len(candidates) // 5]]
            else:
                selected = sorted(
                    {
                        candidates[fraction * len(candidates) // 5]
                        for fraction in fractions
                    }
                )
            try:
                relative_path = path.relative_to(project).as_posix()
            except ValueError:
                relative_path = path.relative_to(workloom).as_posix()
            markers = [
                f"// Disposable {description} edit {ordinal} in {relative_path}.\n"
                for ordinal in range(len(selected))
            ]
            for line_index, marker in reversed(list(zip(selected, markers))):
                lines.insert(line_index, marker)
            path.write_text("".join(lines), encoding="utf-8")
            return [marker.rstrip("\n") for marker in markers]

        base_markers: dict[str, list[str]] = {}
        for relative in base_paths:
            base_markers[relative] = add_disjoint_function_markers(
                project / relative, "base-thread", (1, 2)
            )
        pw(project, "include", *base_paths)
        pw(project, "record", "-m", "self-hosting base-thread edit")

        workloom_markers: dict[str, list[str]] = {}
        for relative in base_paths:
            workloom_markers[relative] = add_disjoint_function_markers(
                workloom / relative, "Workloom", (3, 4)
            )
        pw(workloom, "include", *base_paths)
        pw(workloom, "record", "-m", "self-hosting Workloom change")

        preview_times_ms = []
        preview = None
        for _ in range(5):
            preview_started = time.perf_counter()
            current_preview = run_json(
                [
                    str(patchwork),
                    "weave",
                    "preview",
                    "--from-thread",
                    "selfhost-agent",
                    "--json",
                ],
                project,
                environment,
            )
            preview_times_ms.append((time.perf_counter() - preview_started) * 1_000)
            if preview is None:
                preview = current_preview
            elif current_preview != preview:
                raise RuntimeError("repeated weave previews returned different results")
        if preview.get("ready") is not True:
            raise RuntimeError(f"the bounded text weave was not ready: {preview}")
        source_revision = preview.get("thread_revision")
        target_revision = preview.get("workloom_revision")
        if not isinstance(source_revision, str) or not isinstance(target_revision, str):
            raise RuntimeError(f"weave preview omitted its revision guards: {preview}")
        text_weaves = preview.get("text_weaves")
        if not isinstance(text_weaves, list) or not all(
            relative in text_weaves for relative in base_paths
        ):
            raise RuntimeError(f"both same-file text weaves were not detected: {preview}")
        conflicts = preview.get("conflicts")
        if conflicts:
            raise RuntimeError(f"non-overlapping edits unexpectedly conflicted: {preview}")
        weave_started = time.perf_counter()
        pw(
            project,
            "weave",
            "--from-thread",
            "selfhost-agent",
            "--expected-from-revision",
            source_revision,
            "--expected-target-revision",
            target_revision,
        )
        weave_apply_ms = (time.perf_counter() - weave_started) * 1_000
        large_source = (project / "src" / "lib.rs").read_text(encoding="utf-8")
        small_source = (project / "src" / "protected_threads.rs").read_text(encoding="utf-8")
        for relative, contents in (
            ("src/lib.rs", large_source),
            ("src/protected_threads.rs", small_source),
        ):
            missing = [
                marker
                for marker in base_markers[relative] + workloom_markers[relative]
                if marker not in contents
            ]
            if missing:
                raise RuntimeError(
                    f"the interior text weave lost edits in {relative}: {missing}"
                )
        pw(project, "verify")
        require_clean_status(patchwork, project, environment)
        require_clean_status(patchwork, workloom, environment)
        run(
            ["cargo", "fmt", "--check", "--manifest-path", "Cargo.toml"],
            project,
            environment,
        )
        run(
            [
                "cargo",
                "test",
                "--release",
                "--offline",
                "--manifest-path",
                "Cargo.toml",
                "--",
                "--test-threads=2",
            ],
            project,
            environment,
        )
        print(
            json.dumps(
                {
                    "schema_version": 1,
                    "workflow": "patchwork-self-hosting-workloom-weave",
                    "package_files_included": len(files),
                    "base_revision": base_revision,
                    "workloom_thread": "selfhost-agent",
                    "patch_piece_evolution": "passed",
                    "pending_change_exclusion_and_undo": "passed",
                    "weave_preview_median_ms": round(
                        statistics.median(preview_times_ms), 3
                    ),
                    "weave_apply_ms": round(weave_apply_ms, 3),
                    "large_file_disjoint_interior_text_weave": "passed",
                    "small_file_disjoint_interior_text_weave": "passed",
                    "native_integrity": "passed",
                    "clean_worklooms": 2,
                    "cargo_fmt_check": "passed",
                    "cargo_test_offline": "passed",
                },
                indent=2,
            )
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
