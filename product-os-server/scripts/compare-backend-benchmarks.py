#!/usr/bin/env python3
"""Compare CSV rows emitted by backend_qualification. Thresholds are optional."""
import argparse
import csv
import statistics

parser = argparse.ArgumentParser()
parser.add_argument("--axum", nargs="+", required=True, help="Axum benchmark log files")
parser.add_argument("--flow", nargs="+", required=True, help="Flow benchmark log files")
parser.add_argument("--min-throughput-ratio", type=float)
parser.add_argument("--max-p99-ratio", type=float)
parser.add_argument("--max-allocation-ratio", type=float)
parser.add_argument("--max-heap-ratio", type=float)
args = parser.parse_args()
metrics = ("requests_per_second", "p95_ns", "p99_ns", "allocations_per_request", "peak_extra_heap_bytes")


def read(paths):
    samples = {}
    for path in paths:
        with open(path, encoding="utf-8") as log:
            rows = csv.reader(line for line in log if line.startswith("/"))
            seen = set()
            for row in rows:
                if len(row) != 6 or row[0] in seen:
                    raise ValueError(f"Invalid or repeated benchmark row in {path}")
                seen.add(row[0])
                values = list(map(float, row[1:]))
                samples.setdefault(row[0], []).append(values)
            if not seen:
                raise ValueError(f"No benchmark rows in {path}")
    return {path: [statistics.median(column) for column in zip(*rows)]
            for path, rows in samples.items()}


axum, flow = read(args.axum), read(args.flow)
if axum.keys() != flow.keys():
    raise SystemExit("Backend workloads differ")
failed = False
print("path,metric,axum,flow,flow_over_axum")
for path in sorted(axum):
    for metric, baseline, candidate in zip(metrics, axum[path], flow[path]):
        ratio = candidate / baseline if baseline else float("inf")
        print(f"{path},{metric},{baseline:g},{candidate:g},{ratio:.3f}")
        if metric == "requests_per_second" and args.min_throughput_ratio is not None:
            failed |= ratio < args.min_throughput_ratio
        for name, limit in (("p99_ns", args.max_p99_ratio),
                            ("allocations_per_request", args.max_allocation_ratio),
                            ("peak_extra_heap_bytes", args.max_heap_ratio)):
            if metric == name and limit is not None:
                failed |= ratio > limit
raise SystemExit(1 if failed else 0)
