# Patchwork benchmark tools

These scripts compare Patchwork operations, storage policies, and Git behavior.
They write structured reports.

- `compare_with_git.py` compares common operations with Git.
- `content_shape_profile.py` and `application_codebase_profile.py` describe
  workloads based on file shape and application trees.
- `compression_change_workload.py` and `compression_paired_policies.py`
  compare swatch storage policies.
- `concurrent_worklooms.py` and `concurrent_same_thread_records.py` cover
  concurrent operations.
