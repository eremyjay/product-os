#!/usr/bin/env python3
"""Run the stack benchmark and report noisy changes without enforcing timing gates."""
import argparse
import csv
import hashlib
import io
import json
import math
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys

CRATE = Path(__file__).resolve().parent.parent
STRATEGIES = {f"{backend}_{wrappers}" for backend in ("pathway", "tower") for wrappers in (0, 1, 5, 10)}


def cpu_model():
    try:
        if sys.platform == "darwin":
            return subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True, stderr=subprocess.DEVNULL).strip()
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.lower().startswith(("model name", "hardware")):
                return line.split(":", 1)[1].strip()
    except (OSError, subprocess.SubprocessError, IndexError):
        pass
    return "unknown"


def summarize(values):
    median = statistics.median(values)
    return {"median": median, "mad": statistics.median(abs(v - median) for v in values),
            "min": min(values), "max": max(values)}


def paired_comparisons(rows):
    """Summarize same-process Pathway/Tower pairs; lower timing ratio is faster."""
    groups = {}
    for row in rows:
        group = groups.setdefault(row["run"], {})
        if row["strategy"] in group:
            raise ValueError("duplicate benchmark strategy")
        group[row["strategy"]] = row
    if not groups or any(set(group) != STRATEGIES for group in groups.values()):
        raise ValueError("incomplete benchmark pairs")
    comparisons = {}
    for wrappers in (0, 1, 5, 10):
        timing_ratios = []
        allocation_differences = []
        byte_differences = []
        for group in groups.values():
            native = group[f"pathway_{wrappers}"]
            tower = group[f"tower_{wrappers}"]
            native_time, tower_time = float(native["ns_per_call"]), float(tower["ns_per_call"])
            if not all(math.isfinite(value) and value > 0 for value in (native_time, tower_time)):
                raise ValueError("invalid timing in benchmark pair")
            if int(native["allocation_iterations"]) != int(tower["allocation_iterations"]):
                raise ValueError("allocation iteration counts differ")
            ratio = native_time / tower_time
            if not math.isfinite(ratio):
                raise ValueError("invalid timing ratio")
            timing_ratios.append(ratio)
            allocation_differences.append(int(native["allocations"]) - int(tower["allocations"]))
            byte_differences.append(int(native["allocated_bytes"]) - int(tower["allocated_bytes"]))
        comparisons[str(wrappers)] = {
            "timing_ratio": summarize(timing_ratios),
            "allocation_difference": summarize(allocation_differences),
            "allocated_bytes_difference": summarize(byte_differences),
        }
    return comparisons


