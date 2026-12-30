import copy
import unittest

from bench_report import STRATEGIES, compare_baseline, paired_comparisons


def report(median, mad):
    return {
        "schema": 1,
        "fingerprint": {"cpu": "test", "rustc": "test", "system": "test", "machine": "test"},
        "benchmark_sha256": "benchmark",
        "manifest_sha256": "manifest",
        "lock_sha256": "lock",
        "iterations": 100,
        "runs": 7,
        "strategies": {name: {"ns_per_call": {"median": median, "mad": mad}} for name in STRATEGIES},
    }


class BaselineComparisonTests(unittest.TestCase):
    def test_matching_low_noise_regression_is_flagged(self):
        comparison, compatible = compare_baseline(report(150, 1), report(100, 1))
        self.assertTrue(compatible)
        self.assertTrue(all(row["status"] == "review" for row in comparison.values()))

    def test_noise_margin_prevents_false_alarm(self):
        comparison, compatible = compare_baseline(report(150, 30), report(100, 30))
        self.assertTrue(compatible)
        self.assertTrue(all(row["status"] == "within_screen" for row in comparison.values()))

    def test_environment_and_corrupt_baseline_are_not_compared(self):
        current = report(150, 1)
        previous = report(100, 1)
        for key in ("fingerprint", "benchmark_sha256", "manifest_sha256", "lock_sha256", "iterations", "runs"):
            incompatible = copy.deepcopy(previous)
            incompatible[key] = None
            self.assertEqual(compare_baseline(current, incompatible), ({}, False))
        previous["strategies"].clear()
        self.assertEqual(compare_baseline(current, previous), ({}, False))


class PairedComparisonTests(unittest.TestCase):
    def rows(self):
        return [
            {"run": run, "strategy": name,
             "ns_per_call": str((50 if name.startswith("pathway") else 100) * run),
             "allocation_iterations": "100000",
             "allocations": "3" if name.startswith("pathway") else "5",
             "allocated_bytes": "80" if name.startswith("pathway") else "120"}
            for run in (1, 2, 3) for name in STRATEGIES
        ]

    def test_pairs_each_run_and_reports_differences(self):
        for values in paired_comparisons(self.rows()).values():
            self.assertEqual(values["timing_ratio"]["median"], 0.5)
            self.assertEqual(values["timing_ratio"]["mad"], 0.0)
            self.assertEqual(values["allocation_difference"]["median"], -2)
            self.assertEqual(values["allocated_bytes_difference"]["median"], -40)

    def test_ratio_is_paired_before_summarizing(self):
        rows = self.rows()
        native = (1, 2, 100)
        tower = (100, 1, 2)
        for row in rows:
            if row["strategy"].endswith("_0"):
                values = native if row["strategy"].startswith("pathway") else tower
                row["ns_per_call"] = str(values[row["run"] - 1])
        self.assertEqual(paired_comparisons(rows)["0"]["timing_ratio"]["median"], 2)

    def test_invalid_pairs_are_rejected(self):
        rows = self.rows()
        for bad in (rows[:-1], rows + [rows[0]]):
            with self.assertRaises(ValueError):
                paired_comparisons(bad)
        rows[0]["allocation_iterations"] = "1"
        with self.assertRaises(ValueError):
            paired_comparisons(rows)


if __name__ == "__main__":
    unittest.main()
