#!/usr/bin/env python3
"""Exercise Git adoption and native Patchwork use on a disposable Rust project."""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path
from sample_fixture import copy_sample


PACKAGE_ROOT = Path(__file__).resolve().parents[1]
SAMPLE_ROOT = PACKAGE_ROOT / "fixtures" / "sample-codebase"


def run(command: list[str], cwd: Path) -> str:
    result = subprocess.run(command, cwd=cwd, text=True, capture_output=True)
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(command)}\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result.stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--patchwork",
        type=Path,
        default=PACKAGE_ROOT / "target" / "debug" / "pw",
        help="Patchwork executable (defaults to the package debug alias)",
    )
    parser.add_argument("--git", default="git", help="Git executable")
    parser.add_argument("--cargo", default="cargo", help="Cargo executable")
    args = parser.parse_args()
    patchwork = args.patchwork.expanduser().resolve()
    if not patchwork.is_file():
        parser.error(f"Patchwork executable does not exist: {patchwork}")
    if not SAMPLE_ROOT.is_dir():
        parser.error(f"sample codebase does not exist: {SAMPLE_ROOT}")

    with tempfile.TemporaryDirectory(prefix="patchwork-git-adoption-") as temporary:
        project = Path(temporary) / "sample-codebase"
        copy_sample(SAMPLE_ROOT, project)

        def git(*arguments: str) -> str:
            return run([args.git, *arguments], project)

        def pw(*arguments: str) -> str:
            return run([str(patchwork), *arguments], project)

        git("init", "-b", "sample")
        git("config", "user.name", "Patchwork Smoke")
        git("config", "user.email", "patchwork-smoke@example.invalid")
        git("add", ".")
        git("commit", "-m", "sample baseline")
        source = project / "src" / "lib.rs"
        source.write_text(
            source.read_text(encoding="utf-8").replace(
                "A tiny codebase for exercising Patchwork.",
                "An adopted sample codebase for exercising Patchwork.",
            ),
            encoding="utf-8",
        )
        git("add", "src/lib.rs")
        git("commit", "-m", "sample wording")
        source_head = git("rev-parse", "HEAD")

        preview = json.loads(pw("migrate", "git", "--dry-run", "--format=json"))
        if preview.get("errors"):
            raise RuntimeError(f"Git adoption preview reported errors: {preview}")
        if preview.get("revision_count", 0) < 2 or preview.get("thread_ref_count", 0) < 1:
            raise RuntimeError(f"Git adoption preview missed sample history: {preview}")

        imported = json.loads(pw("migrate", "git", "--apply", "--format=json"))
        if not imported.get("verified") or not imported.get("applied"):
            raise RuntimeError(f"native Patchwork adoption was not verified: {imported}")
        manifest = json.loads(
            (project / ".patchwork" / "imports" / "git.json").read_text(encoding="utf-8")
        )
        finalization_preview = json.loads(
            pw("migrate", "git", "--finalize", "--dry-run", "--format=json")
        )
        if not finalization_preview.get("eligible") or not finalization_preview.get(
            "patchwork_verified"
        ):
            raise RuntimeError(f"adoption finalization preview was not eligible: {finalization_preview}")
        finalized = json.loads(
            pw(
                "migrate",
                "git",
                "--finalize",
                "--apply",
                "--expect",
                manifest["source_state_id"],
                "--format=json",
            )
        )
        retained_source = Path(finalized["retained_source_directory"])
        retained_head = run(
            [
                args.git,
                f"--git-dir={retained_source}",
                f"--work-tree={project}",
                "rev-parse",
                "HEAD",
            ],
            project,
        )
        if retained_head != source_head:
            raise RuntimeError(
                f"retained source history changed: expected {source_head}, got {retained_head}"
            )
        if (project / ".git").exists():
            raise RuntimeError("finalized sample still has an active .git directory")

        pw("verify")
        status = json.loads(pw("status", "--json"))
        if any(status.get(field) for field in ("pending", "modified", "unrecorded")):
            raise RuntimeError(f"adopted sample Workloom is not clean: {status}")
        run([args.cargo, "test", "--release", "--offline"], project)

        print(
            json.dumps(
                {
                    "schema_version": 1,
                    "workflow": "git-adoption-finalization-and-native-use",
                    "patchwork_binary": str(patchwork),
                    "imported_revisions": preview["revision_count"],
                    "imported_threads": preview["thread_ref_count"],
                    "native_integrity": "passed",
                    "source_history_retained": retained_head == source_head,
                    "active_git_directory_removed": not (project / ".git").exists(),
                    "status_clean": True,
                    "cargo_test_offline": "passed",
                },
                indent=2,
            )
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