def compare_baseline(current, baseline):
    """Compare only matching environments and emit non-blocking review signals."""
    compatible = (baseline.get("schema") == 1 and baseline.get("fingerprint") == current["fingerprint"]
                  and current["fingerprint"]["cpu"] != "unknown"
                  and baseline.get("benchmark_sha256") == current["benchmark_sha256"]
                  and baseline.get("manifest_sha256") == current["manifest_sha256"]
                  and baseline.get("lock_sha256") == current["lock_sha256"]
                  and baseline.get("iterations") == current["iterations"]
                  and isinstance(baseline.get("runs"), int) and baseline["runs"] >= 3 and current["runs"] >= 3)
    comparisons = {}
    if compatible:
        try:
            for name in sorted(STRATEGIES):
                now = current["strategies"][name]["ns_per_call"]
                previous = baseline["strategies"][name]["ns_per_call"]
                values = (now["median"], now["mad"], previous["median"], previous["mad"])
                if not all(isinstance(v, (int, float)) and math.isfinite(v) for v in values):
                    raise ValueError("invalid baseline statistics")
                if now["median"] <= 0 or previous["median"] <= 0 or now["mad"] < 0 or previous["mad"] < 0:
                    raise ValueError("invalid baseline statistics")
                # Informational screening rule, not an accepted release threshold.
                margin = max(0.20, 3 * (now["mad"] / now["median"] + previous["mad"] / previous["median"]))
                ratio = now["median"] / previous["median"]
                comparisons[name] = {"ratio": ratio, "noise_margin": margin,
                                     "status": "review" if ratio > 1 + margin else "within_screen"}
        except (KeyError, TypeError, ValueError):
            return {}, False
    return comparisons, compatible


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--iterations", type=int, default=10000)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    if args.runs < 1 or args.iterations < 1:
        parser.error("runs and iterations must be positive")
    args.output.mkdir(parents=True, exist_ok=True)
    rustc = subprocess.check_output(["rustc", "-Vv"], text=True)
    flags = {key: value for key, value in os.environ.items()
             if key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET")
             or key.startswith("CARGO_PROFILE_RELEASE_")}
    fingerprint = {"rustc": rustc, "system": platform.system(), "machine": platform.machine(), "cpu": cpu_model(), "build_flags": flags}
    command = ["cargo", "build", "--release", "--locked", "--manifest-path", str(CRATE / "Cargo.toml"),
               "--bench", "stack_smoke", "--message-format=json-render-diagnostics"]
    if args.offline:
        command.append("--offline")
    build = subprocess.run(command, capture_output=True, text=True)
    (args.output / "build.jsonl").write_text(build.stdout)
    (args.output / "build.stderr").write_text(build.stderr)
    if build.returncode:
        sys.stderr.write(build.stderr)
        raise SystemExit(build.returncode)
    executable = None
    for line in build.stdout.splitlines():
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message.get("target", {}).get("name") == "stack_smoke":
            executable = message.get("executable") or executable
    if not executable:
        raise ValueError("Cargo did not report the benchmark executable")
    rows = []
    for run in range(args.runs):
        env = os.environ.copy()
        env["PATHWAY_BENCH_ITERATIONS"] = str(args.iterations)
        env["PATHWAY_BENCH_ORDER"] = "tower-first" if run % 2 else "pathway-first"
        result = subprocess.run([executable], env=env, capture_output=True, text=True)
        (args.output / f"run-{run + 1}.csv").write_text(result.stdout)
        (args.output / f"run-{run + 1}.stderr").write_text(result.stderr)
        if result.returncode:
            sys.stderr.write(result.stderr)
            raise SystemExit(result.returncode)
        sample = list(csv.DictReader(io.StringIO(result.stdout)))
        if len(sample) != len(STRATEGIES) or {row["strategy"] for row in sample} != STRATEGIES:
            raise ValueError("benchmark did not emit the expected unique strategies")
        for row in sample:
            timing = float(row["ns_per_call"])
            if int(row["iterations"]) != args.iterations or not math.isfinite(timing) or timing <= 0:
                raise ValueError("invalid benchmark measurement")
            for key in ("allocation_iterations", "allocations", "allocated_bytes", "future_bytes", "checksum"):
                if int(row[key]) < 0:
                    raise ValueError("invalid benchmark count")
            if int(row["allocation_iterations"]) != 100_000:
                raise ValueError("invalid allocation iteration count")
            row["run"] = run + 1
        rows.extend(sample)
    strategies = {}
    for name in sorted(STRATEGIES):
        selected = [row for row in rows if row["strategy"] == name]
        strategies[name] = {
            "ns_per_call": summarize([float(row["ns_per_call"]) for row in selected]),
            "allocations": summarize([int(row["allocations"]) for row in selected]),
            "future_bytes": sorted({int(row["future_bytes"]) for row in selected}),
        }
    source_files = [CRATE / "Cargo.toml", *sorted((CRATE / "src").rglob("*.rs"))]
    report = {"schema": 1, "fingerprint": fingerprint, "iterations": args.iterations,
              "cargo": subprocess.check_output(["cargo", "-V"], text=True).strip(),
              "executable_sha256": hashlib.sha256(Path(executable).read_bytes()).hexdigest(),
              "source_sha256": {str(path.relative_to(CRATE)): hashlib.sha256(path.read_bytes()).hexdigest()
                                for path in source_files},
              "benchmark_sha256": hashlib.sha256((CRATE / "benches/stack_smoke.rs").read_bytes()).hexdigest(),
              "manifest_sha256": hashlib.sha256((CRATE / "Cargo.toml").read_bytes()).hexdigest(),
              "lock_sha256": hashlib.sha256((CRATE / "Cargo.lock").read_bytes()).hexdigest(),
              "runs": args.runs, "strategies": strategies,
              "paired_comparisons": paired_comparisons(rows), "comparisons": {}, "notes": []}
    if args.baseline:
        try:
            baseline = json.loads(args.baseline.read_text())
            report["comparisons"], compatible = compare_baseline(report, baseline)
        except (OSError, ValueError, TypeError, AttributeError):
            compatible = False
        if not compatible:
            report["notes"].append("Baseline not compared: data, environment, benchmark, manifest, lockfile or sample count differs.")
    else:
        report["notes"].append("No prior compatible baseline supplied.")
    report["notes"].append("Timing comparisons are informational; a review flag does not fail the build or establish a release threshold.")
    (args.output / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    lines = ["# Pathway stack benchmark", "", f"Runs: {args.runs}; iterations per strategy: {args.iterations}.", "",
             "| Strategy | Median ns/call | MAD | Allocations (100,000 calls) | Future bytes |", "| --- | ---: | ---: | ---: | --- |"]
    for name, values in strategies.items():
        lines.append(f"| {name} | {values['ns_per_call']['median']:.2f} | {values['ns_per_call']['mad']:.2f} | {values['allocations']['median']:.0f} | {values['future_bytes']} |")
    lines += ["", "## Same-run Pathway / Tower", "",
              "Timing ratios below 1 favor Pathway. Allocation and byte differences are Pathway minus Tower per 100,000 calls.", "",
              "| Wrappers | Median timing ratio | Ratio MAD | Allocation difference | Byte difference |",
              "| ---: | ---: | ---: | ---: | ---: |"]
    for wrappers, values in report["paired_comparisons"].items():
        lines.append(f"| {wrappers} | {values['timing_ratio']['median']:.3f} | {values['timing_ratio']['mad']:.3f} | {values['allocation_difference']['median']:.0f} | {values['allocated_bytes_difference']['median']:.0f} |")
    lines += ["", *report["notes"]]
    for name, comparison in report["comparisons"].items():
        lines.append(f"- {name}: {comparison['status']} (ratio {comparison['ratio']:.3f}; noise margin {comparison['noise_margin']:.3f})")
    (args.output / "summary.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
