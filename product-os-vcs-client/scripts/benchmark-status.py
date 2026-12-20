#!/usr/bin/env python3
"""Measure warm status commands in disposable repositories using a release bundle."""
import argparse
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--samples", type=int, default=21)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    bundle = args.bundle.resolve()
    git = shutil.which("git")
    if not git:
        parser.error("git must be available")
    git = str(Path(git).resolve())
    shim = bundle / "libexec/product-os-vcs/git"
    manager = shim.with_name("vcs-client")
    native = bundle / "bin/patchwork"
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(("GIT_", "PRODUCT_OS_VCS_")):
            del env[key]
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               PRODUCT_OS_VCS_REAL_GIT=git)
    with tempfile.TemporaryDirectory(prefix="patchwork-benchmark-") as tmp:
        root = Path(tmp)

        def run(command, cwd=root, extra=None, capture=False):
            return subprocess.run(list(map(str, command)), cwd=cwd,
                                  env={**env, **(extra or {})}, check=True,
                                  stdout=subprocess.PIPE if capture else subprocess.DEVNULL,
                                  stderr=subprocess.PIPE, text=True).stdout

        repo = root / "dual"
        run([git, "init", "-q", "-b", "main", repo])
        run([git, "config", "user.name", "Benchmark"], repo)
        run([git, "config", "user.email", "benchmark@example.test"], repo)
        (repo / "file").write_text("baseline\n")
        run([git, "add", "file"], repo)
        run([git, "commit", "-qm", "baseline"], repo)
        preview = json.loads(run([manager, "bootstrap", repo], capture=True))
        run([manager, "bootstrap", "--apply", "--expect",
             preview["preview"]["source_state_id"], repo])
        (repo / ".patchwork-client.toml").write_text(
            'schema_version = 1\nmode = "dual"\nauthority = "git"\n')
        cases = {
            "real_git": ([git, "status", "--porcelain"], repo, {}),
            "git_shim": ([shim, "status", "--porcelain"], repo, {"PRODUCT_OS_VCS_MODE": "git"}),
            "dual_shim": ([shim, "status", "--porcelain"], repo, {"PRODUCT_OS_VCS_MODE": "dual"}),
        }
        native_repo = root / "native"
        native_repo.mkdir()
        run([native, "init"], native_repo)
        cases["native"] = ([native, "status"], native_repo, {})
        results = {}
        for name, (command, cwd, extra) in cases.items():
            run(command, cwd, extra)
            samples = []
            for _ in range(args.samples):
                start = time.perf_counter()
                run(command, cwd, extra)
                samples.append((time.perf_counter() - start) * 1000)
            results[name] = {"median_ms": round(statistics.median(samples), 2),
                             "p95_ms": round(sorted(samples)[math.ceil(.95 * len(samples)) - 1], 2)}
        print(json.dumps({"samples": args.samples, "status": results}, indent=2))


if __name__ == "__main__":
    main()
