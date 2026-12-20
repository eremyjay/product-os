import unittest

from compare_with_git import file_payload, percentile, summarize


class FilePayloadTests(unittest.TestCase):
    def test_sparse_binary_edit_changes_only_the_selected_span(self):
        baseline = file_payload(3, 0, 128 * 1024, "binary", "sparse-edit")
        edited = file_payload(3, 4, 128 * 1024, "binary", "sparse-edit")
        self.assertEqual(len(edited), len(baseline))
        self.assertEqual(
            sum(left != right for left, right in zip(baseline, edited)), 64
        )
        self.assertEqual(edited, file_payload(3, 4, 128 * 1024, "binary", "sparse-edit"))

    def test_sparse_text_edit_changes_one_fixed_width_line(self):
        baseline = file_payload(7, 0, 4096, "text", "sparse-edit")
        edited = file_payload(7, 2, 4096, "text", "sparse-edit")
        self.assertEqual(len(edited), len(baseline))
        self.assertEqual(edited.count(b"revision=0000"), baseline.count(b"revision=0000") - 1)
        self.assertEqual(edited.count(b"revision=0002"), 1)
        self.assertEqual(edited, file_payload(7, 2, 4096, "text", "sparse-edit"))

    def test_full_rewrite_keeps_revision_wide_binary_changes(self):
        baseline = file_payload(0, 0, 64 * 1024, "binary", "full-rewrite")
        revised = file_payload(0, 1, 64 * 1024, "binary", "full-rewrite")
        self.assertNotEqual(baseline, revised)
        self.assertEqual(len(baseline), len(revised))


class BenchmarkSummaryTests(unittest.TestCase):
    def test_nearest_rank_percentile_matches_parallel_benchmark_convention(self):
        self.assertEqual(percentile([10, 1, 9, 2, 8, 3, 7, 4, 6, 5], 95), 10)
        self.assertEqual(percentile([4], 95), 4)
        self.assertIsNone(percentile([], 95))

    def test_summary_reports_median_p95_and_range_for_each_metric(self):
        measurements = [
            {
                "tool": "patchwork",
                "operation": "status",
                "wall_seconds": wall,
                "child_cpu_seconds": wall / 2,
                "peak_rss_kib": 100 + index,
            }
            for index, wall in enumerate((1, 2, 3, 4, 5, 6, 7, 8, 9, 10))
        ]

        result = summarize(measurements)["patchwork"]["status"]

        self.assertEqual(result["runs"], 10)
        self.assertEqual(result["median_wall_seconds"], 5.5)
        self.assertEqual(result["p95_wall_seconds"], 10)
        self.assertEqual(result["min_wall_seconds"], 1)
        self.assertEqual(result["max_wall_seconds"], 10)
        self.assertEqual(result["p95_peak_rss_kib"], 109)


if __name__ == "__main__":
    unittest.main()
