#!/usr/bin/env python3
"""Exercise native Patchwork threads, weaves, trial looms, and checks on Rust."""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from sample_fixture import copy_sample


PACKAGE_ROOT = Path(__file__).resolve().parents[1]
SAMPLE_ROOT = PACKAGE_ROOT / "fixtures" / "sample-codebase"


def run(command: list[str], cwd: Path, environment: dict[str, str]) -> str:
    result = subprocess.run(
        command, cwd=cwd, env=environment, text=True, capture_output=True
    )
    if result.returncode:
        detail = ""
        run_id = re.search(r"check log ([0-9a-f]{64})", result.stderr)
        if run_id and command and Path(command[0]).is_file():
            log = subprocess.run(
                [command[0], "stitch", "check", "log", run_id.group(1)],
                cwd=cwd,
                env=environment,
                text=True,
                capture_output=True,
            )
            if log.returncode == 0:
                detail = f"\ncheck log:\n{log.stdout}"
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(command)}\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}{detail}"
        )
    return result.stdout.strip()


def run_json(
    command: list[str], cwd: Path, environment: dict[str, str]
) -> dict[str, object]:
    output = run(command, cwd, environment)
    try:
        value = json.loads(output)
    except json.JSONDecodeError as error:
        raise RuntimeError(f"expected JSON from {' '.join(command)}: {output}") from error
    if not isinstance(value, dict):
        raise RuntimeError(f"expected JSON object from {' '.join(command)}: {value}")
    return value


