import tempfile
import unittest
from pathlib import Path

from compare_parallel_fragments import prepare_files, summarize


class ParallelFragmentBenchmarkTests(unittest.TestCase):
    def test_fixture_files_share_bytes_outside_their_sparse_edits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            paths = prepare_files(root, files=3, bytes_per_file=128 * 1024)
            payloads = [(root / path).read_bytes() for path in paths]

        self.assertEqual([len(payload) for payload in payloads], [128 * 1024] * 3)
        self.assertEqual(sum(left != right for left, right in zip(payloads[0], payloads[1])), 128)
        self.assertEqual(sum(left != right for left, right in zip(payloads[1], payloads[2])), 128)

    def test_summary_uses_paired_ratios(self):
        pairs = [
            {
                "parallelism": 1,
                "current": {
                    "batch_wall_seconds": wall,
                    "child_cpu_seconds_sum": wall,
                    "max_child_peak_rss_kib": 100,
                    "storage": {"logical_bytes": 1000},
                },
                "fragment": {
                    "batch_wall_seconds": fragment_wall,
                    "child_cpu_seconds_sum": fragment_wall,
                    "max_child_peak_rss_kib": 80,
                    "storage": {"logical_bytes": 300},
                },
            }
            for wall, fragment_wall in ((1.0, 2.0), (100.0, 100.0))
        ]

        result = summarize(pairs, [1])["1"]

        self.assertEqual(result["fragment_over_current_wall_ratio"], 1.5)
        self.assertEqual(result["fragment_over_current_cpu_ratio"], 1.5)
        self.assertAlmostEqual(result["fragment_over_current_primary_logical_bytes"], 0.3)


if __name__ == "__main__":
    unittest.main()