def require_clean_status(
    patchwork: Path, cwd: Path, environment: dict[str, str]
) -> None:
    status = run_json([str(patchwork), "status", "--json"], cwd, environment)
    for field in ("pending", "modified", "unrecorded"):
        if status.get(field):
            raise RuntimeError(f"Workloom at {cwd} is not clean: {status}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    default_binary = "pw.exe" if os.name == "nt" else "pw"
    parser.add_argument(
        "--patchwork",
        type=Path,
        default=PACKAGE_ROOT / "target" / "debug" / default_binary,
        help="Patchwork executable (defaults to the package debug alias)",
    )
    parser.add_argument("--cargo", default="cargo", help="Cargo executable")
    parser.add_argument(
        "--fragment-storage",
        action="store_true",
        help="exercise the experimental content-defined fragment swatch format",
    )
    parser.add_argument(
        "--small-file-fragments",
        action="store_true",
        help="exercise experimental fragments for 4–64 KiB file swatches",
    )
    args = parser.parse_args()
    patchwork = args.patchwork.expanduser().resolve()
    if not patchwork.is_file():
        parser.error(f"Patchwork executable does not exist: {patchwork}")
    if not SAMPLE_ROOT.is_dir():
        parser.error(f"sample codebase does not exist: {SAMPLE_ROOT}")

    with tempfile.TemporaryDirectory(prefix="patchwork-sample-smoke-") as temporary:
        container = Path(temporary)
        project = container / "sample-codebase"
        trial_loom = container / "trial-loom-experiment"
        cargo_target = container / "cargo-target"
        copy_sample(SAMPLE_ROOT, project)
        environment = os.environ.copy()
        if args.fragment_storage:
            environment["PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE"] = "1"
        else:
            environment.pop("PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE", None)
        if args.small_file_fragments:
            environment["PATCHWORK_EXPERIMENTAL_SMALL_FILE_FRAGMENTS"] = "1"
        else:
            environment.pop("PATCHWORK_EXPERIMENTAL_SMALL_FILE_FRAGMENTS", None)
        environment["CARGO_TARGET_DIR"] = str(cargo_target)
        environment.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
        environment.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
        smoke_secret = "patchwork-smoke-secret-value"
        environment["PATCHWORK_SMOKE_SECRET"] = smoke_secret
        fragmented_swatch_count = 0
        restored_fragmented_swatch_count = 0
        initial_paths = [
            ".patchworkignore",
            "Cargo.lock",
            "Cargo.toml",
            "README.md",
            "src/lib.rs",
            "src/main.rs",
            "tests/messages.rs",
        ]
        if args.fragment_storage:
            fragment_fixture = project / "assets" / "fragmentation-probe.bin"
            fragment_fixture.parent.mkdir(parents=True, exist_ok=True)
            state = 0x87654321
            content = bytearray(1024 * 1024)
            for index in range(len(content)):
                state ^= (state << 13) & 0xFFFFFFFF
                state ^= state >> 17
                state ^= (state << 5) & 0xFFFFFFFF
                content[index] = state & 0xFF
            fragment_fixture.write_bytes(content)
            initial_paths.append("assets/fragmentation-probe.bin")

        def pw(cwd: Path, *arguments: str) -> str:
            return run([str(patchwork), *arguments], cwd, environment)

        def pw_json(cwd: Path, *arguments: str) -> dict[str, object]:
            return run_json([str(patchwork), *arguments], cwd, environment)

        def sync_with_preview(cwd: Path) -> None:
            preview = pw_json(cwd, "loom", "sync", "--preview", "--json")
            source_revision = preview.get("source_revision") or "empty"
            target_revision = preview.get("target_revision") or "empty"
            pw(
                cwd,
                "loom",
                "sync",
                "--expect-workloom-revision",
                str(source_revision),
                "--expect-thread-tip",
                str(target_revision),
            )

        rename_probe = container / "rename-sample-codebase"
        copy_sample(SAMPLE_ROOT, rename_probe)

        def probe(*arguments: str) -> str:
            return run([str(patchwork), *arguments], rename_probe, environment)

        def probe_json(*arguments: str) -> dict[str, object]:
            return run_json([str(patchwork), *arguments], rename_probe, environment)

        probe("init")
        probe(
            "include",
            ".patchworkignore",
            "Cargo.lock",
            "Cargo.toml",
            "README.md",
            "src/lib.rs",
            "src/main.rs",
            "tests/messages.rs",
        )
        probe("record", "-m", "rename detection baseline")
        old_test = rename_probe / "tests" / "messages.rs"
        new_test = rename_probe / "tests" / "message_contract.rs"
        old_test.rename(new_test)
        with new_test.open("a", encoding="utf-8") as test_file:
            test_file.write("// Preserved behavior while the test file moves.\n")
        rename_diff = probe_json("diff", "--json")
        rename_files = rename_diff.get("files")
        if not isinstance(rename_files, list) or len(rename_files) != 1:
            raise RuntimeError(f"sample Rust move was not represented as one rename: {rename_diff}")
        rename_file = rename_files[0]
        if (
            rename_file.get("change") != "renamed"
            or rename_file.get("old_path") != "tests/messages.rs"
            or rename_file.get("path") != "tests/message_contract.rs"
            or not isinstance(rename_file.get("swatch_similarity"), int)
        ):
            raise RuntimeError(f"sample Rust move lost its path or swatch similarity: {rename_file}")
        if "swatch similarity" not in probe("diff"):
            raise RuntimeError("native sample diff omitted the Patchwork swatch similarity description")
        probe("include", "tests/messages.rs", "tests/message_contract.rs")
        probe("record", "-m", "move and update a Rust test module")
        probe("verify")
        run([args.cargo, "test", "--release", "--offline"], rename_probe, environment)

        pw(project, "init")
        pw(project, "include", *initial_paths)
        original_readme = (project / "README.md").read_bytes()
        pw(project, "loom", "mark", "create", "-m", "sample-codebase recovery probe")
        loom_mark_id = pw_json(project, "loom", "mark", "list", "--json")[
            "loom_marks"
        ][-1]["id"]
        (project / "README.md").write_bytes(b"temporary loom-mark probe\n")
        loom_mark_preview = pw_json(
            project, "loom", "mark", "restore", loom_mark_id, "--preview", "--json"
        )
        pw(
            project,
            "loom",
            "mark",
            "restore",
            loom_mark_id,
            "--expect",
            loom_mark_preview["fingerprint"],
        )
        if (project / "README.md").read_bytes() != original_readme:
            raise RuntimeError("loom mark restore did not recover the sample codebase file")
        if args.fragment_storage or args.small_file_fragments:
            with sqlite3.connect(project / ".patchwork" / "swatches" / "swatch-map.sqlite") as map_db:
                fragmented_swatch_count = map_db.execute(
                    "SELECT count(*) FROM file_swatches WHERE kind = ?",
                    ("file-fragment-list-v1",),
                ).fetchone()[0]
            if fragmented_swatch_count < 1:
                raise RuntimeError("fragment mode did not write a V4 file-fragment swatch")
        pw(
            project,
            "stitch", "check",
            "define",
            "unit",
            "--mode",
            "blocking",
            "--on",
            "before-record",
            "--inherit-env",
            "PATH",
            "--inherit-env",
            "CARGO_HOME",
            "--inherit-env",
            "RUSTUP_HOME",
            "--inherit-env",
            "CARGO_TARGET_DIR",
            "--",
            args.cargo,
            "test",
            "--release",
            "--offline",
        )
        pw(project, "stitch", "check", "trust", "unit")
        pw(
            project,
            "stitch", "check",
            "define",
            "sample-shape",
            "--mode",
            "blocking",
            "--on",
            "before-record",
            "--",
            sys.executable,
            "-c",
            "import os, sys; from pathlib import Path; paths = [Path(path) for path in sys.argv[1:]]; windows_runtime = sys.platform != 'win32' or all(os.environ.get(name) and Path(os.environ[name]).is_dir() for name in ('SYSTEMROOT', 'TEMP', 'TMP')); raise SystemExit(0 if all(path.is_file() for path in paths) and windows_runtime else 1)",
            "Cargo.toml",
            "src/main.rs",
            "src/lib.rs",
            "tests/messages.rs",
        )
        pw(project, "stitch", "check", "trust", "sample-shape")
        pw(
            project,
            "stitch", "check",
            "define",
            "masked-output",
            "--mode",
            "blocking",
            "--secret-env",
            "PATCHWORK_SMOKE_SECRET",
            "--",
            sys.executable,
            "-c",
            "import os; print('configured marker:', os.environ['PATCHWORK_SMOKE_SECRET'])",
        )
        pw(project, "stitch", "check", "trust", "masked-output")
        workflow_file = container / "sample-workflow.json"
        workflow_file.write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "steps": [
                        {"name": "source-shape", "check": "sample-shape"},
                        {
                            "name": "rust-check",
                            "check": "unit",
                            "depends_on": ["source-shape"],
                        },
                    ],
                }
            ),
            encoding="utf-8",
        )
        pw(project, "weave", "workflow", "define", "sample-validation", "--file", str(workflow_file))
        pw(
            project,
            "stitch",
            "bind",
            "before-record",
            "--workflow",
            "sample-validation",
        )
        pw(
            project,
            "stitch", "check",
            "define",
            "sample-advisory-review",
            "--mode",
            "advisory",
            "--on",
            "after-record",
            "--",
            sys.executable,
            "-c",
            "from pathlib import Path; raise SystemExit(0 if Path('Cargo.toml').is_file() and Path('src/lib.rs').is_file() else 1)",
        )
        pw(project, "stitch", "check", "trust", "sample-advisory-review")
        advisory_workflow_file = container / "sample-advisory-workflow.json"
        advisory_workflow_file.write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "steps": [{"name": "review", "check": "sample-advisory-review"}],
                }
            ),
            encoding="utf-8",
        )
        pw(
            project,
            "weave", "workflow", "define", "sample-advisory-validation",
            "--file", str(advisory_workflow_file),
        )
        pw(
            project,
            "stitch", "bind", "after-record", "--workflow",
            "sample-advisory-validation", "--mode", "advisory",
        )
        workflow_run = pw_json(
            project, "weave", "workflow", "run", "sample-validation", "--json"
        )
        if workflow_run.get("status") != "passed" or any(
            step.get("status") != "passed" or not step.get("stitch_run_id")
            for step in workflow_run.get("steps", {}).values()
        ):
            raise RuntimeError(f"sample dependency workflow failed: {workflow_run}")
        masked_run = pw_json(project, "stitch", "check", "run", "masked-output", "--json")
        if masked_run.get("status") != "passed":
            raise RuntimeError(f"secret-output check did not pass: {masked_run}")
        masked_log = pw(project, "stitch", "check", "log", str(masked_run["stitch_run_id"]))
        if "configured marker: [REDACTED]" not in masked_log or smoke_secret in masked_log:
            raise RuntimeError(f"secret-output check was not redacted: {masked_log!r}")
        pw(
            project,
            "stitch", "check",
            "define",
            "nested-record",
            "--",
            sys.executable,
            "-c",
            "import os, subprocess; result = subprocess.run(["
            + repr(str(patchwork))
            + ", 'record', '-m', 'nested stitch record'], cwd=os.environ['PATCHWORK_STITCH_CHECK_ROOT'], check=False); raise SystemExit(0 if result.returncode == 2 else 1)",
        )
        pw(project, "stitch", "check", "trust", "nested-record")
        nested_record = pw_json(project, "stitch", "check", "run", "nested-record", "--json")
        if nested_record.get("status") != "passed":
            raise RuntimeError(f"nested Patchwork record was not rejected: {nested_record}")
        nested_record_log = pw(project, "stitch", "check", "log", str(nested_record["stitch_run_id"]))
        if "disabled while a stitch check is running" not in nested_record_log:
            raise RuntimeError(f"nested Patchwork record lacked the recursion diagnostic: {nested_record_log!r}")
        pw(
            project,
            "stitch", "check",
            "define",
            "nested-check",
            "--",
            sys.executable,
            "-c",
            "import os, subprocess; result = subprocess.run(["
            + repr(str(patchwork))
            + ", 'stitch', 'check', 'run', 'unit'], cwd=os.environ['PATCHWORK_STITCH_CHECK_ROOT'], check=False); raise SystemExit(0 if result.returncode == 2 else 1)",
        )
        pw(project, "stitch", "check", "trust", "nested-check")
        nested_check = pw_json(project, "stitch", "check", "run", "nested-check", "--json")
        if nested_check.get("status") != "passed":
            raise RuntimeError(f"nested check invocation was not rejected: {nested_check}")
        nested_check_log = pw(project, "stitch", "check", "log", str(nested_check["stitch_run_id"]))
        if "disabled while a stitch check is running" not in nested_check_log:
            raise RuntimeError(f"nested check invocation lacked the recursion diagnostic: {nested_check_log!r}")
        prior_seams = pw_json(project, "seam", "history", "--json").get("seams", [])
        if any(seam.get("message") == "nested check record" for seam in prior_seams):
            raise RuntimeError("nested Patchwork command changed repository history")
        pw(project, "record", "-m", "sample baseline")
        event_workflow_runs = pw_json(
            project, "weave", "workflow", "history", "--json"
        ).get("runs", [])
        event_workflow_run = next(
            (
                run
                for run in event_workflow_runs
                if run.get("weave_workflow_name") == "sample-validation"
                and run.get("trigger_event") == "before-record"
                and run.get("status") == "passed"
            ),
            None,
        )
        if event_workflow_run is None:
            raise RuntimeError("sample workflow did not pass as a before-record stitch")
        advisory_event_run = None
        for _ in range(100):
            event_workflow_runs = pw_json(
                project, "weave", "workflow", "history", "--json"
            ).get("runs", [])
            advisory_event_run = next(
                (
                    run
                    for run in event_workflow_runs
                    if run.get("weave_workflow_name") == "sample-advisory-validation"
                    and run.get("trigger_event") == "after-record"
                    and run.get("status") != "running"
                ),
                None,
            )
            if advisory_event_run is not None:
                break
            time.sleep(0.05)
        if not advisory_event_run or advisory_event_run.get("status") != "passed":
            raise RuntimeError(
                f"sample advisory workflow failed or did not finish: {advisory_event_run}"
            )
        workflow_child_ids = {
            step.get("stitch_run_id")
            for step in event_workflow_run.get("steps", {}).values()
            if step.get("stitch_run_id")
        }
        baseline_seams = pw_json(
            project, "seam", "history", "--json"
        ).get("seams", [])
        baseline_record = next(
            (seam for seam in baseline_seams if seam.get("message") == "sample baseline"),
            None,
        )
        recorded_run_ids = set(baseline_record.get("stitch_run_ids", [])) if baseline_record else set()
        if baseline_record is None or not workflow_child_ids.issubset(recorded_run_ids):
            raise RuntimeError(
                f"before-record workflow child runs were not attached: {baseline_record}"
            )
        baseline_piece = pw_json(
            project, "piece", "show", str(baseline_record["piece_id"]), "--json"
        )
        baseline_revision = next(
            (
                item
                for item in baseline_piece.get("revisions", [])
                if item.get("revision", {}).get("id") == baseline_record.get("revision")
            ),
            None,
        )
        if baseline_revision is None or baseline_revision.get("intent") != "sample baseline":
            raise RuntimeError(f"piece review omitted baseline intent: {baseline_piece}")
        reviewed_paths = {
            item.get("path") for item in baseline_revision.get("files", [])
        }
        reviewed_checks = {
            item.get("stitch_check_name")
            for item in baseline_revision.get("stitch_checks", [])
            if item.get("status") == "passed" and not item.get("evidence_stale")
        }
        if "src/main.rs" not in reviewed_paths or not {
            "sample-shape",
            "unit",
        }.issubset(reviewed_checks):
            raise RuntimeError(
                f"piece review omitted source or current check evidence: {baseline_revision}"
            )

        source = project / "src" / "main.rs"
        baseline = source.read_text(encoding="utf-8")
        original_line = '    println!("{}", sample_project::headline());\n'
        if original_line not in baseline:
            raise RuntimeError("sample source no longer matches the expected fixture")

        agent_source = project / "src" / "lib.rs"
        agent_baseline = agent_source.read_text(encoding="utf-8")
        original_headline = '    "A tiny codebase for exercising Patchwork."\n'
        if original_headline not in agent_baseline:
            raise RuntimeError("sample library no longer matches the expected fixture")
        pw(project, "thread", "create", "agent")
        before_protection = pw_json(project, "thread", "list", "--json").get("threads", [])
        agent_before_protection = next(
            (thread for thread in before_protection if thread.get("name") == "agent"), None
        )
        if not agent_before_protection or agent_before_protection.get(
            "thread_protection_fingerprint"
        ) != "none":
            raise RuntimeError(
                f"new sample thread has unexpected protection state: {agent_before_protection}"
            )
        pw(
            project,
            "thread",
            "protect",
            "agent",
            "--expect-thread-protection-fingerprint",
            "none",
            "--require-weave-workflow",
            "sample-validation",
        )
        pw(project, "thread", "activate", "agent")
        activation_seams = pw_json(
            project, "seam", "history", "--json"
        ).get("seams", [])
        activation = next(
            (
                seam
                for seam in activation_seams
                if seam.get("seam_kind") == "thread-activate"
                and seam.get("source_thread") == "weft"
                and seam.get("target_thread") == "agent"
            ),
            None,
        )
        if activation is None:
            raise RuntimeError("sample Workloom did not record its thread activation")
        activation_seam_id = str(activation["seam_id"])
        activation_preview = pw_json(
            project,
            "seam",
            "undo",
            activation_seam_id,
            "--preview",
            "--json",
        )
        if activation_preview.get("active_thread_transition") != {
            "from": "agent",
            "to": "weft",
        }:
            raise RuntimeError(f"thread activation undo preview was incomplete: {activation_preview}")
        activation_undo = pw_json(
            project, "seam", "undo", activation_seam_id, "--json"
        )
        if activation_undo.get("inverse_seam", {}).get("undo_of_seam_id") != activation_seam_id:
            raise RuntimeError(f"thread activation undo omitted its inverse link: {activation_undo}")
        pw(project, "thread", "activate", "agent")
        agent_source.write_text(
            agent_baseline.replace(
                original_headline,
                '    "An agent explored a Patchwork change."\n',
                1,
            ),
            encoding="utf-8",
        )
        pw(project, "include", "src/lib.rs")
        pw(project, "record", "-m", "agent wording")
        thread_listing = pw_json(project, "thread", "list", "--json").get("threads", [])
        agent_thread = next(
            (thread for thread in thread_listing if thread.get("name") == "agent"), None
        )
        if (
            not agent_thread
            or agent_thread.get("protected") is not True
            or not isinstance(agent_thread.get("thread_protection_fingerprint"), str)
            or len(agent_thread.get("thread_protection_fingerprint", "")) != 64
            or "sample-validation"
            not in agent_thread.get("required_weave_workflows", [])
        ):
            raise RuntimeError(f"sample agent thread policy was not exposed: {agent_thread}")
        expected_tip = agent_thread.get("revision") if agent_thread else None
        agent_history = pw_json(project, "history", "--json").get("revisions", [])
        agent_revision = next(
            (revision for revision in agent_history if revision.get("id") == expected_tip), None
        )
        piece_id = agent_revision.get("piece_id") if agent_revision else None
        if not isinstance(piece_id, str) or not isinstance(expected_tip, str):
            raise RuntimeError("agent thread did not expose its current patch-piece and revision IDs")
        agent_source.write_text(
            agent_source.read_text(encoding="utf-8").replace(
                "An agent explored a Patchwork change.",
                "An agent refined a Patchwork change.",
                1,
            ),
            encoding="utf-8",
        )
        pw(project, "include", "src/lib.rs")
        pw(
            project,
            "piece",
            "evolve",
            piece_id,
            "-m",
            "refine agent wording",
            "--expect-thread-tip",
            expected_tip,
        )

        pw(project, "thread", "activate", "weft")
        weft_source = project / "src" / "lib.rs"
        weft_source.write_text(
            agent_baseline.replace(
                '    "Changes stay reviewable."\n',
                '    "A second thread added this closing line."\n',
                1,
            ),
            encoding="utf-8",
        )
        pw(project, "include", "src/lib.rs")
        pw(project, "record", "-m", "second thread line")
        pw(project, "thread", "activate", "agent")

        preview = pw_json(project, "weave", "preview", "--from-thread", "weft", "--json")
        text_weaves = preview.get("text_weaves", [])
        if not preview.get("ready") or "src/lib.rs" not in text_weaves:
            raise RuntimeError(f"cross-thread weave preview was not ready: {preview}")
        pw(project, "weave", "--from-thread", "weft")
        woven_library = agent_source.read_text(encoding="utf-8")
        if "An agent refined a Patchwork change." not in woven_library or (
            "A second thread added this closing line." not in woven_library
        ):
            raise RuntimeError("weave did not preserve both independent source edits")
        peer_workloom = container / "peer-workloom"
        peer_creation = pw_json(
            project,
            "loom",
            "create",
            "--name",
            "peer",
            "--from-thread",
            "agent",
            "--path",
            str(peer_workloom),
            "--task-id",
            "sample-parallel-task",
            "--actor-id",
            "sample-agent",
            "--json",
        )
        peer_identity = peer_creation.get("workloom", {})
        available_commands = peer_creation.get("capabilities", {}).get("commands", [])
        peer_source = next(
            (
                thread
                for thread in pw_json(project, "thread", "list", "--json").get("threads", [])
                if thread.get("name") == "agent"
            ),
            None,
        )
        if (
            not peer_identity.get("id")
            or not peer_source
            or peer_identity.get("base_revision") != peer_source.get("revision")
            or peer_identity.get("task_id") != "sample-parallel-task"
            or peer_identity.get("actor_id") != "sample-agent"
            or not any(command.get("name") == "loom" for command in available_commands)
        ):
            raise RuntimeError(f"Workloom setup response omitted agent context: {peer_creation}")

        pw(
            project,
            "loom",
            "trial",
            "start",
            "--name",
            "experiment",
            "--from-thread",
            "weft",
            "--path",
            str(trial_loom),
        )
        trial_source = trial_loom / "src" / "main.rs"
        trial_source.write_text(
            trial_source.read_text(encoding="utf-8").replace(
                "}\n",
                '    println!("The trial loom adds a third line.");\n}\n',
                1,
            ),
            encoding="utf-8",
        )
        pw(trial_loom, "include", "src/main.rs")
        pw(trial_loom, "record", "-m", "trial loom addition")
        comparison = pw_json(
            project, "loom", "trial", "compare", "experiment", "--json"
        )
        if "src/main.rs" not in comparison.get("changes", []):
            raise RuntimeError(f"trial loom comparison missed its source change: {comparison}")
        pw(project, "stitch", "bind", "before-trial-promote", "--workflow", "sample-validation")
        pw(
            project,
            "loom",
            "trial",
            "promote",
            "experiment",
            "--into-thread",
            "agent",
        )
        seams = pw_json(project, "seam", "history", "--json").get("seams", [])
        trial_promotion = next(
            (seam for seam in seams if seam.get("seam_kind") == "trial-loom-promote"),
            None,
        )
        if not trial_promotion or not trial_promotion.get("stitch_run_ids"):
            raise RuntimeError("trial loom promotion did not retain its blocking stitch evidence")
        sync_with_preview(project)
        sync_with_preview(peer_workloom)
        seams = pw_json(
            peer_workloom, "seam", "history", "--json"
        ).get("seams", [])
        sync_seams = [
            seam
            for seam in seams
            if seam.get("seam_kind") == "loom-sync" and seam.get("workloom") == "peer"
        ]
        if not sync_seams:
            raise RuntimeError("Workloom synchronization did not record a seam")
        sync_seam_id = sync_seams[-1].get("seam_id")
        if not isinstance(sync_seam_id, str):
            raise RuntimeError(f"Workloom sync seam has no stable ID: {sync_seams[-1]}")
        sync_preview = pw_json(
            peer_workloom,
            "seam",
            "undo",
            sync_seam_id,
            "--preview",
            "--json",
        )
        if (
            sync_preview.get("ready") is not True
            or sync_preview.get("source_seam_kind") != "loom-sync"
            or "loom_mark_restore" not in sync_preview
        ):
            raise RuntimeError(f"Workloom sync undo preview was incomplete: {sync_preview}")
        pw(peer_workloom, "seam", "undo", sync_seam_id)
        sync_with_preview(peer_workloom)
        final_source = source.read_text(encoding="utf-8")
        if "The trial loom adds a third line." not in final_source:
            raise RuntimeError("promoted trial loom change is missing from the active Workloom")

        pw(project, "verify")
        require_clean_status(patchwork, project, environment)
        require_clean_status(patchwork, peer_workloom, environment)
        require_clean_status(patchwork, trial_loom, environment)
        runs = pw_json(project, "stitch", "check", "history", "--json").get("runs", [])
        if not runs or any(run.get("status") != "passed" for run in runs):
            raise RuntimeError(f"blocking check evidence is missing or failed: {runs}")
        trial_runs = [
            check_run
            for check_run in runs
            if check_run.get("workloom_path") == str(trial_loom.resolve())
        ]
        if not trial_runs:
            raise RuntimeError("trial loom record bypassed the shared blocking check")
        run([args.cargo, "test", "--release", "--offline"], project, environment)

        retention_before = str(int(time.time()))
        retention_preview = pw_json(
            project,
            "stitch", "check",
            "log",
            "prune",
            "--before",
            retention_before,
            "--preview",
            "--json",
        )
        if retention_preview.get("run_count", 0) <= 0:
            raise RuntimeError(f"sample check logs were not eligible for retention: {retention_preview}")
        pw_json(
            project,
            "stitch", "check",
            "log",
            "prune",
            "--before",
            retention_before,
            "--apply",
            "--expect",
            str(retention_preview["fingerprint"]),
            "--json",
        )
        retained_runs = pw_json(project, "stitch", "check", "history", "--json").get("runs", [])
        pruned_runs = [check_run for check_run in retained_runs if check_run.get("log_pruned_at")]
        if len(pruned_runs) != retention_preview["run_count"] or any(
            check_run.get("status") != "passed" for check_run in pruned_runs
        ):
            raise RuntimeError(f"log retention did not preserve completed run evidence: {retained_runs}")

        swatch_bundle = container / "sample-codebase.pwsbundle"
        restored_container = container / "restored-sample"
        pw(project, "swatch", "bundle", "create", str(swatch_bundle), "--include-stitch-checks", "--json")
        pw(project, "swatch", "bundle", "verify", str(swatch_bundle), "--json")
        pw(
            project,
            "swatch",
            "bundle",
            "restore",
            str(swatch_bundle),
            "--to",
            str(restored_container),
            "--json",
        )
        restored_project = restored_container / "repository"
        pw(restored_project, "verify")
        if args.fragment_storage or args.small_file_fragments:
            with sqlite3.connect(
                restored_project / ".patchwork" / "swatches" / "swatch-map.sqlite"
            ) as map_db:
                restored_fragmented_swatch_count = map_db.execute(
                    "SELECT count(*) FROM file_swatches WHERE kind = ?",
                    ("file-fragment-list-v1",),
                ).fetchone()[0]
            if restored_fragmented_swatch_count < 1:
                raise RuntimeError("swatch bundle restore lost the V4 file-fragment swatch")
        require_clean_status(patchwork, restored_project, environment)
        run([args.cargo, "test", "--release", "--offline"], restored_project, environment)

        exchange_package = container / "sample-agent-thread-exchange"
        received_project = container / "received-sample-codebase"
        copy_sample(SAMPLE_ROOT, received_project)
        if args.fragment_storage:
            received_fragment = received_project / "assets" / "fragmentation-probe.bin"
            received_fragment.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(project / "assets" / "fragmentation-probe.bin", received_fragment)
        pw(project, "thread", "exchange", "prepare", "agent", "--to", str(exchange_package), "--json")
        pw(received_project, "init")
        pw(received_project, "include", *initial_paths)
        pw(received_project, "record", "-m", "local sample baseline")
        pw_json(
            received_project,
            "thread",
            "exchange",
            "receive",
            str(exchange_package),
            "--as",
            "sample-agent",
            "--json",
        )
        pw(received_project, "thread", "exchange", "verify", str(exchange_package), "--json")
        pw(received_project, "verify")
        pw(received_project, "thread", "activate", "sample-agent")
        run([args.cargo, "test", "--release", "--offline"], received_project, environment)
        require_clean_status(patchwork, received_project, environment)

        print(
            json.dumps(
                {
                    "schema_version": 1,
                    "workflow": "sample-codebase-thread-weave-trial-loom",
                    "fragment_storage": args.fragment_storage,
                    "small_file_fragments": args.small_file_fragments,
                    "fragmented_file_swatches": fragmented_swatch_count,
                    "restored_fragmented_file_swatches": restored_fragmented_swatch_count,
                    "patchwork_binary": str(patchwork),
                    "cross_thread_weave": "passed",
                    "swatch_similarity_detection": "passed",
                    "guarded_piece_evolution": "passed",
                    "guarded_workloom_sync": "passed",
                    "trial_loom_compare_and_promote": "passed",
                    "workloom_sync_undo_preview": "passed",
                    "workloom_sync_undo_and_repeat": "passed",
                    "check_workflow_dependency_dag": "passed",
                    "check_workflow_event_gate": "passed",
                    "advisory_workflow_event": "passed",
                    "protected_thread_workflow_gate": "passed",
                    "piece_review_report": "passed",
                    "check_output_redaction": "passed",
                    "check_log_retention": "passed",
                    "thread_activation_undo": "passed",
                    "loom_mark_restore": "passed",
                    "blocking_stitch_runs": len(runs),
                    "root_workloom_clean": True,
                    "peer_workloom_clean": True,
                    "trial_workloom_clean": True,
                    "native_integrity": "passed",
                    "swatch_bundle_verify_restore": "passed",
                    "restored_codebase_tests": "passed",
                    "thread_exchange_receive": "passed",
                    "received_codebase_tests": "passed",
                    "cargo_test_offline": "passed",
                },
                indent=2,
            )
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
