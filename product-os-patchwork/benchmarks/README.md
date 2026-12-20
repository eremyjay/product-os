# Patchwork efficiency benchmark

Recorded benchmark paths use `<workspace>` and `<home>` in place of local machine paths.

## Release baseline/candidate workload runner (2026-10-26)

[`release_paired_workload.py`](release_paired_workload.py) compares two Patchwork binaries on identical deterministic five-revision workloads in fresh repositories. It alternates baseline/candidate execution order for at least 20 pairs, requires full repository verification and exact Workloom materialization, and records wall time, child CPU, peak RSS, logical repository bytes, allocated-block estimates, and per-pair candidate/baseline ratios. It summarizes median, nearest-rank p95, and range for each binary and the paired ratios. Acceptance requires the median paired candidate/baseline ratio and the candidate-to-baseline ratio of nearest-rank p95 latency to remain within the approved 1.25× envelope. The p95 of paired ratios is preserved as a diagnostic; it is not substituted for the p95 latency comparison because it is sensitive to very short baseline timings. This cell covers initial and incremental include/record plus Workloom creation. `release_paired_weave.py` separately measures weave preview/apply for alternating baseline/candidate pairs and verifies the resulting repository. Bundle, blocking-check, paired concurrency, and remote transfer still require separate acceptance cells.

Example using the release baseline from committed source revision `e68fed018409dc0e562ef5ce4432468472c7ebcb`:

```sh
python3 product-os-patchwork/benchmarks/release_paired_workload.py \
  --baseline /path/to/baseline/pw \
  --candidate product-os-patchwork/target/release/pw \
  --baseline-revision e68fed018409dc0e562ef5ce4432468472c7ebcb \
  --files 1000 --profile mixed --bytes 4096 --changed-percent 10 \
  --edit-percent 1 --pairs 20 --seed 20261026 \
  --json-out plans/patchwork/measurements/release-paired-1000-mixed-4k-sparse-20pair.json
```

The baseline and candidate are identified by source revision and binary SHA-256. The committed baseline may have a different writer policy; reports preserve this limitation rather than treating codec-policy differences as implementation-only changes. The first 100- and 1,000-path cells are archived in [release measurements](../../../plans/patchwork/measurements/). Their median include, record, and Workloom ratios remain within target; some incremental include and record paired-tail ratios exceed 1.25× and remain a measured release miss until the full matrix determines whether they are repeatable.

## Release paired weave measurements (2026-10-27)

[`release_paired_weave.py`](release_paired_weave.py) builds a fresh repository for each binary trial, creates two child threads with disjoint alternating text edits, measures preview and apply wall time/child CPU/peak RSS, verifies exact woven bytes, and runs repository verification. It alternates baseline/candidate order over at least 20 pairs and preserves each completed binary report in `--report-dir` so an interrupted run can resume. The accepted median and nearest-rank p95 latency ratios use the same 1.25× policy as the include/record runner.

Example 100-path cell:

```sh
python3 product-os-patchwork/benchmarks/release_paired_weave.py \
  --baseline /path/to/baseline/pw \
  --candidate product-os-patchwork/target/release/pw \
  --baseline-revision e68fed018409dc0e562ef5ce4432468472c7ebcb \
  --files 100 --bytes-per-file 4096 --pairs 20 --seed 20261027 \
  --report-dir plans/patchwork/measurements/release-paired-weave-100-20pair-resume \
  --json-out plans/patchwork/measurements/release-paired-weave-100-mixed-4k-20pair.json
```

The 100-path report passes all four wall/CPU median and p95 checks: preview wall 0.912×/1.030×, preview CPU 0.972×/1.016×, apply wall 1.021×/1.073×, and apply CPU 1.097×/1.243×. The 1,000-path follow-up also passes all four checks: preview wall/CPU medians 1.002×/0.994× with p95 ratios 0.957×/1.024×, and apply wall/CPU medians 1.002×/0.973× with p95 ratios 0.995×/0.934×. Larger repositories, conflict/binary weaves, storage, and aggregate memory remain uncovered. Reports: [100 paths](../../../plans/patchwork/measurements/release-paired-weave-100-mixed-4k-20pair.json) and [1,000 paths](../../../plans/patchwork/measurements/release-paired-weave-1000-mixed-4k-20pair.json).

## Benchmark-only Brotli codec screen (2026-10-25)

`codec_benchmark.rs` is a separate executable behind the opt-in `benchmark-brotli` Cargo feature. It does not change Patchwork's production writer or persisted format. Build with `cargo build --offline --locked --release --features benchmark-brotli --bin patchwork-codec-benchmark`. It compares Zstandard 1 with Brotli quality 4 (window 22), alternates codec order for at least 20 matched pairs, wraps each raw file swatch in a bounded version-1 benchmark envelope, verifies byte-for-byte decoding, and recomputes the canonical Patchwork file swatch ID. The envelope enforces a 64 MiB decoded-size limit. It reports stored bytes, median, nearest-rank p95, range, encode/decode wall and process CPU, exact materialization, and stable IDs. Peak RSS is reported once for the benchmark process and is not attributable to an individual codec.

Reproduce the cells with `--profile text|mixed|binary --files N --bytes N --pairs 20 --seed 20261025`. Results are in `results/codec-brotli-*-20pair.json` and archived under [release measurements](../../../plans/patchwork/measurements/). The 1,000 × 4 KiB text cell stored 14.4% fewer bytes with Brotli, with 1.91× encode CPU and 1.42× decode CPU. The mixed cell saved only 0.6%, while encode/decode CPU rose 3.49×/2.75×. Binary saved 0.1% while encode/decode CPU rose 5.00×/4.08×. For 100 × 64 KiB text, Brotli stored 14.5% fewer bytes but used 2.13× encode CPU and 1.16× decode CPU. Mixed/binary 64 KiB cells saved at most 0.1% and encode CPU rose about 2.1×.

Every 20-trial observation preserved canonical IDs and exact bytes. At the approved 25% performance regression ceiling, this codec screen rejects Brotli for the mixed and binary cases and for text materialization workloads. Single-swatch writes now default to raw; selective Zstandard remains opt-in and full Zstandard is benchmark-only. This is a codec-level decision screen, not a Patchwork include/record/Workloom end-to-end acceptance run: it does not provide per-codec RSS, allocated blocks, sparse-edit/rewrite history behavior, bundle behavior, or complete workload budgets.

## Compression change-workload harness (2026-10-24)

The reproducible per-cell runner is [`compression_change_workload.py`](compression_change_workload.py). It compares raw, selective, and full Zstandard level 1 policies on generated histories, records logical repository size after each revision, creates a Workloom from the newest revision, checks exact materialized bytes, and runs `verify`. Packed swatches keep Patchwork’s existing adaptive compression threshold. Full compression attempts every file swatch and stores the single-swatch envelope only when smaller; it is benchmark-only. New file and symlink writes default to raw, while selective uses `PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION=on`.

Run an independent cell with `--files`, `--profile`, `--bytes`, `--changed-percent`, `--edit-percent` or `--edit-bytes`, `--full-rewrite`, `--policy`, `--runs`, and `--json-out`. The JSON captures per-revision primary-store bytes, estimated allocated blocks, child wall/CPU/RSS, Workloom metrics, exact materialization, verification, Zstandard attempted/stored counts and byte/time counters, host/filesystem, build hash, and workload seed. Whole-file compression does not reuse unchanged regions across file versions.

### Owner-approved paired-policy workload (2026-10-25)

The acceptance harness is [`compression_paired_policies.py`](compression_paired_policies.py). It invokes the same release binary against fresh generated repositories, alternates raw and full-Zstandard policy order within each pair, and includes exact Workloom materialization and verification. Command:

```sh
python3 product-os-patchwork/benchmarks/compression_paired_policies.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 1000 --profile mixed --bytes 4096 --changed-percent 10 \
  --edit-percent 1 --pairs 20 --seed 20261025 \
  --json-out product-os-patchwork/benchmarks/results/compression-paired-1000-mixed-4k-sparse-fullzstd-20pair.json
```

This paired policy cell rejects full-Zstandard writes for the release default against raw writes. Median include CPU rose 14%; median initial record wall rose 18%; median Workloom creation wall rose 97% and its paired-ratio nearest-rank p95 was 3.95×. Workloom creation CPU rose 15% at the median and 57% at the paired-ratio p95. The paired-ratio p95 for include and record also exceeded 1.25×, with large wall-time spread on the host. Logical repository bytes fell 42.8%, while estimated APFS allocated blocks were unchanged. All 40 repositories verified and materialized exact bytes. The full report is archived at [compression-paired-1000-mixed-4k-sparse-fullzstd-20pair.json](../../../plans/patchwork/measurements/compression-paired-1000-mixed-4k-sparse-fullzstd-20pair.json). New single-swatch writes now use the raw baseline policy; full compression remains available only for benchmark comparisons.

For example, rerun the 10,000-file broad localized full-policy cell with:

```sh
python3 product-os-patchwork/benchmarks/compression_change_workload.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 10000 --profile mixed --bytes 4096 --changed-percent 100 \
  --edit-percent 1 --policy full --runs 10 --seed 20261024 \
  --json-out product-os-patchwork/benchmarks/results/compression-final-10000-mixed-4k-100pct-localized-full-10run.json
```

### 1,000-file sparse mixed cell

Three fresh trials per policy used 1,000 mixed 4 KiB files, five revisions, 1% of files changed per revision, and 1% localized edits. Raw reports: [`raw`](results/compression-change-1000-mixed-4k-1pct-sparse-raw-3run.json), [`selective`](results/compression-change-1000-mixed-4k-1pct-sparse-selective-3run.json), and [`full`](results/compression-change-1000-mixed-4k-1pct-sparse-full-3run.json). These totals measure `.patchwork` only. Median primary-store bytes at revision five were 4,961,120 B raw, 4,960,780 B selective, and 2,870,205 B full (42.1% below raw). Estimated allocated blocks were 5,046,272 B for all three policies. Workloom creation medians were 306 ms raw, 345 ms selective, and 685 ms full. Full attempted compression on 1,050 swatches, stored 525, and compressed 4,308,000 raw bytes to 2,206,139 payload bytes; its accumulated compression/decompression time was 19.3/16.2 ms. All nine repositories passed `verify`, and their newest Worklooms matched every expected file byte.

For the separate 1,000-file all-text 4 KiB screen, the three-trial 1%/64-byte-edit and 1%/full-rewrite cells produced the same median revision-five store sizes: 4,960,454 B raw, 4,960,805 B selective, and 775,867 B full. Full stored all 1,050 attempted swatches. Allocated-block estimates remained 5,046,272 B; Workloom creation was 340 ms raw versus 1,294 ms full. The corresponding six reports are `compression-screen-1000-text-4k-1pct-{localized,rewrite}-{raw,selective,full}-3run.json`.

### 1,000-file screening and mixed change matrix

The 4 KiB text and binary screen covers 1% and 100% changed files, with localized edits and full rewrites. For text, full compression reduced revision-five logical bytes by 84–90% and made newest-revision Workloom creation 2.7–3.8× slower. Binary storage did not shrink: full compression attempted 1,050 or 6,000 swatches per workload and stored none; it added up to about 50 ms of compression CPU in the largest binary cells. The text and binary reports are `compression-screen-1000-{text,binary}-4k-...-3run.json` in `results/`.

The mixed 4 KiB quantity matrix covers 1%, 10%, and 100% changed files with 64-byte or 1% localized edits, plus 10% and 100% full rewrites. At 10% localized change, full reduced median revision-five logical bytes from 6,915,855 B to 3,954,274 B (42.8%), while newest Workloom creation rose from 262 ms to 967 ms. At 100% localized change, it reduced 26,468,384 B to 14,795,704 B (44.1%) and increased Workloom time from 233 ms to 575 ms. The 10% full-rewrite cell saved about 43.2% and took 2.4× longer to create the Workloom. In these cells, allocated-block estimates were unchanged at each workload size. Selective compression did not store any single swatches because these files are below its threshold. The matrix is in `compression-mixed-1000-4096-...-3run.json`.

At 64 KiB, the existing packed-swatch path already adaptively compresses entries. Full compression changed mixed logical storage by less than 0.2% in the localized cells, with broadly similar Workloom time; for the 10% full rewrite it produced essentially no storage change and took 2.2× longer to create the Workloom. Three trials are noisy, but the incremental space benefit is too small to justify enabling this policy. The reports are `compression-mixed-1000-65536-...-3run.json`. The separate 64-byte file sensitivity reports are `compression-small-64B-1000-1pct-...-3run.json`.

### 10,000-file finalists

Raw and full policies each ran ten fresh 10,000-file, five-revision mixed 4 KiB histories for 1% localized edits, 100% localized edits, and 10% full rewrites. Every trial passed exact Workloom materialization and `verify`. The table reports revision-five storage and operation timing; p95 is nearest-rank (the maximum for n=10). Allocated bytes are `st_blocks * 512` estimates.

| Change case | Policy | Logical bytes / allocated estimate | Include ms (median / p95) | Record ms (median / p95) | Workloom ms (median / p95) |
| --- | --- | ---: | ---: | ---: | ---: |
| 1% localized | Raw | 49.0 / 49.1 MB | 463 / 2,387 | 214 / 287 | 1,736 / 3,700 |
|  | Full | 28.1 / 49.1 MB | 663 / 811 | 227 / 249 | 3,120 / 6,192 |
| 100% localized | Raw | 264.1 / 264.1 MB | 56,993 / 72,554 | 358 / 574 | 1,568 / 2,396 |
|  | Full | 147.4 / 264.1 MB | 52,464 / 70,765 | 349 / 704 | 3,455 / 5,594 |
| 10% full rewrite | Raw | 68.5 / 68.6 MB | 5,427 / 6,480 | 235 / 245 | 1,700 / 1,772 |
|  | Full | 38.6 / 68.6 MB | 5,623 / 6,564 | 231 / 244 | 3,299 / 4,227 |

Full compression reduced logical storage by 42.7–44.2% across the three finalists, but allocated-block estimates did not change. Include and record costs stayed similar; newest Workloom creation was 1.8–2.2× slower. These results support raw as the release default: the logical-byte reduction did not translate to lower estimated physical allocation and came with slower Workloom creation. Reports are `compression-final-10000-mixed-4k-{1pct-localized,100pct-localized,10pct-rewrite}-{raw,full}-10run.json` in `results/`.

The final policy pair ran raw before full for each workload, rather than alternating policy order; host cache and run-order effects are not controlled. The nearest-rank p95 equals the maximum at ten trials, so treat it as an observed extreme, not a stable tail estimate. The 10,000-file verification step is outside the operation timings and took several minutes per trial on this host.

### Weave integration

Three trials per policy tested a clean disjoint weave and an overlapping edit on a 1,000-file mixed 4 KiB fixture. All raw and full disjoint previews were clean and applied successfully; all overlapping previews reported the expected conflict; all twelve repositories passed `verify`.

| Case | Policy | Preview median (range) | Weave median (range) | Outcome |
| --- | --- | ---: | ---: | --- |
| Disjoint | Raw | 694 ms (676–700) | 1,133 ms (1,098–1,139) | Clean, applied |
| Disjoint | Full | 708 ms (707–709) | 1,129 ms (1,104–1,130) | Clean, applied |
| Overlap | Raw | 673 ms (662–693) | — | Conflict as expected |
| Overlap | Full | 706 ms (703–707) | — | Conflict as expected |

Full compression did not materially change weave time or outcome in this fixture. Reports: `compression-weave-1000-{disjoint,overlap}-{raw,full}-3run.json`.

### Decision and limits

Raw single-swatch writes are the product default. Full compression saves about 43% of logical storage on compressible mixed histories, but it did not reduce the APFS allocation estimate at the tested sizes and makes Workloom materialization roughly twice as slow. It provides no storage benefit for binary data; at 64 KiB the existing adaptive packed-swatch compression already captures nearly all available savings. Selective compression remains opt-in with `PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION=on`; full compression is reserved for benchmark comparison.

These are deterministic generated workloads from one macOS arm64/APFS host. Whole-file compression does not reuse unchanged regions across versions. Allocated-block estimates do not reveal APFS shared extents, and the ten-run final policy order was not alternated.

## Three-run 1,000-file mixed comparison (2026-10-22)

Raw output: [`results/medium-paired-20261022.json`](results/medium-paired-20261022.json). Command:

```sh
python3 product-os-patchwork/benchmarks/compare_with_git.py \
  --patchwork product-os-patchwork/target/release/patchwork \
  --files 1000 --bytes-per-file 4096 --revisions 2 \
  --edited-files-per-revision 10 --worklooms 1 --runs 3 \
  --content-profile mixed \
  --json-out product-os-patchwork/benchmarks/results/medium-paired-20261022.json
```

This alternating-order macOS arm64 run used 1,000 generated 4 KiB mixed text/binary files plus the six-file sample Rust fixture, two revisions, and one Workloom. Git history was packed before storage measurement. The harness warmed both repositories before each matched command pair; page-cache residency remains uncontrolled. Times are end-to-end child wall time, with child CPU and peak RSS reported separately.

| Operation | Patchwork median (range) | Git median (range) | Patchwork median child CPU / peak RSS | Git median child CPU / peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Initial include / add | 529 ms (500–547) | 758 ms (734–764) | 322 ms / 14,000 KiB | 590 ms / 5,792 KiB |
| Initial record | 62 ms (60–72) | 60 ms (54–63) | 13 ms / 4,816 KiB | 41 ms / 5,872 KiB |
| Later include / add | 57 ms (53–59) | 34 ms (34–37) | 11 ms / 5,840 KiB | 26 ms / 5,512 KiB |
| Later record | 65 ms (62–71) | 54 ms (51–103) | 24 ms / 5,800 KiB | 36 ms / 6,160 KiB |
| Status | 18 ms (18–18) | 28 ms (28–29) | 18 ms / 6,032 KiB | 20 ms / 5,616 KiB |
| Bounded history | 7 ms (7–7) | 25 ms (25–26) | 4 ms / 2,512 KiB | 15 ms / 4,880 KiB |
| Workloom / workspace creation | 221 ms (217–302) | 339 ms (329–361) | 205 ms / 5,184 KiB | 194 ms / 5,712 KiB |

Median primary logical storage was 8,825,562 B for Patchwork and 5,456,165 B for Git (61.7% more); allocated-block estimates were 8,929,280 B and 5,591,040 B. The additional Workloom was effectively equal in logical size: 4,107,946 B and 4,107,171 B. These allocated-block figures are not unique physical extents. With three runs, the harness's nearest-rank p95 equals the maximum; this is an exploratory medium-size sample, not a stable tail estimate or acceptance result. This paired sample does not cover 10,000 files, cold-cache behavior, trial looms, weave, bundles, recovery, or concurrent workloads; a separate 100-file content-shape sample follows.

## Three-run paired 10,000-file mixed comparison (2026-10-22)

Raw output: [`results/large-paired-10000-20261022.json`](results/large-paired-10000-20261022.json). Command:

```sh
python3 product-os-patchwork/benchmarks/compare_with_git.py \
  --patchwork product-os-patchwork/target/release/patchwork \
  --files 10000 --bytes-per-file 4096 --revisions 2 \
  --edited-files-per-revision 10 --worklooms 1 --runs 3 \
  --content-profile mixed \
  --json-out product-os-patchwork/benchmarks/results/large-paired-10000-20261022.json
```

On macOS arm64, each fresh pair used 10,000 generated 4 KiB mixed text/binary files plus the six-file Rust fixture, two revisions, and one Workloom. Setup is outside the timed operations; matched commands alternate first-tool order and both repositories are read before each pair to attempt a warm-cache baseline. Page-cache residency remains uncontrolled.

| Operation | Patchwork median (range) | Git median (range) |
| --- | ---: | ---: |
| Initial include / add | 12.77 s (5.03–12.91) | 17.71 s (10.35–35.71) |
| Initial record | 152 ms (145–184) | 229 ms (199–316) |
| Later include / add | 126 ms (115–222) | 125 ms (101–246) |
| Later record | 272 ms (225–374) | 104 ms (72–197) |
| Status | 139 ms (114–170) | 56 ms (47–57) |
| History | 31 ms (13–60) | 143 ms (35–318) |
| Workloom / workspace creation | 2.32 s (2.24–9.63) | 1.35 s (1.23–2.65) |

Patchwork's initial include median was lower, but its median peak RSS for that operation was 102,016 KiB versus Git's 7,088 KiB. Later record and status were slower, and Workloom creation had a 9.63 s observed outlier. Median primary logical storage was 86,642,014 B versus 53,963,117 B (+60.6%); the additional workspace was effectively equal, making combined logical bytes +34.4%. Three runs make each nearest-rank p95 the observed maximum; this confirms a large-repository point in the size matrix but does not establish stable tails or a general performance pass. The separated content-shape profile below uses 100 files only and does not establish large-corpus behavior. Allocated bytes are estimates, not unique physical extents.

## Patchwork-only separated content-shape profile (2026-10-23)

Raw output: [`results/content-shapes-100-3run-20261023.json`](results/content-shapes-100-3run-20261023.json). The reproducible harness is [`content_shape_profile.py`](content_shape_profile.py). Three fresh 100-file repositories per profile used 64-byte small-text files, 64 KiB Rust-like source files, or 64 KiB deterministic binary files. File creation and initialization were outside timing; the harness measured initial `include` and `record`, then verified the repository. Command:

```sh
python3 product-os-patchwork/benchmarks/content_shape_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 100 --small-bytes 64 --large-bytes 65536 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/content-shapes-100-3run-20261023.json
```

| Content profile | Operation | Median wall (range) | Median child CPU (range) | Median peak RSS (range) |
| --- | --- | ---: | ---: | ---: |
| Small text, 6,400 B total | Include | 317 ms (302–331 ms) | 38 ms (36–38 ms) | 4,864 KiB (4,864–4,896) |
|  | Record | 55 ms (52–61 ms) | 7 ms (7–8 ms) | 3,616 KiB (3,616–3,648) |
| Rust-like source, 6.25 MiB total | Include | 6.12 s (328 ms–8.85 s) | 83 ms (31–87 ms) | 6,512 KiB (6,288–6,528) |
|  | Record | 63 ms (61–490 ms) | 9 ms (7–21 ms) | 3,696 KiB (3,648–3,696) |
| Binary, 6.25 MiB total | Include | 319 ms (296–329 ms) | 34 ms (34–40 ms) | 6,304 KiB (6,304–6,464) |
|  | Record | 54 ms (53–56 ms) | 7 ms (7–7 ms) | 3,616 KiB (3,616–3,632) |

The source-like profile had large wall/CPU gaps and outliers, consistent with host or filesystem stalls but not isolating their cause. The generated files, three trials, uncontrolled cache residency, and single macOS/APFS host make this an exploratory shape check; it does not represent a complete codebase, compare with Git, or establish stable tails or storage efficiency.

### 1,000-file content-shape follow-up (2026-10-23)

Raw output: [`results/content-shapes-1000-3run-20261023.json`](results/content-shapes-1000-3run-20261023.json). The same harness ran three fresh 1,000-file repositories per profile, with setup outside timed include/record and `verify` after recording. Command:

```sh
python3 product-os-patchwork/benchmarks/content_shape_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 1000 --small-bytes 64 --large-bytes 65536 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/content-shapes-1000-3run-20261023.json
```

| Content profile | Operation | Median wall (range) | Median child CPU (range) | Median peak RSS (range) |
| --- | --- | ---: | ---: | ---: |
| Small text, 64,000 B total | Include | 3.90 s (3.60–3.94 s) | 900 ms (669–907 ms) | 13,824 KiB (13,808–13,856) |
|  | Record | 79 ms (71–80 ms) | 13 ms (12–13 ms) | 4,816 KiB (4,800–4,816) |
| Rust-like source, 62.5 MiB total | Include | 5.46 s (3.96–7.04 s) | 452 ms (436–1,110 ms) | 15,168 KiB (15,152–15,184) |
|  | Record | 88 ms (86–110 ms) | 14 ms (13–24 ms) | 4,832 KiB (4,832–4,864) |
| Binary, 62.5 MiB total | Include | 4.18 s (3.87–4.90 s) | 944 ms (924–1,012 ms) | 15,136 KiB (15,040–15,216) |
|  | Record | 96 ms (88–111 ms) | 19 ms (12–23 ms) | 4,816 KiB (4,800–4,816) |

All nine repositories passed `verify`. These generated profiles show a 1,000-file point for separated content shapes, but remain Patchwork-only, single-host, three-run diagnostics with uncontrolled cache residency. The source-like fixture is highly repetitive and compressible, and observed spread/outliers prevent treating these as stable performance limits or representative application-codebase results.

### 10,000-file small-text follow-up (2026-10-23)

Raw output: [`results/content-shapes-10000-small-text-3run-20261023.json`](results/content-shapes-10000-small-text-3run-20261023.json). To bound the large-corpus run, this used only the 64-byte small-text profile; large source and binary content shapes were not repeated at 10,000 files. Command:

```sh
python3 product-os-patchwork/benchmarks/content_shape_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 10000 --small-bytes 64 --shapes small-text --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/content-shapes-10000-small-text-3run-20261023.json
```

The 10,000-file repositories each contained 640,000 B of input files. All three passed `verify` after include and record.

| Operation | Median wall (range) | Median child CPU (range) | Median peak RSS (range) |
| --- | ---: | ---: | ---: |
| Include | 32.36 s (31.30–40.60 s) | 7.51 s (6.63–9.28 s) | 102,576 KiB (101,056–103,088) |
| Record | 200 ms (195–200 ms) | 63 ms (62–63 ms) | 15,280 KiB (15,248–15,312) |

This is a Patchwork-only, single-host, three-run sample with uncontrolled cache residency; the maximum is the observed p95. It does not compare with Git or establish a stable tail or general efficiency result.

### 10,000-file 4 KiB source and binary follow-up (2026-10-23)

Raw output: [`results/content-shapes-10000-4k-source-binary-3run-20261023.json`](results/content-shapes-10000-4k-source-binary-3run-20261023.json). Three fresh repositories per shape used 10,000 generated 4 KiB files (40,960,000 B of input content), with setup outside include/record timing and `verify` after each record. Command:

```sh
python3 product-os-patchwork/benchmarks/content_shape_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 10000 --large-bytes 4096 --shapes large-source binary --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/content-shapes-10000-4k-source-binary-3run-20261023.json
```

| Content profile | Operation | Median wall (range) | Median child CPU (range) | Median peak RSS (range) |
| --- | --- | ---: | ---: | ---: |
| Rust-like source, 39.06 MiB total | Include | 45.27 s (44.86–54.22 s) | 8.55 s (5.59–9.87 s) | 103,072 KiB (101,152–103,072) |
|  | Record | 205 ms (201–223 ms) | 67 ms (61–72 ms) | 15,280 KiB (14,912–15,328) |
| Binary, 39.06 MiB total | Include | 40.62 s (35.04–61.89 s) | 7.23 s (3.33–8.01 s) | 100,608 KiB (100,320–100,880) |
|  | Record | 197 ms (196–215 ms) | 61 ms (60–72 ms) | 15,248 KiB (15,232–15,328) |

All six repositories passed `verify`. This extends the 10,000-file shape matrix to 4 KiB source-like and binary inputs; it does not match the 64 KiB-per-file shape used at 100/1,000 files. The fixtures remain generated and Patchwork-only on one host, cache residency is uncontrolled, and three runs do not provide stable tail estimates or a representative full-codebase result.

## Patchwork application source-tree profile (2026-10-23)

Raw output: [`results/application-codebase-10run-20261023.json`](results/application-codebase-10run-20261023.json). The reproducible [`application_codebase_profile.py`](application_codebase_profile.py) copied the complete Patchwork crate into ten fresh temporary repositories, excluding build output and prior benchmark results. Each copy had 48 files totaling 2,687,495 bytes. Setup was outside timing; the runner measured include and record, warmed status once, measured cached status, then ran `verify` on every repository. Command:

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw --runs 10 \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-10run-20261023.json
```

| Operation | Median wall (range) | Nearest-rank p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Include | 279 ms (161 ms–1.014 s) | 1.014 s | 48 ms | 7,984 KiB |
| Record | 68 ms (56–150 ms) | 150 ms | 10 ms | 3,584 KiB |
| Cached status (warmed once) | 13 ms (10–16 ms) | 16 ms | 6 ms | 3,760 KiB |

All ten copies passed `verify`. Include had a 1.014 s wall-time outlier with 62 ms child CPU; the profile does not isolate the source of that wait. This measures the real Patchwork crate source tree, but it is only 48 files and does not represent larger application codebases. Ten trials give an observed tail estimate, not a stable p95 bound. Cache residency is uncontrolled; this is a single-host Patchwork-only sample without allocated-byte or unique-extent measurement.

### VS Code agent application follow-up (2026-10-23)

Raw output: [`results/application-codebase-agents-vscode-10run-20261023.json`](results/application-codebase-agents-vscode-10run-20261023.json). The same runner profiled the complete `src/product-os-agents-vscode` tree, excluding build output and vendored dependencies: 147 files and 9,999,919 bytes. Each of ten fresh copies passed `verify`; status was warmed once before its timed cached run.

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --source-tree src/product-os-agents-vscode --runs 10 \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-agents-vscode-10run-20261023.json
```

| Operation | Median wall (range) | Nearest-rank p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Include | 909 ms (362 ms–1.327 s) | 1.327 s | 116 ms | 15,304 KiB |
| Record | 70 ms (51–81 ms) | 81 ms | 10 ms | 3,824 KiB |
| Cached status (warmed once) | 14 ms (8–17 ms) | 17 ms | 8 ms | 4,296 KiB |

This is a real TypeScript application codebase and a stronger representation point than the 48-file Patchwork crate, but it is still one 147-file tree with ten trials. Cache residency is uncontrolled, nearest-rank p95 is an observed tail estimate, and the profile has no Git comparison or trustworthy allocated/unique-extent data.

### Thirty-run repeat

Raw output: [`results/application-codebase-agents-vscode-30run-20261023.json`](results/application-codebase-agents-vscode-30run-20261023.json). The same command was repeated with `--runs 30`; all 30 copies passed `verify`, and every copy contained 147 files and 9,999,919 bytes.

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --source-tree src/product-os-agents-vscode --runs 30 \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-agents-vscode-30run-20261023.json
```

| Operation | Median wall (range) | Nearest-rank p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Include | 869 ms (503 ms–3.457 s) | 1.891 s | 150 ms | 15,712 KiB |
| Record | 76 ms (49–90 ms) | 86 ms | 12 ms | 3,832 KiB |
| Cached status (warmed once) | 15 ms (9–21 ms) | 21 ms | 9 ms | 4,296 KiB |

The include p95 is substantially above its median while child CPU remains much lower, so the long tail is dominated by waiting outside measured CPU; this sample does not isolate which filesystem stage or external load caused it. Thirty same-day trials improve the quantile estimate but do not establish cross-day or cross-machine stability. Cache residency remains uncontrolled, and the run is Patchwork-only.

### Uncached and cached status on the application tree

Raw output: [`results/application-codebase-agents-vscode-status-cache-10run-20261023.json`](results/application-codebase-agents-vscode-status-cache-10run-20261023.json). The source-tree runner removes the disposable `.patchwork/loom-observations.zst` cache before measuring the first status, checks that the command recreated it, warms status once, then measures cached status. All ten fresh copies passed `verify`.

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --source-tree src/product-os-agents-vscode --runs 10 \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-agents-vscode-status-cache-10run-20261023.json
```

| Status path | Median wall (range) | Nearest-rank p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Observation cache absent | 38 ms (33–42 ms) | 42 ms | 49 ms | 4,408 KiB |
| Observation cache warmed once | 13 ms (12–16 ms) | 16 ms | 9 ms | 4,288 KiB |

This isolates Patchwork's disposable observation cache. It does not clear or control the operating-system page cache, and ten same-day trials do not establish a stable tail estimate or cross-day behavior.

### Diagnostic include durability trace

Raw output: [`results/application-codebase-agents-vscode-include-durability-trace-5run-20261023.json`](results/application-codebase-agents-vscode-include-durability-trace-5run-20261023.json). Five fresh copies of the same application tree were run with `PATCHWORK_TRACE_DURABILITY=1` for include only; all five passed `verify`:

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --source-tree src/product-os-agents-vscode --runs 5 \
  --trace-include-durability \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-agents-vscode-include-durability-trace-5run-20261023.json
```

| Sync kind | Count per include | Median cumulative elapsed (range) |
| --- | ---: | ---: |
| Swatch files | 132 | 520 ms (499 ms–1.274 s) |
| Swatch shard directories | 16 | 109 ms (91–134 ms) |
| Atomic metadata files | 3 | 10 ms (9–12 ms) |
| Patchwork root directories | 2 | 6 ms (5–7 ms) |
| Swatches and seams directories | 2 total | 6 ms (6–7 ms) |
| Packed swatch file | 1 | 7 ms (5–13 ms) |

Traced include wall time was 779 ms median (734–948 ms), with 107 ms median child CPU. Cumulative swatch-file sync time was the largest measured category, consistent with sync waiting contributing to the wall/CPU gap. Per-file sync intervals overlap across workers and can sum to more than command wall time; tracing adds overhead, and this five-run diagnostic does not establish that sync waiting caused the untraced 3.457 s outlier or justify changing durability ordering.

### Rust agent application follow-up (2026-10-23)

Raw output: [`results/application-codebase-agents-rust-30run-20261023.json`](results/application-codebase-agents-rust-30run-20261023.json). The same runner copied the complete `src/product-os-agents` application tree into 30 fresh repositories. Generated and vendored directories were excluded; every copy contained 470 files and 3,192,955 bytes, setup stayed outside timing, and every repository passed `verify`.

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --source-tree src/product-os-agents --runs 30 \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-agents-rust-30run-20261023.json
```

| Operation | Median wall (range) | Nearest-rank p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Include | 2.159 s (1.007–26.930 s) | 18.588 s | 256 ms | 11,184 KiB |
| Record | 72 ms (52–435 ms) | 264 ms | 11 ms | 4,304 KiB |
| Status with observation cache absent | 55 ms (35–219 ms) | 78 ms | 53 ms | 5,200 KiB |
| Cached status | 16 ms (14–74 ms) | 29 ms | 14 ms | 5,152 KiB |

The 470-file tree expands the realistic source-code scale beyond the 147-file VS Code application. Its include p95 is far above the median, with low child CPU relative to wall time; the outlier mechanism is not identified. The 30 runs are from one day on one host, and the size matrix, cross-day stability, OS cold-cache status, allocated bytes, and unique extents remain unmeasured. This is a tail observation, not an acceptance result.

The diagnostic [`five-run durability trace`](results/application-codebase-agents-rust-include-durability-trace-5run-20261023.json) used the same source tree. Traced include wall time ranged from 2.437–3.068 s, while cumulative swatch-file sync ranged from 2.053–2.485 s and shard-directory sync from 116–146 ms. The highest traced sync total did not coincide with the slowest traced wall time, and these five traced runs did not reproduce the 18.588 s p95 or 26.930 s maximum. Per-file sync intervals overlap and trace adds overhead, so this diagnostic does not explain the long untraced tail or justify changing durability ordering.

### Content-heavy application package follow-up (2026-10-23)

Raw output: [`results/application-codebase-blockwise-model-10run-20261023.json`](results/application-codebase-blockwise-model-10run-20261023.json). This ten-run Patchwork-only profile copied the complete `src/product-os-blockwise-language-model` package into fresh repositories. Generated and vendored directories were excluded; each copy had 2,082 files and 61,467,751 bytes. Setup was outside timing, and all copies passed `verify`.

```sh
python3 product-os-patchwork/benchmarks/application_codebase_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --source-tree src/product-os-blockwise-language-model --runs 10 \
  --json-out product-os-patchwork/benchmarks/results/application-codebase-blockwise-model-10run-20261023.json
```

| Operation | Median wall (range) | Observed p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Include | 10.646 s (10.407–14.224 s) | 14.224 s | 887 ms | 35,136 KiB |
| Record | 109 ms (100–144 ms) | 144 ms | 18 ms | 6,000 KiB |
| Status with observation cache absent | 145 ms (140–181 ms) | 181 ms | 308 ms | 7,896 KiB |
| Cached status | 26 ms (26–28 ms) | 28 ms | 32 ms | 8,208 KiB |

This is a content-heavy application package containing data and model files, not a source-only tree. Ten-run p95 is the observed maximum, cache residency is uncontrolled, and the result does not establish cross-day tails, allocated bytes, or unique physical extents. It adds a realistic 2,082-file scale point but does not complete the full application size matrix.

## Concurrent Workloom creation at 1,000 files (2026-10-22)

Raw output: [`results/concurrent-worklooms-1000-20261022.json`](results/concurrent-worklooms-1000-20261022.json). Command:

```sh
python3 product-os-patchwork/benchmarks/concurrent_worklooms.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 1000 --bytes-per-file 4096 --parallelism 1 4 8 \
  --materialization-workers 2 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-worklooms-1000-20261022.json
```

On the same macOS arm64 host, each trial concurrently created independent Worklooms from one 1,000-file repository, then recovered the repository and verified each Workloom. Recovery and verification are outside the reported creation wall interval.

| Simultaneous creates | Median creation wall | Observed range | Median aggregate child CPU | Median Worklooms/s | Median largest single-process peak RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 240 ms | 217–323 ms | 211 ms | 4.16 | 4,928 KiB |
| 4 | 545 ms | 545–559 ms | 1,049 ms | 7.33 | 5,056 KiB |
| 8 | 1,124 ms | 1,011–1,478 ms | 2,226 ms | 7.12 | 5,168 KiB |

Throughput improved from one to four simultaneous creates, then did not improve at eight in this sample. This is one-host, three-trial evidence for independent Workloom creation only. The harness reports the largest individual process peak, not simultaneous aggregate RSS; it does not cover conflicts on one thread pointer or competing file edits, and it does not establish a stable p95.

### Ten-run 1,000-file update (2026-10-22)

Raw output: [`results/concurrent-worklooms-1000-10run-20261022.json`](results/concurrent-worklooms-1000-10run-20261022.json). Command:

```sh
python3 product-os-patchwork/benchmarks/concurrent_worklooms.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 1000 --bytes-per-file 4096 --parallelism 1 4 8 \
  --materialization-workers 2 --runs 10 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-worklooms-1000-10run-20261022.json
```

The harness now stores each create process's wall time from launch through completion. Across ten fresh repositories per setting, median group creation wall time was 247 ms, 555 ms, and 1,090 ms at 1/4/8 simultaneous creates; median throughput was 4.05, 7.21, and 7.34 Worklooms/s. Across 10/40/80 individual creates, median per-create wall time was 246/527/1,027 ms and nearest-rank p95 was 388/648/1,342 ms. The 10-run group p95 is the observed maximum (388/685/1,413 ms), not a stable tail estimate. Median largest individual process RSS was 4,984/5,104/5,168 KiB; this is not simultaneous aggregate memory. Eight-way throughput remains effectively at the four-way plateau while per-create latency rises. This single-host independent-creation profile does not measure same-thread contention or concurrent file edits, and cache residency remains uncontrolled.

### Shared-thread record contention (2026-10-22)

Raw output: [`results/concurrent-same-thread-100-3run-20261022.json`](results/concurrent-same-thread-100-3run-20261022.json). Command:

```sh
python3 product-os-patchwork/benchmarks/concurrent_same_thread_records.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 100 --bytes-per-file 4096 --parallelism 1 4 8 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-same-thread-100-3run-20261022.json
```

Each trial prepared 1, 4, or 8 Worklooms from one shared thread, put one distinct pending file in each, then timed only the simultaneous `record` commands. Setup, status checks, and repository verification were outside the timed interval. In all nine trials, one record won and every loser received the stale-thread error while retaining its pending file; repository verification passed.

| Competing Worklooms | Median group wall (range) | Observed group p95 | Successful records/s | Median conflicts | Median child CPU sum | Median largest single-process RSS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 80 ms (68–112) | 112 ms | 12.53 | 0 | 22 ms | 5,232 KiB |
| 4 | 77 ms (75–78) | 78 ms | 12.99 | 3 | 44 ms | 5,264 KiB |
| 8 | 87 ms (75–196) | 196 ms | 11.44 | 7 | 100 ms | 5,312 KiB |

With only three group trials, p95 is the observed maximum. Summed per-process peak RSS was about 19 MiB at four writers and 38 MiB at eight, but this is an upper bound, not simultaneous group memory. This exploratory single-host sample shows no throughput gain from increasing same-thread contention; it does not measure concurrent file edits or establish stable tail or aggregate-memory bounds. Cache residency is uncontrolled.

### 500-file follow-up (2026-10-23)

Raw output: [`results/concurrent-same-thread-500-3run-20261023.json`](results/concurrent-same-thread-500-3run-20261023.json). The Patchwork-only harness used the release binary and the same 4 KiB text corpus profile, with setup outside timed record commands:

```sh
python3 product-os-patchwork/benchmarks/concurrent_same_thread_records.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 500 --bytes-per-file 4096 --parallelism 1 4 8 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-same-thread-500-3run-20261023.json
```

| Competing Worklooms | Median group wall (range) | Observed group p95 | Successful records/s | Median conflicts | Median child CPU sum | Median largest single-process RSS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 87 ms (71–104) | 104 ms | 11.45 | 0 | 22 ms | 5,616 KiB |
| 4 | 77 ms (72–81) | 81 ms | 12.94 | 3 | 71 ms | 5,680 KiB |
| 8 | 88 ms (88–89) | 89 ms | 11.33 | 7 | 151 ms | 5,648 KiB |

All nine trials had exactly one successful record, preserved every loser's pending file, and passed repository verification. Results resemble the 100-file profile: four contenders were slightly faster in this sample, while eight used over twice the aggregate child CPU of four and did not improve throughput. Three trials make p95 the observed maximum; summed process RSS remains only an upper bound. This larger-corpus follow-up is still exploratory and does not establish a stable performance or memory limit.

### 1,000-file follow-up (2026-10-23)

Raw output: [`results/concurrent-same-thread-1000-3run-20261023.json`](results/concurrent-same-thread-1000-3run-20261023.json). The same Patchwork-only release-binary harness used 1,000 generated 4 KiB files and three fresh repositories per setting, with setup outside the timed record commands:

```sh
python3 product-os-patchwork/benchmarks/concurrent_same_thread_records.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 1000 --bytes-per-file 4096 --parallelism 1 4 8 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-same-thread-1000-3run-20261023.json
```

| Competing Worklooms | Median group wall (range) | Observed group p95 | Successful records/s | Median conflicts | Median child CPU sum | Median largest single-process RSS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 79.9 ms (75.5–96.0) | 96.0 ms | 12.51 | 0 | 31.6 ms | 5,952 KiB |
| 4 | 80.8 ms (77.5–137.8) | 137.8 ms | 12.37 | 3 | 115.6 ms | 6,016 KiB |
| 8 | 99.4 ms (93.3–117.0) | 117.0 ms | 10.06 | 7 | 264.5 ms | 6,016 KiB |

All nine trials had exactly one winner, preserved pending files for every losing writer, and passed `verify`. Throughput did not improve with contention at this corpus size, while median aggregate child CPU rose to 264.5 ms at eight writers; summed process peak RSS was 22.2/43.8 MiB at four/eight writers and is only an upper bound. Three runs make group p95 the observed maximum. This distinct-path sample does not measure simultaneous aggregate memory or stable tail behavior; the same-path follow-up below measures concurrent edits to one tracked file.

### 1,000-file same-path contention follow-up (2026-10-23)

Raw output: [`results/concurrent-same-thread-same-path-1000-3run-20261023.json`](results/concurrent-same-thread-same-path-1000-3run-20261023.json). This used the same release-binary harness with all competing Worklooms editing `src/generated/unit-00000.rs` to different values before the simultaneous record commands:

```sh
python3 product-os-patchwork/benchmarks/concurrent_same_thread_records.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 1000 --bytes-per-file 4096 --parallelism 1 4 8 \
  --edit-mode same-path --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-same-thread-same-path-1000-3run-20261023.json
```

| Competing Worklooms | Median group wall (range) | Observed group p95 | Successful records/s | Median conflicts | Median child CPU sum | Median largest single-process RSS | Median summed RSS upper bound |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 73.1 ms (67.4–75.5) | 75.5 ms | 13.68 | 0 | 30.2 ms | 5,952 KiB | 5.8 MiB |
| 4 | 73.5 ms (67.2–77.2) | 77.2 ms | 13.61 | 3 | 104.7 ms | 5,968 KiB | 22.0 MiB |
| 8 | 91.0 ms (83.8–107.3) | 107.3 ms | 10.98 | 7 | 291.1 ms | 6,048 KiB | 43.8 MiB |

All nine trials had one winner; every loser retained the same tracked path as pending, and all repositories and Worklooms passed `verify`. Eight-way throughput was lower than one/four while child CPU rose; summed RSS is still only an upper bound, not simultaneous group memory. Three runs make p95 the observed maximum. This is a correctness and latency diagnostic for same-path contention, not a stable performance target or aggregate-memory measurement.

### 100-file same-path contention repeat (2026-10-23)

Raw output: [`results/concurrent-same-thread-same-path-100-10run-20261023.json`](results/concurrent-same-thread-same-path-100-10run-20261023.json). The Patchwork-only release-binary harness used 100 generated 4 KiB files, with every Workloom editing the same tracked path before concurrent record. It ran ten fresh trials at each concurrency level:

```sh
python3 product-os-patchwork/benchmarks/concurrent_same_thread_records.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 100 --bytes-per-file 4096 --parallelism 1 4 8 \
  --edit-mode same-path --runs 10 \
  --json-out product-os-patchwork/benchmarks/results/concurrent-same-thread-same-path-100-10run-20261023.json
```

| Competing Worklooms | Median group wall (range) | Observed group p95 | Successful records/s | Median conflicts | Median child CPU sum | Median largest single-process RSS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 88.6 ms (66.0–96.0) | 96.0 ms | 11.29 | 0 | 23.5 ms | 5,248 KiB |
| 4 | 85.9 ms (69.3–178.2) | 178.2 ms | 11.64 | 3 | 68.1 ms | 5,232 KiB |
| 8 | 74.9 ms (62.0–86.2) | 86.2 ms | 13.36 | 7 | 119.2 ms | 5,256 KiB |

All 30 trials had one successful record; all losers retained the shared path as pending, and each repository and Workloom passed `verify`. Eight writers had higher throughput than one/four in this sample, unlike the 1,000-file same-path follow-up. The four-writer p95 is its observed maximum; ten trials do not establish a stable tail or a general concurrency target. Summed process RSS is an upper bound, not simultaneous group memory.

## Trial-loom lifecycle timing (2026-10-23)

Raw measurements: [`results/trial-lifecycle-100-3run-20261023.json`](results/trial-lifecycle-100-3run-20261023.json). Three fresh repositories each used 100 generated 4 KiB files; fixture setup, trial edits/records, and final verification were outside the timed operations. The release-binary command sequence timed was:

```sh
pw loom trial start --name profile --from-thread weft --path <temporary-workloom>
pw loom trial compare profile --json
pw loom trial promote profile --into-thread weft
```

| Operation | Median wall time | Range |
| --- | ---: | ---: |
| Trial start | 757 ms | 731–847 ms |
| Trial compare | 92 ms | 76–106 ms |
| Trial promote | 360 ms | 353–382 ms |

This is an unpaired single-host workflow diagnostic. A later process-resource pass adds child CPU and peak RSS for lifecycle, discard, and prune operations; neither report establishes performance targets or compares against Git.

### Trial-loom process-resource follow-up (2026-10-23)

Raw data: [`results/trial-loom-resources-100-3run-20261023.json`](results/trial-loom-resources-100-3run-20261023.json). The reusable Patchwork-only harness is [`trial_loom_resource_profile.py`](trial_loom_resource_profile.py). Three fresh repositories per operation used 100 generated 4 KiB files. Fixture setup, trial edits/records, and final verification were outside each timed command. The command was:

```sh
python3 product-os-patchwork/benchmarks/trial_loom_resource_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 100 --bytes-per-file 4096 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/trial-loom-resources-100-3run-20261023.json
```

| Operation | Median wall (range) | Median child CPU (range) | Median peak RSS (range) |
| --- | ---: | ---: | ---: |
| Trial start | 544 ms (327 ms–12.63 s) | 53 ms (49–141 ms) | 5,648 KiB (5,408–5,680) |
| Trial compare | 89 ms (49–632 ms) | 30 ms (26–101 ms) | 4,992 KiB (4,976–5,136) |
| Trial promote | 404 ms (399 ms–3.29 s) | 160 ms (151–545 ms) | 5,840 KiB (5,808–5,872) |
| Discard preview | 77 ms (47–675 ms) | 24 ms (19–53 ms) | 5,504 KiB (5,504–5,552) |
| Discard apply | 157 ms (148 ms–1.70 s) | 57 ms (45–153 ms) | 6,000 KiB (5,920–6,000) |
| Prune preview | 61 ms (58–87 ms) | 25 ms (22–32 ms) | 5,168 KiB (5,168–5,200) |
| Prune apply | 121 ms (107–142 ms) | 51 ms (45–57 ms) | 5,408 KiB (5,408) |

The large wall/CPU gaps in start, compare, promote, and discard show host or filesystem stalls in this short run set; they do not identify a specific cause. Three runs are exploratory, cache residency is uncontrolled, peak RSS is per command, and prune retention expiry was simulated by aging a disposable trial record. Use the separate untraced lifecycle timing profile for the less-instrumented wall-time sample; these measurements do not close the stable-tail or concurrency-memory gaps.

### Trial discard follow-up (2026-10-23)

Raw measurements: [`results/trial-discard-100-3run-20261023.json`](results/trial-discard-100-3run-20261023.json). Three fresh 100-file repositories timed a clean trial's fingerprinted discard preview and apply; trial creation and repository verification were outside the timed commands. The command sequence was:

```sh
pw loom trial discard profile --preview --json
pw loom trial discard profile --apply --expect <fingerprint> --json
```

Preview median was 79 ms (77–90 ms); apply median was 136 ms (130–149 ms). Every resulting repository passed `verify`. This is an unpaired single-host diagnostic with three trials and uncontrolled cache residency; it excludes child CPU/RSS. Trial prune is measured separately below with simulated retention expiry.

### Trial prune follow-up (2026-10-23)

Raw measurements: [`results/trial-prune-100-3run-20261023.json`](results/trial-prune-100-3run-20261023.json). Three fresh 100-file repositories created and discarded a clean trial outside the timed commands. To exercise an eligible prune without waiting 30 days, the disposable trial record's `updated_at` was set to `1`; the preview then had to report both `retention_elapsed` and `ready` as true. The timed commands were:

```sh
pw loom trial prune profile --preview --json
pw loom trial prune profile --apply --confirm-permanent --expect <fingerprint> --json
```

Preview median was 45 ms (45–62 ms); apply median was 113 ms (101–123 ms). Each prune passed `verify`. This simulated-retention profile is an unpaired single-host diagnostic with three trials, uncontrolled cache residency, and no child CPU/RSS measurements.

### Record-intent recovery timing (2026-10-23)

Raw measurements: [`results/recovery-record-intent-100-3run-20261023.json`](results/recovery-record-intent-100-3run-20261023.json). Three fresh 100-file repositories were crashed at the record `after-intent` boundary using the debug binary; the release binary then timed `recover`. Each recovery rolled back the incomplete record, preserved all 100 pending paths, and passed `verify`. Median recovery wall time was 40 ms (27–128 ms). The observed spread is large for three trials; this is one process-crash boundary, not device-fault or power-loss evidence.

### Recovery process-resource follow-up

Raw data: [`results/recovery-record-intent-resources-100-3run-20261023.json`](results/recovery-record-intent-resources-100-3run-20261023.json). Build the crash-injection executable with `cargo build --profile dev-debug --no-default-features --bin patchwork` from the crate directory. The reusable harness is [`recovery_resource_profile.py`](recovery_resource_profile.py). It repeats the same 100-file `after-intent` rollback with setup, crash injection, pending-path checks, and verification outside timed `recover`:

```sh
python3 product-os-patchwork/benchmarks/recovery_resource_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --debug-patchwork product-os-patchwork/target/dev-debug/patchwork \
  --files 100 --bytes-per-file 4096 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/recovery-record-intent-resources-100-3run-20261023.json
```

Median recovery was 21.5 ms (18.2–22.9 ms), 6.2 ms child CPU (4.9–8.4 ms), and 2,480 KiB peak RSS in each run. This is a separate, less noisy three-run sample from the earlier untraced timing; both are exploratory single-host results with uncontrolled cache residency and cover only the one crash boundary.

### Record-boundary recovery resource profile (2026-10-23)

Raw data: [`results/recovery-record-all-stages-100-3run-20261023.json`](results/recovery-record-all-stages-100-3run-20261023.json). The recovery harness profiles all eight durable record crash points. It used three fresh 100-file repositories per boundary and timed release-binary `recover`, with setup, crash injection, pending-state checks, and `verify` outside timing. The first two boundaries roll back and preserve pending paths; the later six complete the published record and clear pending state.

```sh
python3 product-os-patchwork/benchmarks/recovery_resource_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --debug-patchwork product-os-patchwork/target/dev-debug/patchwork \
  --files 100 --bytes-per-file 4096 \
  --crash-boundaries after-swatch after-intent after-revision after-seam \
  record-final-metadata-published-1 record-final-metadata-directory-sync \
  after-pending-change-clear after-cleanup --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/recovery-record-all-stages-100-3run-20261023.json
```

| Crash boundary | Recovery median wall (range) | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: |
| `after-swatch` | 9.0 ms (8.8–18.5 ms) | 3.8 ms | 2,400 KiB |
| `after-intent` | 15.5 ms (14.8–17.0 ms) | 4.3 ms | 2,480 KiB |
| `after-revision` | 30.2 ms (30.1–32.3 ms) | 4.7 ms | 2,992 KiB |
| `after-seam` | 28.9 ms (26.8–29.9 ms) | 5.3 ms | 2,976 KiB |
| `record-final-metadata-published-1` | 29.3 ms (25.8–33.8 ms) | 4.9 ms | 2,864 KiB |
| `record-final-metadata-directory-sync` | 31.1 ms (30.1–32.2 ms) | 5.1 ms | 2,864 KiB |
| `after-pending-change-clear` | 30.4 ms (27.0–30.9 ms) | 4.9 ms | 2,864 KiB |
| `after-cleanup` | 8.5 ms (8.3–10.7 ms) | 3.7 ms | 2,400 KiB |

All 24 recoveries passed the boundary-specific pending-state check and `verify`. These three-run, single-host results have uncontrolled cache residency and are not stable tail estimates or device/power-loss evidence.

## Bundle create, verify, and restore with 1,000 paths (2026-10-22)

Raw output: [`results/bundle-profile-16m-1000-20261022.json`](results/bundle-profile-16m-1000-20261022.json). Command:

```sh
python3 product-os-patchwork/benchmarks/swatch_bundle_streaming.py \
  --patchwork product-os-patchwork/target/release/patchwork \
  --large-files 1 --mib-per-file 16 --bundle-files 1000 \
  --bundle-file-bytes 32 --verify-worker-pairs 3 \
  --json-out product-os-patchwork/benchmarks/results/bundle-profile-16m-1000-20261022.json
```

One unpaired macOS arm64 sample bundled a 16 MiB high-entropy payload and 1,000 small paths in a sample-codebase repository. Bundle creation took 659 ms wall / 582 ms child CPU / 8,608 KiB peak RSS. Verification took 162 ms median with one worker and 99 ms with eight workers across three alternating pairs (1.67× median paired speedup); peak RSS was 5,520 KiB and 5,664 KiB respectively. Restore took 249 ms wall / 376 ms child CPU / 6,304 KiB peak RSS. The bundle contained 1,066 files and occupied 19,882,783 logical bytes. The harness fully verifies the bundle and fully compares the restored large payload; path-count probes are sampled after verification. This is single-run, uncontrolled-cache data, not a paired Git comparison or acceptance result.

### Three-run repeat

Raw outputs: [`repeat 1`](results/bundle-profile-16m-1000-repeat1-20261022.json), [`repeat 2`](results/bundle-profile-16m-1000-repeat2-20261022.json), and [`repeat 3`](results/bundle-profile-16m-1000-repeat3-20261022.json). The same command and fixture were run three times on macOS arm64, each with three alternating one/eight-worker verification pairs. Median create time was 1.03 s (0.69–7.82 s), restore was 237 ms (223–257 ms), and paired verification speedup was 1.70× (1.65–1.78×). Median create peak RSS was 8,512 KiB and median restore peak RSS was 6,256 KiB. The first repeat's create took 7.82 s at 0.71 s child CPU; without a durability trace this outlier cannot be attributed to a specific sync boundary. The bundle remained about 19.88 MB in all runs. Three trials show create-time variability but do not establish a stable p95 or provide a Git bundle comparison; cache state remains uncontrolled.

## Run

Build the release binary, then run the dependency-free comparison harness:

```sh
cargo build --offline --release --manifest-path product-os-patchwork/Cargo.toml
python3 product-os-patchwork/benchmarks/compare_with_git.py --json-out /tmp/patchwork-benchmark.json
```

The default workload runs three independent fresh-repository trials. Each creates 500 generated 4 KiB files, copies the sample Rust codebase into both repositories, records a baseline and eight revisions touching ten files each, creates eight isolated Worklooms from the newest revision, and measures status and history. Matched commands alternate Git/Patchwork execution order; use `--first-tool` to select the first order. The report keeps each trial's measurements and storage totals and summarizes medians and min/max spread across trials. The generated data is deterministic mixed text-like and high-entropy content. Use `--runs N`, `--content-profile text|binary|mixed`, `--revision-change-mode full-rewrite|sparse-edit`, `--swatch-shard-width 1|2`, and the numeric workload flags to explore other cases. `sparse-edit` changes a deterministic 64-byte span in binary files or one fixed-width line in text files per revision, while preserving full-file content identities.

The harness records wall time, child CPU, peak resident memory where `wait4` is available, output bytes, logical file bytes, and an allocated-block estimate. Per-operation summaries report median, nearest-rank p95, and min/max for timing and memory metrics; with fewer than 20 samples, nearest-rank p95 is the maximum, so use at least 10 paired trials for exploratory tail comparisons and larger sets for a stable tail estimate. Fresh repositories and alternating command order reduce order bias. Before each matched pair, the harness reads all regular files in both repositories with a 1 MiB buffer outside the measured interval to attempt a warm-cache baseline. The operating system may still evict pages, so cache residency remains uncontrolled. After timing, it runs `git gc --prune=now --quiet` before measuring Git storage; this maintenance step is outside timed operations so storage includes packed history while latency measures ordinary commands. Earlier benchmark reports that did not perform this maintenance have historical loose-object storage figures and are superseded for Git storage comparisons. It does not measure transfer or concurrent editing, or identify unique physical blocks shared by copy-on-write filesystems. Git history output is formatted as full revision ID, parent IDs, timestamp, and message; Patchwork uses its JSON summary contract. Status output shapes are not identical. Use `--loom-source-reuse on|off` to compare verified Workloom-file reuse with swatch reconstruction. Treat this as an exploratory baseline, not a product claim or an acceptance target.

To measure the opt-in selective per-swatch policy, set `PATCHWORK_EXPERIMENTAL_SWATCH_COMPRESSION=on` before invoking the harness. Raw writes are the default; the benchmark harness can also explicitly request full compression for comparisons. Compressed swatches need to be inflated and synced when materialized into Worklooms.

An experimental copy-on-write path for 16–64 KiB individual file swatches was rejected after measurement. On the 100-file, 32 KiB mixed workload with three revisions, three release runs measured initial include at 221.88 ms with ordinary writes and 860.02 ms with clone-based capture (3.88× slower); later include was 56.84 ms versus 90.29 ms (1.59× slower). A traced run confirmed the clone path handled 30 of 36 initial swatches, so the result was not a fallback-path artifact. Primary logical storage was effectively identical (7,193,213 versus 7,193,205 bytes), and allocated-block estimates were identical (7,327,744 bytes); these metrics do not expose APFS shared extents. Remove this path unless a future design demonstrates a repeatable end-to-end space benefit with acceptable latency. Reports: `/private/tmp/patchwork-page-sharing-32k-off.json`, `/private/tmp/patchwork-page-sharing-32k-on.json`, and `/private/tmp/patchwork-page-sharing-trace.json`.

To compare the current file-swatches with opt-in fragment storage in alternating pairs, build the release binary and run:

```sh
python3 product-os-patchwork/benchmarks/compare_fragment_storage.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 5 --bytes-per-file 1048576 --revisions 3 \
  --edited-files-per-revision 1 --worklooms 1 --runs 10 \
  --content-profile binary --revision-change-mode sparse-edit \
  --json-out /tmp/patchwork-fragment-storage.json
```

The fragment variant sets `PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE=1` for Patchwork child processes. The paired harness alternates storage variant order and tool order, but cache residency remains uncontrolled.

To inspect Patchwork's sync cost alongside the normal workload, add `--trace-durability`. The JSON then includes per-command `durability_sync_counts` and `durability_sync_elapsed_ns` grouped by sync kind. Tracing writes diagnostics to the measured child stderr, so use it to locate costs; use an untraced run for wall-time and CPU comparisons.

### Include-seeded status observation repeat comparison (2026-10-22)

Run `python3 product-os-patchwork/benchmarks/compare_status_observations.py --patchwork product-os-patchwork/target/release/pw` to compare repeated `pw status` calls with `pw status --fresh` on the same included repository. `--fresh` hashes tracked contents and refreshes observations; it is a useful forced-hash control, not a simulation of an older binary's include path. Ten alternating-order trials used 500 generated 4 KiB files, one initial include and record, and five calls of each status form per trial. Median five-call wall time was 70.7 ms with observations and 176.1 ms with forced hashing (105 ms saved, 60% lower status-loop time). Initial include itself measured 3.53 s median in this direct harness; because both status variants shared that include, the experiment does not measure the cache's include-time cost or prove an overall include-plus-status win. Per-call timings had first-call outliers, so compare the five-call trial totals. This result supports retaining the cache for repeated status calls on this workload, not a general speed claim. Raw output: `/private/tmp/patchwork-status-observation-ab-repeatable-20261022.json`.

To compare swatch collection-directory syncing against the optimized precreated-shard path, add `--sync-swatch-collection`. This experimental benchmark switch restores the conservative collection sync without changing repository format or content. Use alternating one-run profiles or a paired harness; the switch exists to measure the tradeoff, not as a recommended runtime setting.

To measure independent Workloom creation under concurrency, build the release binary and run:

```sh
python3 product-os-patchwork/benchmarks/concurrent_worklooms.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 500 --bytes-per-file 4096 --parallelism 1 2 4 8 \
  --materialization-workers 1 2 4 --runs 3 \
  --json-out /tmp/patchwork-concurrent-worklooms.json
```

Each trial prepares a fresh repository, starts all requested `loom create` processes together, then recovers the repository, verifies each created Workloom, and checks that every creation is registered. The report includes batch wall time, each create process's wall time, aggregate child CPU, the highest individual child RSS, and completed Worklooms per second. The experimental worker-cap setting changes `PATCHWORK_EXPERIMENTAL_LOOM_MATERIALIZATION_WORKERS` for the creation processes only; normal operation defaults to a maximum of two workers. Add `--trace-durability` to aggregate file/directory sync counts and times plus per-file source verification, clone, and copy counts and times. Tracing adds overhead and is diagnostic only. Run groups sequentially on the same host; cache state and process scheduling remain uncontrolled. CPU and memory are reported only when the host supports `wait4`.

### Concurrent Workloom creation after per-creation journaling

On 2026-10-18, three release trials used 500 generated 4 KiB files and parallelism levels 1, 2, 4, and 8. The harness verified each Workloom and all registered records after every trial. Raw measurements are in `/tmp/patchwork-concurrent-worklooms-500x4k-20261018.json` on the measurement host.

| Concurrent creates | Median batch wall time | Median throughput | Throughput vs one creator |
| ---: | ---: | ---: | ---: |
| 1 | 142 ms | 7.05 Worklooms/s | 1.00x |
| 2 | 207 ms | 9.64 Worklooms/s | 1.37x |
| 4 | 379 ms | 10.54 Worklooms/s | 1.50x |
| 8 | 742 ms | 10.78 Worklooms/s | 1.53x |

Independent creation now overlaps and correctness checks pass, but scaling plateaus after two concurrent creators. This is a creation-specific profile and does not measure the Phase 0 aggregate-throughput target for concurrent independent changes. This initial three-run harness version did not attribute CPU, memory, or filesystem-sync costs; follow-up worker-cap and tracing profiles below add those measurements. Cache state remains uncontrolled. Do not claim broad parallel scaling from this run.

### Workloom materialization worker-cap sweep

A follow-up two-trial sweep used the same 500-file, 4 KiB corpus and compared one versus two materialization workers across 1, 2, 4, and 8 simultaneous creators. It ran after adding a serial path for a one-worker configuration. Raw results are in `/tmp/patchwork-worker-cap-sweep-final-500x4k-20261018.json`.

| File workers per Workloom | Concurrent creators | Median batch time | Aggregate child CPU | Highest child RSS | Throughput |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1 | 184 ms | 93 ms | 3,864 KiB | 5.43/s |
| 1 | 2 | 250 ms | 205 ms | 3,912 KiB | 7.99/s |
| 1 | 4 | 375 ms | 474 ms | 3,960 KiB | 10.67/s |
| 1 | 8 | 724 ms | 1.292 s | 4,072 KiB | 11.04/s |
| 2 | 1 | 140 ms | 107 ms | 4,096 KiB | 7.13/s |
| 2 | 2 | 232 ms | 276 ms | 4,120 KiB | 8.63/s |
| 2 | 4 | 373 ms | 625 ms | 4,240 KiB | 10.73/s |
| 2 | 8 | 723 ms | 1.325 s | 4,312 KiB | 11.07/s |

Two workers give better single-creator latency (about 24% in this sweep) and a small gain with two creators, while throughput is nearly identical at four and eight creators. The one-worker setting uses roughly 2.5% less aggregate CPU and 240 KiB less peak RSS at eight creators. Keep the two-worker default for single-agent responsiveness; leave the one-worker cap available only as an experimental environment override for tighter resource budgets. The small multi-run sweep does not justify dynamic concurrency or a shared cross-process semaphore. Differences at higher concurrency are within the exploratory run's likely noise.

An opt-in traced pair of trials recorded 500 source-verification hashes and 500 filesystem clones per Workloom. At one creator, cumulative verification and clone durations were about 58 ms and 57 ms per Workloom; at eight creators, they rose to about 262 ms and 178 ms per Workloom. Summed duration can exceed batch wall time because file work overlaps across threads and processes. Peak child RSS rose from about 4,056 KiB to 4,304 KiB. This points to source hashing and per-file clone operations contending under simultaneous creation; it does not justify weakening content verification. Raw diagnostics are in `/tmp/patchwork-concurrent-worklooms-traced-v2-500x4k-20261018.json`; traced values are diagnostic, not latency comparisons.

To exercise adoption on a disposable copy of the sample Rust project, first build `pw`, then run:

```sh
python3 product-os-patchwork/scripts/smoke_git_adoption.py \
  --patchwork product-os-patchwork/target/release/pw
```

This creates a two-revision Git source, previews and imports it into native `.patchwork/`, verifies the native store, previews and finalizes adoption with the expected source-state ID, confirms the retained source history still resolves to the original tip, and runs `pw verify`, clean status, and offline `cargo check --release`. The temporary project and retained source directory are removed when the script exits.

To exercise Patchwork on a disposable copy of its own Rust package, run:

```sh
python3 product-os-patchwork/benchmarks/smoke_self_hosting.py \
  --patchwork product-os-patchwork/target/release/pw
```

This excludes the existing build directory, includes the package source and metadata into a fresh native store, creates a Workloom on a separate thread, and inserts sparse disjoint interior edits on both sides in each production Rust file. It uses two markers per side where enough function anchors exist and one distinct marker per side in smaller modules. The bounded Myers frontier auto-weaves the edits in the 581 kB `src/lib.rs` and `src/protected_threads.rs` without an all-lines LCS matrix. The script reports the median of five end-to-end preview timings and one weave-apply timing for this corpus, verifies every marker, clean Worklooms, and native integrity, runs `cargo fmt --check`, and executes the package's offline test suite in the woven copy. These timings are diagnostic single-run evidence, not a paired performance claim. All generated files and Cargo build output stay inside a temporary directory.

On 2026-10-20, one release smoke run measured a 290.014 ms median across five weave-preview CLI calls and 431.801 ms for weave apply. These are end-to-end process measurements on the copied 38-file package; they include repository reads and process startup, and preview cache state is not controlled. They confirm a baseline for this scenario only. No old-LCS paired run or high-difference timing has been measured, so this is not evidence of a speedup.

A later release smoke on the updated 39-file package measured a 71.486 ms median preview and 196.150 ms weave apply; both Rust files combined byte-for-byte as expected, and native integrity, clean Worklooms, formatting, and offline tests passed. The timings differ too much from the earlier run to treat the sequence as a performance comparison; host/cache conditions are uncontrolled. This run also exercises the shared large-file swatch writer for generated weave output.

For an alternating end-to-end comparison of Patchwork `weave` and Git `merge` on the package's large Rust source, run:

```sh
cargo build --offline --release --all-features --manifest-path product-os-patchwork/Cargo.toml
python3 product-os-patchwork/benchmarks/compare_weave.py \
  --patchwork product-os-patchwork/target/release/pw \
  --runs 10 \
  --json-out /tmp/patchwork-weave-compare-10run.json
```

Each fresh pair has the same baseline file and four independent interior edits across two histories. The harness alternates which history-combination command runs first, reports child CPU, peak RSS, wall time, and paired ratios, and requires byte-identical results, clean repositories, and successful Patchwork integrity verification. Use `--files 2` to repeat the same large source under a second sibling filename and measure a multi-file weave, where Patchwork can publish output swatches in one pack. This comparison includes process startup and each tool's publication work; it is not an isolated diff-algorithm benchmark. Add `--trace-durability` for a single diagnostic run that records Patchwork sync counts and cumulative durations; traced wall times are not comparable to untraced runs.

### Ten alternating weave comparisons (2026-10-20)

Ten fresh pairs used the 589,625-byte `src/lib.rs` and four independent interior edits on each history. All ten outputs matched byte-for-byte at 589,795 bytes; both repositories remained clean and Patchwork integrity verification passed. Raw data: `/tmp/patchwork-weave-compare-10run-20261020.json`.

| Operation | Median wall time | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: |
| Git merge | 71.43 ms | 45.85 ms | 12,784 KiB |
| Patchwork weave | 104.67 ms | 43.00 ms | 12,264 KiB |

The paired median Patchwork/Git ratios were 1.457× wall time, 0.938× child CPU, and 0.959× peak RSS. Wall time ranged from 1.273× to 1.561×; these timings include process startup, verification, and each tool's durable publication path. Patchwork's slower wall time therefore remains a real end-to-end cost in this scenario despite lower measured CPU and memory. A separate traced run attributes substantial time to required file and directory syncs; dropping durability barriers is not justified by this profile. Cache state remains uncontrolled, and the corpus covers one large text file with sparse independent edits, not other difference patterns.

### Native weave preview/apply resource profile (2026-10-23)

Raw output: [`results/weave-resource-100x4k-3run-20261023.json`](results/weave-resource-100x4k-3run-20261023.json). The reproducible [`weave_resource_profile.py`](weave_resource_profile.py) created a baseline and two child threads over 100 4 KiB files. Each branch changed 50 disjoint paths; timed preview and apply wove the right thread into the left. Setup stayed outside timing. The profile checked that every expected edit remained in the resulting Workloom and ran `verify` after each apply.

```sh
python3 product-os-patchwork/benchmarks/weave_resource_profile.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 100 --bytes-per-file 4096 --runs 3 \
  --json-out product-os-patchwork/benchmarks/results/weave-resource-100x4k-3run-20261023.json
```

| Operation | Median wall (range) | Nearest-rank p95 wall | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Preview | 84.63 ms (84.10–85.24 ms) | 85.24 ms | 41.74 ms | 5,024 KiB |
| Apply | 537.93 ms (527.13–611.16 ms) | 611.16 ms | 102.54 ms | 5,488 KiB |

This adds Patchwork-only CPU and per-command RSS to the existing weave timings. With three runs the reported p95 is the observed maximum; cache residency is uncontrolled, and the disjoint synthetic edits do not represent conflicts, larger corpora, or other weave shapes. No Git comparison was run.

### Multi-file swatch batching refresh (2026-10-20)

The harness now supports multiple equivalent source files. On the current 598,238-byte `src/lib.rs`, a ten-pair two-file run produced identical outputs of 1,196,856 bytes, kept both repositories clean, and passed Patchwork verification. Raw report: `/tmp/patchwork-weave-batched-two-files-20261020.json`.

| Operation | Median wall time | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: |
| Git merge, two files | 93.58 ms | 63.46 ms | 14,496 KiB |
| Patchwork weave, two files | 139.61 ms | 64.20 ms | 12,512 KiB |

The paired median ratios were 1.519× wall time, 1.002× child CPU, and 0.860× peak RSS. A preceding ten-pair run using the same two-file scenario measured 1.729× wall time and 1.382× CPU, with 0.881× RSS; separate sequential runs and changing source bytes mean the difference cannot be attributed to swatch batching alone. The current profile still exceeds the local wall-time target, while CPU is near parity and peak RSS is lower. Weave now stages eligible output swatches in one unpublished batch, publishes only after conflict choices validate, and drops staged files when conflicts remain unresolved. Tests verify multiple output files share one packed swatch, conflict cleanup leaves no temporary swatches, and both histories' contents remain intact.

For large swatch-bundle payloads, use the focused streaming harness:

```sh
cargo build --offline --release --manifest-path product-os-patchwork/Cargo.toml
python3 product-os-patchwork/benchmarks/swatch_bundle_streaming.py \
  --patchwork product-os-patchwork/target/release/patchwork \
  --large-files 4 --mib-per-file 32 \
  --json-out /tmp/patchwork-swatch-bundle-streaming.json
```

It creates a disposable copy of the sample Rust project, adds high-entropy files after its baseline record, and separately measures `swatch bundle create`, `swatch bundle verify`, and `swatch bundle restore`. It reports wall time, child CPU, peak RSS, payload throughput, and swatch-bundle logical size, then verifies the restored repository and compares all payload bytes. The file-count manifest remains in memory, so this harness varies payload size and file count should be increased separately when measuring manifest scaling.

### Large swatch-bundle streaming runs (2026-10-20)

Three sequential release runs on macOS 26.6.2 arm64 used four 32 MiB high-entropy files (128 MiB payload total) in the sample Rust project. The swatch bundle was 137,069,836 logical bytes with 73 files in all three runs. Median measurements were:

| Operation | Wall time | Child CPU | Peak RSS | Payload throughput |
| --- | ---: | ---: | ---: | ---: |
| Swatch bundle create | 1.272 s | 0.965 s | 5,616 KiB | 100.62 MiB/s |
| Swatch bundle verify | 0.338 s | 0.313 s | 4,704 KiB | 379.12 MiB/s |
| Swatch bundle restore | 0.382 s | 0.328 s | 5,216 KiB | 335.37 MiB/s |

Each run verified the restored repository and compared each payload byte-for-byte. Peak RSS came from each child process's `wait4` resource record; the throughput denominator is the 128 MiB payload, while each operation also processes the small sample project and Patchwork metadata. These are exploratory local results from sequential runs with uncontrolled filesystem cache state, not a cross-platform guarantee or resource budget. The bundle still stores a directory copy and a manifest entry per file. Raw reports are `/tmp/patchwork-swatch-bundle-current-run{1,2,3}-20261020.json`. The renamed `swatch_bundle_streaming.py` harness invokes only the native `swatch bundle` command family.

## Current exploratory run

### Ten-pair small-file refresh (historical Git storage measurement)

On 2026-10-19, ten alternating-order release trials used 100 deterministic mixed 4 KiB files, the sample Rust fixture, four revisions, ten edited files per revision, and two Worklooms. This version did not pack Git history before measuring storage, so use its command timings only; its Git storage values are superseded below. Raw measurements are in `/private/tmp/patchwork-refresh-10run-20261019.json`; cache residency remains uncontrolled.

| Operation | Patchwork median | Git median | Wall-time ratio | Patchwork / Git median child CPU | Patchwork / Git median peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial include / add | 244 ms | 141 ms | 1.73× | 66.9 / 101.0 ms | 4,032 / 5,472 KiB |
| Initial record | 81 ms | 55 ms | 1.48× | 15.2 / 35.2 ms | 3,504 / 5,488 KiB |
| Later include / add | 65 ms | 42 ms | 1.54× | 12.5 / 28.3 ms | 3,056 / 5,312 KiB |
| Later record | 89 ms | 56 ms | 1.58× | 21.4 / 32.0 ms | 3,456 / 5,824 KiB |
| Workloom / workspace creation | 107 ms | 118 ms | 0.91× | 37.8 / 66.4 ms | 3,424 / 5,552 KiB |
| Status | 29 ms | 41 ms | 0.71× | 14.2 / 25.8 ms | 3,184 / 5,448 KiB |
| Bounded history | 10 ms | 38 ms | 0.27× | 5.6 / 24.2 ms | 2,384 / 4,928 KiB |

Patchwork uses less median child CPU and peak RSS in these operations, while initial/later includes and records remain slower by wall time. Do not use this run's Git storage values: Git history was left as loose compressed objects. Trial maxima were highly variable (including isolated record and Workloom-creation outliers), so the medians are exploratory rather than a product claim.

### Corrected ten-pair small-file comparison with packed Git history

The same 100-file mixed workload was rerun on 2026-10-19 with the corrected storage protocol: after all timed commands, `git gc --prune=now --quiet` packed Git history before storage measurement. This maintenance step is not included in operation timing. Raw data is `/private/tmp/patchwork-refresh-packedgit-10run-20261019.json`.

| Operation | Wall-time ratio, Patchwork / Git | Child CPU ratio | Peak RSS ratio |
| --- | ---: | ---: | ---: |
| Initial include / add | 2.16× | 0.64× | 0.75× |
| Initial record | 1.54× | 0.44× | 0.64× |
| Later include / add | 1.95× | 0.43× | 0.58× |
| Later record | 1.87× | 0.64× | 0.60× |
| Workloom / workspace creation | 1.30× | 0.66× | 0.62× |
| Status | 0.71× | 0.54× | 0.58× |
| Bounded history | 0.27× | 0.23× | 0.48× |

Primary logical bytes were 1,076,964 B for Patchwork and 652,108 B for packed Git (65.2% more). Two additional Worklooms were nearly equal at 842,902 B and 841,572 B. Aggregate logical bytes were 1,919,866 B versus 1,493,680 B (28.5% more). Aggregate allocated-block estimates were 2,129,920 B versus 1,703,936 B (25% more); this still does not reveal unique APFS clone extents. Cache state is uncontrolled, but the 10-pair run and packed-storage correction make this a stronger space baseline. Latency budgets remain unmet for include and record.

### Follow-up small-file refresh

A second 10-run alternating-order release comparison on 2026-10-19 repeated the 100-file mixed 4 KiB workload with four revisions, ten edited paths per revision, two Worklooms, and the sample Rust fixture. Git history was packed before measuring storage. Raw results are at `/private/tmp/patchwork-small-refresh-10-20261019.json`; cache residency remains uncontrolled.

| Operation | Wall ratio, Patchwork / Git | Child CPU ratio | Peak RSS ratio |
| --- | ---: | ---: | ---: |
| Initial include / add | 1.95× | 0.55× | 0.75× |
| Initial record | 1.68× | 0.60× | 0.91× |
| Later include / add | 1.64× | 0.44× | 0.56× |
| Later record | 1.89× | 0.86× | 0.83× |
| Workloom / workspace creation | 0.99× | 0.56× | 0.63× |
| Status | 0.76× | 0.57× | 0.59× |
| Bounded history | 0.24× | 0.22× | 0.48× |

Primary/control logical storage was 1,138,754 B for Patchwork and 652,114 B for packed Git (74.6% more); two additional Worklooms measured 843,076 B and 841,572 B. Aggregate logical storage was 1,981,830 B versus 1,493,686 B (32.7% more). Allocated-block estimates were 1,277,952 B versus 811,008 B for primary/control and 917,504 B versus 892,928 B for additional Worklooms. These are file-system allocation estimates, not unique physical extent measurements. Against the earlier corrected run, the storage gap widened; corpus details are intended to match, but these are separate run sets with uncontrolled cache state. Keep space and include/record latency budgets open. This profile supports preserving the current Workloom creation path while investigating a small-swatch representation that reduces primary storage without repeating the rejected low pack-threshold materialization cost.

### Current release refresh (2026-10-20)

Ten alternating-order runs measured the current all-features release binary on the same 100 mixed 4 KiB files, six-file Rust fixture, four revisions, ten edited files per revision, and two Worklooms. Git history was packed before storage measurement. Raw report: `/tmp/patchwork-efficiency-followup-20261020.json`; cache residency remains uncontrolled.

| Operation | Patchwork median | Git median | Wall ratio | Child CPU ratio | Peak RSS ratio |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial include / add | 120 ms | 90 ms | 1.33× | 0.50× | 0.83× |
| Initial record | 69 ms | 42 ms | 1.63× | 0.58× | 0.92× |
| Later include / add | 55 ms | 30 ms | 1.84× | 0.42× | 0.61× |
| Later record | 81 ms | 41 ms | 1.99× | 0.86× | 0.85× |
| Workloom / workspace creation | 89 ms | 71 ms | 1.26× | 0.65× | 0.64× |
| Status | 17 ms | 25 ms | 0.68× | 0.52× | 0.59× |
| Bounded history | 6 ms | 24 ms | 0.27× | 0.23× | 0.50× |

Primary logical storage was 1,138,708 B for Patchwork versus 652,095 B for packed Git (74.6% higher); aggregate storage was 1,981,720 B versus 1,493,611 B (32.7% higher). Additional Workloom logical storage was close: 843,012 B versus 841,516 B. Primary allocated-block estimates were 1,277,952 B versus 811,008 B (57.6% higher), while additional Worklooms were 917,504 B versus 892,928 B. The sample shows clear local-history and status wins in CPU and memory, but include/record latency and primary storage remain outside target. This confirms the earlier profile rather than showing a fresh optimization. The timing pattern—substantially lower child CPU but higher write-operation wall time—keeps durable publication and file synchronization as the leading record/include investigation; any change must retain the existing crash-recovery guarantees.

### Record durability trace refresh (2026-10-20)

A three-run traced comparison used 100 mixed 4 KiB files, two later revisions, four edited files per revision, one Workloom, and the default one-character swatch layout. Each recorded revision used a median 82.35 ms wall time and 21.01 ms child CPU for Patchwork, versus 40.90 ms and 24.41 ms for Git. Tracing adds overhead and these medians are diagnostic, not a timing comparison against the untraced release refresh. Raw report: `/tmp/patchwork-record-trace-current-20261020.json`.

Across the six Patchwork revision-record samples, each trace reported four atomic-file syncs and two packed-swatch file syncs. It also reported one seam-directory sync, one thread-directory sync, two Patchwork-root syncs, and one or two single-swatch shard syncs. The distinct barriers publish the record recovery intent before the thread pointer, then publish the seam event and final Workloom state. The observed durability work therefore does not identify a sync that can be removed without changing the recovery protocol. Reducing these calls safely needs a storage or publication-protocol redesign rather than loosening an existing barrier; the record-latency target remains open.

### Scoped record finalization experiment (2026-10-20)

After the thread pointer is durably published, `record` now finalizes its own pending record directly while retaining the thread lock. It uses the same idempotent finalizer as startup recovery, preserving seam publication, check-result binding, Workloom state update, and pending-journal removal order. This avoids a second general recovery sweep after publication, which could otherwise inspect or recover unrelated journals created by concurrent operations. All existing crash points remain in the shared finalizer; no durability barrier was removed or reordered.

Two ten-run release comparisons used 100 mixed 4 KiB files, four revisions, ten edited files per revision, no extra Worklooms, and counterbalanced initial tool order. The baseline's Patchwork later-record medians were 56.5 and 63.6 ms across the two batches; the candidate medians were 102.8 and 62.3 ms. Git's controls shifted from 53.7/56.4 ms to 144.7/77.3 ms across the corresponding batches, showing substantial host-load variation. The reversed-order pair puts the candidate and baseline within 2.0% wall time, while candidate CPU and RSS varied (16.1 ms / 4,896 KiB versus 12.1 ms / 5,096 KiB). These measurements do not establish a latency or CPU win. The structural change remains because it confines post-publication recovery to the record transaction under its existing lock; do not cite it as an efficiency improvement. The full all-features suite passes with 100 unit and 205 integration/recovery tests, and strict Clippy and formatting pass. Release sample validation is tracked in the Patchwork plan. Raw reports: `/private/tmp/patchwork-record-finalize-sweep-baseline-10run-20261020.json`, `/private/tmp/patchwork-record-finalize-sweep-candidate-10run-20261020.json`, `/private/tmp/patchwork-record-finalize-sweep-baseline-reverse-10run-20261020.json`, and `/private/tmp/patchwork-record-finalize-sweep-candidate-reverse-10run-20261020.json`.

### Sparse-edit history storage comparison

Three fresh-repository runs used one 1 MiB high-entropy binary file, four revisions, and no Worklooms. In `full-rewrite` mode each revision replaces the whole generated payload; in `sparse-edit` mode each revision changes one deterministic 64-byte span. Git history was packed with `git gc --prune=now --quiet` before measuring storage. Raw data is `/private/tmp/patchwork-large-binary-{rewrite,sparse}-packedgit.json`.

| History mode | Patchwork primary logical bytes | Packed Git logical bytes | Patchwork / Git |
| --- | ---: | ---: | ---: |
| Full rewrite | 6,468,577 B | 6,342,948 B | 1.02× |
| Four sparse edits | 6,468,577 B | 2,147,941 B | 3.01× |

The sparse-edit result demonstrates that whole-file compression alone does not capture repeated unchanged regions across revisions; Git's packed history does. This is the first workload where the measured storage gap points to cross-revision chunk reuse as a concrete Patchwork feature. Later-record medians were 73 ms for Patchwork and 56 ms for Git on sparse edits (three runs). The result motivates a versioned chunked-file swatch prototype while preserving the canonical full-file ID and reconstruction verification. It is an exploratory profile, not a general 3× claim.

### Opt-in fragment-storage prototype

On 2026-10-19, ten alternating pairs compared current swatches with content-defined fragments. Each fresh repository had five 1 MiB high-entropy files, three revisions with one sparse 64-byte edit per revision, and one Workloom. Git history was packed before measuring storage. Raw data: `/private/tmp/patchwork-fragment-paired-10run.json`.

The writer samples 32 KiB from evenly spaced locations in each large file. If that sample compresses well, it keeps the file whole; otherwise it uses content-defined fragments. This avoids fragment metadata and most chunk-processing cost for files that already compress strongly. The table reports the paired medians for each content profile; the harness ran ten pairs per profile, with five files, three sparse revisions, and one Workloom.

| Content profile | Primary bytes: fragment / current | Fragment / packed Git | Initial include CPU | Later record wall | Workloom wall |
| --- | ---: | ---: | ---: | ---: | ---: |
| Text | 1.000× | 1.005× | 1.10× | 1.05× | 1.10× |
| Mixed | 0.718× (28.2% lower) | 1.021× | 1.27× | 1.15× | 1.01× |
| High-entropy binary | 0.783× (21.7% lower) | 1.024× | 1.65× | 1.29× | 1.09× |

Allocated-block estimates followed the logical-byte ratios closely: 1.000× for text, 0.723× for mixed, and 0.785× for binary versus current Patchwork. The representation saves space when a sparse-edited file does not compress well, but costs CPU and some latency. Keep it opt-in; these results do not justify making it the default. The sample-codebase workflow, fragmented-file reconstruction, Workloom materialization, pruning reachability, pack-map rebuild, and interrupted include recovery passed. Larger repositories, many concurrent writers, repeated recovery stress, and other platforms still need measurement. On 2026-10-19, the repeatable full sample workflow passed with `python3 benchmarks/smoke_sample_codebase.py --patchwork target/release/pw --fragment-storage`. Fragment mode adds a deterministic 1 MiB incompressible asset and verifies that the native swatch map contains a `file-fragment-list-v1` entry; the report found one in both the source and restored swatch maps. All 25 blocking check runs, thread weave, Workloom sync/undo, trial loom promotion, log retention, swatch-bundle restore, and offline tests in the restored project succeeded. The same workflow passed in default whole-file mode while the parent shell deliberately exported `PATCHWORK_EXPERIMENTAL_FRAGMENT_STORAGE=1`; the harness cleared that inherited setting and reported `fragment_storage: false` and zero fragmented entries. These are end-to-end functional checks, not a performance or broad corpus result.

`concurrent_fragmented_includes_preserve_all_file_swatches` starts four independent Patchwork processes to include related 1 MiB high-entropy files into one repository with fragment storage enabled. It confirms all pending paths survive, each file uses a fragment list, the recorded state verifies, and shared fragments can be published concurrently. This is a correctness check; it does not measure concurrent throughput or same-file contention.

`concurrent_fragmented_include_crash_preserves_sibling_changes` starts four large fragmented includes together and injects a process stop during one writer's fragment publication. It confirms the other three paths remain pending, recovery permits retrying the interrupted path, and the final recorded repository verifies. The test passed six consecutive runs. This covers one concurrent crash point, not machine power loss or every multi-writer publication interleaving.

A larger high-entropy profile used five 8 MiB files, three sparse revisions, and one Workloom in five alternating pairs. The gear-hash chunker reduced primary logical bytes by 22.7% versus current Patchwork and reached 0.5% above packed Git; allocated-block estimates showed the same reduction. Median fragment/current ratios were 1.65× wall and 2.05× child CPU for initial include, 1.19× wall and 1.61× CPU for revision include, 1.71× wall and 1.93× CPU for revision record, and 1.47× wall and 1.78× CPU for Workloom creation. Peak RSS was lower for include (0.67× initially and 0.62× for revisions) and about 1.20× for Workloom creation. The larger corpus confirms storage scaling and lower include memory, but exposes a substantial CPU cost. It remains opt-in. Raw paired reports: `/private/tmp/patchwork-fragment-binary-8m-5pair-20261019.json` for the previous rolling-window chunker and `/private/tmp/patchwork-fragment-binary-8m-5pair-gearchunk-20261019.json` for the gear-hash chunker.

The large-file include path samples the source, then feeds content-defined fragments through a bounded buffer directly into the unpublished swatch pack. This avoids allocating the complete file or writing a second full copy to a temporary spool. The streaming writer now appends contiguous input spans at detected boundaries instead of pushing every byte individually; a regression check confirms that streaming and slice writers still produce identical fragment IDs. Three alternating pairs on one 64 MiB high-entropy file, two sparse revisions, and one Workloom measured initial-include peak RSS at 6.9 MiB median for fragments versus 132.8 MiB for whole-file storage (0.052×); revision-include RSS was 5.1 MiB versus 132.8 MiB (0.038×). Primary logical storage was 0.502× current Patchwork after the sparse edits. The original direct writer measured paired initial-include wall/CPU ratios of 1.64×/2.47× and revision-include ratios of 1.46×/2.02×. Three new pairs with span appends measured 1.62×/1.99× and 1.28×/1.87× respectively; the initial-include CPU ratio fell about 19% and revision-include CPU ratio about 8%, while the storage ratio was unchanged. These runs used the same corpus and procedure on different days with uncontrolled cache state, so treat the improvement as directional. Fragmentation still costs CPU and some latency. Keep it opt-in and treat it as a memory/space tradeoff for large high-entropy files, not as an overall efficiency win. Raw reports: `/private/tmp/patchwork-streaming-fragment-64m-3pair.json` (spooled prototype), `/private/tmp/patchwork-streaming-direct-fragment-64m-3pair.json` (original direct writer), and `/tmp/patchwork-fragment-batched-span-64m-3-20261020.json` (span appends).

A one-pass fragment-hashing candidate updated each fragment's SHA-256 state while appending the same input spans used by the boundary scanner, avoiding a second read of the assembled fragment buffer. It preserved exact fragment IDs in focused tests, but did not produce a measured efficiency win. Three interleaved single-run 64 MiB high-entropy profiles per binary (one file, two sparse revisions, one Workloom) measured initial-include CPU medians of 388.6 ms before and 385.6 ms for the candidate (-0.8%), revision-include CPU of 340.0 versus 346.1 ms (+1.8%), and later-record CPU of 601.0 versus 608.4 ms (+1.2%). Candidate wall time improved 6.0% for initial include but changed by only -1.0% on revision include, while later record was 2.7% slower; peak RSS was effectively unchanged. Given the small sample and mixed results, the added hashing path was removed. The previous implementation remains the reference. Raw interleaved reports: `/private/tmp/patchwork-fragment-hash-pair-{1..6}-20261020.json`.

### Fragmented Workloom reconstruction A/B (2026-10-20)

To isolate a Workloom materialization optimization, a temporary baseline build restored the prior per-file fragment reader while retaining all other current code. The candidate streamed verified fragments into the Workloom destination, reused open pack handles across files, and reused the existing swatch map. Ten alternating pairs each used five 8 MiB high-entropy files, three revisions, two Worklooms, sparse edits, and one fresh repository; tool order alternated between Git-first and Patchwork-first. The binaries ran sequentially on the same host, so this remains an exploratory comparison rather than a controlled CPU-isolated benchmark.

| Workloom creation metric | Prior reader median (range) | Candidate median (range) | Candidate / prior paired median ratio |
| --- | ---: | ---: | ---: |
| Wall time | 134.1 ms (111.6–374.2) | 156.6 ms (112.4–504.6) | 1.083× |
| Child CPU | 118.4 ms (108.6–147.8) | 120.7 ms (108.3–134.7) | 1.016× |
| Peak RSS | 3,532 KiB (3,432–3,568) | 3,544 KiB (3,448–3,608) | 1.011× |

Per-pair wall ratios varied widely (0.46×–3.72×), and Git control timings also varied, so the apparent median difference is not a stable regression or improvement. The candidate did not show a repeatable resource gain and was removed to avoid retaining complexity without evidence. The simpler reader still verifies each fragment and the reconstructed whole-file identity. Raw reports: `/private/tmp/patchwork-fragment-reader-10pair-{1..10}-{before,after}.json`; summary: `/private/tmp/patchwork-fragment-reader-10pair-summary.json`.

### Parallel fragment inclusion

Run the concurrent include profile with:

```sh
python3 product-os-patchwork/benchmarks/compare_parallel_fragments.py \
  --patchwork product-os-patchwork/target/release/pw \
  --runs 5 --parallelism 1,2,4,8 --files 8 --bytes-per-file 1048576 \
  --json-out /tmp/patchwork-parallel-fragments.json
```

Five paired trials used eight 1 MiB high-entropy files derived from the same content, each with a different 64-byte edit. Each path was included exactly once, using batches of 1, 2, 4, or 8 processes; the resulting repository was recorded and verified. Fragment swatches reduced primary logical storage by 80.9% at every concurrency level. Paired median wall-time and child-CPU ratios (fragment/current) were:

| Concurrent includes | Wall-time ratio | Child-CPU ratio | Wall-ratio p95 |
| ---: | ---: | ---: | ---: |
| 1 | 0.95× | 1.07× | 0.98× |
| 2 | 0.96× | 1.23× | 1.24× |
| 4 | 1.06× | 1.42× | 1.31× |
| 8 | 1.09× | 1.19× | 1.28× |

Peak RSS for the largest individual child was about 6,000 KiB with fragments versus 6,600 KiB currently; this is not the simultaneous memory total of the process group. Wall time stayed near parity with no consistent improvement, while CPU rose. The result demonstrates cross-file space reuse under concurrent publication, not a parallel throughput win; it is narrowly scoped to highly related files on one host. Raw paired measurements: `/private/tmp/patchwork-parallel-fragments-8x1m-5pair-final-20261019.json`.

### Ten-trial independent-writer comparison after the repository access gate

On 2026-10-18, the release binary was compared against Git across ten alternating-order runs with 100 mixed 4 KiB files, a four-file Rust fixture, and independent 4 KiB writes at 1, 2, 4, and 8 concurrent Worklooms/working directories. Before each measured group, the harness read the repository and working-directory files to attempt a warm-cache baseline; cache residency remains uncontrolled. Raw data is `/tmp/patchwork-parallel-records-after-stitch-10run.json`.

| Writers | Patchwork group wall median | Git group wall median | Patchwork throughput vs one writer | Patchwork p95 per-writer wall | Patchwork peak RSS per child | Aggregate child CPU, Patchwork / Git |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 0.200 s | 0.138 s | 1.00× | 0.313 s | 3,152 KiB | 0.058 / 0.063 s |
| 2 | 0.126 s | 0.045 s | 3.17× | 0.256 s | 3,152 KiB | 0.037 / 0.048 s |
| 4 | 0.189 s | 0.054 s | 4.24× | 0.221 s | 3,184 KiB | 0.089 / 0.105 s |
| 8 | 0.328 s | 0.079 s | 4.87× | 0.344 s | 3,200 KiB | 0.267 / 0.260 s |

At eight writers, the measured throughput exceeded the 4× target and p95 per-writer latency was about 1.10× the single-writer p95, within the 2× limit. All eight independent changes remain covered by the integration test. However, Patchwork group wall time was about 4.1× Git's at eight writers, so the absolute concurrency experience remains slower; the result demonstrates scaling over Patchwork's own baseline, not parity with Git. Peak per-child memory was lower, and aggregate child CPU was similar in this profile. These results cover small independent payloads and do not measure same-thread contention, unique allocated extents, or larger file data. Re-run on the larger Phase 0 corpus and supported platforms before freezing the parallelism budget.

### Record final-metadata sync batching

A 10-trial paired release comparison on 2026-10-18 used the same 100 mixed 4 KiB files and four-file Rust fixture, with ten changed paths per record. The pre-change binary was saved before the implementation and compared with the current binary in alternating order on the same host. Each disposable repository was read before timing to attempt a warm-cache baseline; cache residency remains uncontrolled. Raw data is `/tmp/patchwork-record-metadata-batch-10run.json`.

| Measurement | Before batching | Batched final metadata | Observation |
| --- | ---: | ---: | --- |
| Record wall-time median | 80.0 ms | 76.9 ms | 3.9% lower median; a modest exploratory improvement. |
| Record wall-time p95 | 90.05 ms | 86.09 ms | Lower in this trial set; ten trials are not a broad performance guarantee. |
| Child CPU median | 15.425 ms | 14.982 ms | About 2.9% lower. |
| Peak RSS median | 3,120 KiB | 3,184 KiB | 64 KiB higher. |
| Durability sync calls in traced record | 15 | 14 | The final same-directory metadata writes share one directory sync. |

The implementation stages and syncs both metadata files, publishes them, then syncs their shared directory once. The existing durable record journal remains the recovery source if a process stops between publications. Crash-recovery tests cover each new publication boundary, and the full offline Rust suite plus the sample-codebase smoke passed after the change. The measured gain is small and the RSS increase is also small; filesystem power-loss behavior and results on other platforms remain unverified. Patchwork record latency remains materially slower than Git in the broader workload and this change does not close that gap.

### Combined Workloom state format

The prototype replaces separate `loom-revision` and `pending-changes.json` metadata with one versioned `loom-state.json` per repository root and Workloom overlay. It gives the active revision and pending paths a single atomic publication point and removes one metadata-file sync from record finalization. Repository format v8 migrates v7 layouts under the repository gate: it publishes the combined state, upgrades the format marker, then removes the legacy files. Recovery tests interrupt each migration boundary; a divergent partial migration, missing v8 state file, or unsupported state schema fails closed.

Ten untraced release runs on 100 generated 4 KiB mixed files, the sample Rust fixture, four revisions, ten edited paths per revision, and two Worklooms measured the current format's later-record median at 78.20 ms wall time, 16.68 ms child CPU, and 3,424 KiB peak RSS. Git measured 46.25 ms, 27.25 ms, and 5,792 KiB on this run set. A separate earlier 10-run batch profile reported 76.93 ms, 15.02 ms, and 3,192 KiB for the pre-format implementation; because the earlier binary was not retained for a same-run comparison, the small wall-time difference and CPU/RSS increase are not a controlled regression claim. The current untraced numbers do not demonstrate an end-to-end performance win. A three-run diagnostic trace counted 2 swatch-file, 7 directory, and 4 atomic-file syncs per later record (13 total), one fewer atomic-file sync than the preceding 14-sync trace. Traced timings are diagnostic only. The format is retained for its atomic state consistency and reduced metadata count; it must not be presented as a speed or disk-space win without a controlled before/after profile. Raw reports: `/tmp/patchwork-loom-state-format-10run.json` and `/tmp/patchwork-loom-state-trace-3run.json`.

### Record durability sync trace

The comparison harness now accepts `--trace-durability` and stores per-command sync counts and cumulative sync nanoseconds by kind. Tracing changes stderr volume and adds diagnostic overhead, so these runs locate costs and are not timing comparisons. A 10-run traced diagnostic on the small-file workload (100 generated 4 KiB files, four revisions, ten edited paths, two Worklooms) observed 10 initial records and 40 later records. Each record issued 2 swatch-file syncs, 7 directory syncs, and 5 atomic-file syncs. For later records, median cumulative sync time was 11.01 ms for swatch files, 27.52 ms for directories, and 15.88 ms for atomic metadata; these sync durations can overlap and must not be added as wall time. Traced median record wall time was 88.32 ms, which is diagnostic only. Raw measurements: `/tmp/patchwork-sync-trace-10run.json`.

### Record durability trace by directory role

The directory trace now groups syncs by Patchwork storage role instead of combining every directory into one category. A three-run traced release profile on 100 mixed 4 KiB files, three revisions, ten edits per revision, and two Worklooms measured nine later records. Each later record had five atomic-file syncs and two swatch-file syncs, plus one sync each for thread metadata, operation history, and the single-swatch collection, two for swatch shards, and two for the Patchwork root. Median cumulative elapsed time was 14.27 ms for atomic files, 9.79 ms for swatch files, 8.22 ms across swatch shards, 3.63 ms for operation history, 3.14 ms for thread metadata, 2.87 ms for the single-swatch collection parent, and 5.32 ms across Patchwork-root syncs. These per-kind durations can overlap, especially for swatch batches, and are not additive wall time. Median traced record wall time was 84.38 ms; do not use it as a performance comparison. The breakdown shows that no single directory role dominates enough to justify removing a durability barrier without a journal/replay redesign. Raw report: `/tmp/patchwork-current-record-durability-roles-20261018.json`.

### Workloom initial-metadata sync batching

On 2026-10-18, the pre-change release binary was compared with the candidate in ten alternating-order pairs. Each pair started from copied baseline repositories containing the sample Rust fixture and 100 deterministic mixed 4 KiB files; repository files were read before each timed Workloom creation to attempt a warm-cache baseline. Raw data is `/tmp/patchwork-workloom-batch-10run.json`.

| Measurement | Before batching | Batched initial metadata | Observation |
| --- | ---: | ---: | --- |
| Workloom creation wall-time median | 163.1 ms | 153.7 ms | 5.8% lower in this small paired run set; the old binary had two large outliers. |
| Child CPU median | 60.0 ms | 60.8 ms | Essentially flat; no CPU-efficiency gain demonstrated. |
| Durability sync calls in one traced create | 20 | 17 | Directory syncs fell from 13 to 10; file syncs were unchanged at 7. |

The candidate stages and syncs the four initial metadata files in the Workloom overlay, publishes them, and syncs their shared directory once. Its durable creation journal and final Workloom-directory sync remain in place. The recovery test now stops after each metadata publication and directory sync, in addition to the existing creation boundaries. Timing is exploratory and cache state is uncontrolled; this result does not measure peak memory or unique physical space, and it does not establish a cross-platform gain.

### Rejected parallel sync for atomic metadata sets

Two alternating 10-run trials compared serial metadata-file syncing with a bounded parallel sync candidate on the same synthetic 100-file corpus. In the first trial, parallelizing all atomic metadata sets lowered later-record wall time by 3.9%, but raised Workloom-creation wall time by 6.3% and child CPU by 33%. A follow-up parallelized only the two-file record-finalization set; its later-record wall time was 2.9% higher and CPU 6.8% higher, while Workloom creation also varied substantially. The independent trial medians differed considerably, and cache residency was uncontrolled. The result does not establish a repeatable gain, so atomic metadata sets retain serial file syncing. Raw reports: `/tmp/patchwork-atomic-metadata-sync-10run.json` and `/tmp/patchwork-atomic-metadata-sync-2file-10run.json`.

### Rejected grouped record finalization

A 10-run alternating release comparison tested publishing the operation event and final Workloom metadata under the existing durable record journal, then syncing their two parent directories together. The record-boundary recovery test passed with this ordering, but the benchmark did not show a gain: median later-record wall time changed from 154.4 ms to 158.3 ms, child CPU from 44.5 ms to 51.7 ms, and peak RSS from 3,256 KiB to 3,240 KiB. Cache residency was uncontrolled. The grouped publication code was removed; keep the ordered operation/metadata barriers until a better optimization is measured. Raw report: `/tmp/patchwork-record-grouped-finalize-10run.json`.

### Swatch shard directory sync batching

A 10-run alternating release-binary comparison on 2026-10-18 used fresh repositories with 100 synthetic all-text 4 KiB files. It measured initial inclusion, then inclusion and recording of ten edited files. The pre-change binary and candidate used separate fresh repositories; generated files were already in the OS cache when each command ran, but cache residency was uncontrolled. Raw process measurements are in `/tmp/patchwork-swatch-directory-sync-10run.json`.

| Operation | Before parallel shard sync | Bounded parallel shard sync | Change |
| --- | ---: | ---: | ---: |
| Initial include, 100 files | 882.0 ms | 710.2 ms | 19.5% lower wall time |
| Later include, 10 files | 157.1 ms | 140.1 ms | 10.8% lower wall time |
| Later record | 135.8 ms | 138.1 ms | No demonstrated improvement |

Child CPU stayed effectively flat (initial include 111.7 vs 110.2 ms; later include 30.2 vs 30.5 ms), while peak RSS increased by 72 KiB and 32 KiB respectively. The change syncs touched shard directories with a bounded worker pool, waits for all shard syncs to finish, then syncs the parent directory before pending state can reference the new swatches. A crash-injection test covers interruption after a shard sync; it verifies that retry leaves the repository valid. This is a useful initial-include improvement on this profile, not a cross-platform guarantee; record latency remains an independent issue.

The historical measurements below were collected with prototype format v6 before native pattern and file identity names were standardized in format v7. Those native swatch-kind and field-name changes were not intended to alter performance; rerun the harness before treating these as a v7 baseline.

Run date: 2026-10-17. Host: macOS 26.6.2 arm64, Git 2.50.1, Python 3.13.5. The run used the default workload and mixed profile. Raw measurements were saved outside the repository at `/private/tmp/patchwork-benchmark-mixed-v6-post-status.json`.

| Measurement | Git | Patchwork | Observation |
| --- | ---: | ---: | --- |
| Main repository plus control metadata | 3,260,121 B | 4,658,103 B | Patchwork uses 42.9% more logical bytes in this workload. |
| Eight additional workspace directories | 16,420,008 B | 16,423,720 B | Nearly equal logical bytes; this counts file sizes, not unique physical extents. |
| Aggregate logical bytes | 19,680,129 B | 21,081,823 B | Patchwork uses 7.1% more across this workload. |
| Median isolated workspace creation | 0.276 s | 2.267 s | Workloom creation is about 8.2 times slower. |
| Status wall time | 0.079 s | 0.202 s | Patchwork is about 2.6 times slower; peak RSS is lower (2,688 KiB vs 5,584 KiB). |
| History wall time | 0.085 s | 0.034 s | Patchwork is faster in this single run; peak RSS is lower (2,000 KiB vs 5,008 KiB). |
| History output size | 894 B | 2,657 B | Patchwork JSON includes a schema wrapper and path counts; it is not byte-smaller than Git's selected text format. |
| Median per-revision selection | 0.101 s | 0.130 s | Patchwork `include` is about 29% slower. |
| Median per-revision record | 0.085 s | 0.244 s | Patchwork record is about 2.9 times slower in this run. |

These numbers identify work, rather than establish a winner. The main repository gap is consistent with retaining immutable file versions without compression/delta packing. The additional workspace footprint is already close because both tools materialize separate files; Patchwork's private Workloom creation still pays for durable writes. The record timing includes Patchwork's stronger per-swatch and metadata synchronization and must be compared again with durability settings documented on both sides.

A previous full-history JSON run emitted 622,875 bytes for Patchwork history. `history --summary --json` reduced that to 2,657 bytes on the same graph, a 99.6% output reduction. Summary mode is bounded to 50 revisions by default and omits pattern entries.

## V7 Workloom clone experiment

A paired exploratory comparison used the default mixed workload (500 generated 4 KiB files, eight revisions, eight Worklooms). Three runs alternated whether the pre-optimization v7 binary or the copy-on-write v7 binary ran first. Each reported number below is the median Workloom-creation time within one run, then the median across the three runs.

| Measurement | Before clone path | Copy-on-write path | Observation |
| --- | ---: | ---: | --- |
| Patchwork Workloom creation | 2.250 s | 0.329 s | 6.85x faster (about 85% lower latency). |
| Git workspace creation in the same runs | 0.749 s | 0.394 s | Cache/order variation was substantial; in the post-change runs Patchwork was about 17% faster by median. |
| Patchwork child CPU | 0.191 s | 0.160 s | About 16% lower. |
| Patchwork peak RSS | 2,504 KiB | 2,568 KiB | Essentially unchanged. |
| Additional Workloom logical bytes | 16,423,720 B | 16,423,720 B | Expected: logical file contents are still visible in each Workloom. |
| Additional Workloom `st_blocks` estimate | 16,678,912 B | 16,678,912 B | macOS reports cloned extents per file here; this is not unique physical storage. |

The optimized path uses macOS `clonefile` or Linux `FICLONE` when available, with a normal copy fallback. It hashes immutable source files as a stream. Cloned content is already durable in the swatch store, so it is not synced a second time. Copied and unpacked files are synced individually through a bounded worker pool, then the new directory hierarchy is synced before the Workloom is published. A mutation-isolation test confirms edits in a Workloom do not change shared file swatches. The speed result repeated across all three paired runs, but the benchmark still does not quantify APFS unique-extent savings. Treat the disk-space benefit as an expected copy-on-write property, not a measured result.
A follow-up run after making directory-sync failures explicit measured Workloom creation at 0.283 s versus 0.308 s for Git in that run. This is a single-run durability smoke check, not another point in the three-run comparison.

## V7 benchmark refresh and swatch-sync batching

Run date: 2026-10-17. Host and toolchain match the v6 run above. Three independent default mixed-workload runs were collected before batching and on the current code after batching, the swatch-directory durability fix, and compact record journals. Each individual swatch is still synced before pending changes can refer to it; each touched shard directory is synced once after the batch. Results below are the median of the three per-run medians. The before-batching and current-code measurements are separate run sets, so differences include host/cache variation. Raw reports are in `/tmp/patchwork-benchmark-v7-run-{1,2,3}.json` and `/tmp/patchwork-benchmark-v7-digest-run-{1,2,3}.json` on the measurement host.

| Measurement | Before batching | Current Patchwork | Git current | Observation |
| --- | ---: | ---: | ---: | --- |
| Initial include / add (500 generated files plus fixture) | 8.395 s | 7.185 s | 3.364 s | Current Patchwork is about 14% faster than its pre-batching run set, but 2.1x slower than Git. |
| Initial record | 2.638 s | 2.772 s | 0.109 s | Compact journaling has not shown a latency win; Patchwork is about 25x slower for this initial 503-path revision. |
| Later include / add (10 changed files) | 0.120 s | 0.136 s | 0.084 s | Patchwork is about 1.6x slower on this workload. |
| Later record | 0.193 s | 0.249 s | 0.064 s | Patchwork is about 3.9x slower. |
| Workloom / workspace creation | 0.201 s | 0.189 s | 0.182 s | Current Patchwork is about 4% slower by wall time and uses less peak RSS. |
| Status | 0.058 s | 0.064 s | 0.030 s | Patchwork is about 2.1x slower; peak RSS is less than half. |
| History summary | 0.0057 s | 0.0060 s | 0.0275 s | Patchwork is about 4.6x faster and uses less peak RSS. |
| Primary repository logical bytes | 4,658,130 B | 4,658,130 B | 3,260,112 B | Patchwork uses about 42.9% more. |
| Eight additional Worklooms / workspaces logical bytes | 16,423,720 B | 16,423,720 B | 16,420,008 B | Nearly equal; this does not measure unique copy-on-write extents. |
| Aggregate logical bytes | 21,081,850 B | 21,081,850 B | 19,680,120 B | Patchwork uses about 7.1% more. |

The batching change helps, but durability sync cost still dominates large swatch batches. These results do not establish a resource-efficiency win: initial include/record and common status need substantial work, while bounded history, lower CLI peak memory, and shared Workloom creation are promising. The measurements remain local, warm-cache-prone, and filesystem-specific; no physical-space claim follows from the block estimates.

A follow-up stored a domain-separated digest instead of duplicating the complete pending path map in the record recovery journal, while retaining support for older full-map journals. This reduces journal payload size but did not demonstrate a record-latency improvement: the current three-run set had a 2.772 s median versus 2.569 s in the prior set, with per-run medians from 2.458 to 2.793 s. Treat this as a journal-space improvement only; optimizing durable sync count or adopting a packed swatch layout needs separate design and crash testing.

## Swatch-pack experiments

An all-packed implementation grouped even 4 KiB file swatches into `.pws` packs. In two exploratory default-workload runs, Workloom creation took about 9.4–9.9 seconds versus 0.3–0.4 seconds for Git workspace creation. This layout was rejected because its write and clone costs were too high for small files.

The current prototype keeps small swatches as individual files and packs payloads of 64 KiB or larger. A single thresholded default-workload run measured Workloom creation at 0.219 seconds for Patchwork and 0.199 seconds for Git; initial include was 6.93 seconds versus 3.70 seconds, initial record 2.45 seconds versus 0.112 seconds, and status 0.062 seconds versus 0.030 seconds. Logical storage was 21.08 MB versus 19.68 MB aggregate (about 7.1% more for Patchwork); allocated bytes in the primary store were estimated at 4.84 MB for Patchwork versus 5.96 MB for Git. These are single-run measurements without controlled cache state.

A large-payload exploratory run (50 files of 64 KiB, four revisions, two Worklooms) found Patchwork primary logical storage at 8.08 MB versus Git at 4.74 MB, while Workloom creation took 1.20 seconds versus 0.18 seconds. Patchwork status was faster in that run (0.027 seconds versus 0.046 seconds) and peak RSS was lower. Packs currently batch payloads without compression, so they can use more space than Git's delta-compressed history and can slow Workloom creation. Compression, pack granularity, and clone-aware storage measurements remain open. These runs are evidence for trade-offs, not a claim that packing improves space or overall efficiency.

### Adaptive compression comparison

Three sequential release runs per profile used 50 files of 64 KiB, four revisions, ten edited files per revision, and two Worklooms, on the same macOS 26.6.2 arm64 host. Text files use repeated source-like lines, binary files use high-entropy bytes, and mixed content uses one binary file for every three text files. Raw JSON reports are `/tmp/patchwork-efficiency-final-{text,binary,mixed}-{1,2,3}-20261018.json` on the measurement host.

| Profile | Primary logical bytes, Patchwork / Git | Initial include, Patchwork / Git | Later include, Patchwork / Git | Later record, Patchwork / Git | Workloom create, Patchwork / Git |
| --- | ---: | ---: | ---: | ---: | ---: |
| Text | 3.56 / 3.39 MB | 0.664 / 0.724 s | 0.192 / 0.269 s | 0.238 / 0.103 s | 0.406 / 0.272 s |
| Binary | 9.45 / 9.24 MB | 0.309 / 0.298 s | 0.089 / 0.138 s | 0.234 / 0.103 s | 0.371 / 0.257 s |
| Mixed | 5.19 / 5.02 MB | 0.542 / 0.578 s | 0.169 / 0.228 s | 0.227 / 0.103 s | 0.368 / 0.186 s |

Patchwork used about 2.2–5.0% more primary logical bytes in these workloads. Additional Workloom/workspace logical bytes were nearly equal: about 6.576 MB for Patchwork and 6.575 MB for Git. Patchwork status was 1.6–3.2 times faster and used about half the peak RSS; bounded history was 4.9–8.3 times faster and used about half the peak RSS. Initial and later include were close or faster for Patchwork, while later record was 2.2–2.3 times slower and Workloom creation was 1.4–2.0 times slower. Child CPU showed the same trade-off: status/history were lower, while record and Workloom creation were higher. These are workload-specific exploratory measurements with uncontrolled cache state; they do not prove a general efficiency win.

Materialization experiments informed the current implementation. Copy-on-write cloning from the source project for packed payloads regressed Workloom creation latency and CPU because each candidate required content verification and a durability sync. Parallel packed extraction modestly improved wall time in one text run but increased child CPU by about threefold; that variant was removed. A later bounded sync batch improved the 4 KiB pack candidate materially, but creation remained more than twice the 64 KiB baseline; see the measured comparison below. The current path keeps verified pack extraction and syncs every copied or unpacked file before Workloom publication. Revisit the packing threshold only with repeated runs across profiles and an acceptable CPU and memory cost.

### Workloom materialized-file sync batching

On 2026-10-18, five release benchmark runs used 100 mixed 4 KiB files, a four-file Rust fixture, four revisions, ten edited files per revision, and two Worklooms. Raw reports are `/tmp/patchwork-small-pack4k-batched-sync-5run.json`, `/tmp/patchwork-small-pack64k-batched-sync-5run.json`, and `/tmp/patchwork-small-pack4k-parallel-decode-5run.json`. Each repository was read before a measured pair to attempt a warm-cache baseline; cache residency remains uncontrolled.

| Workloom materialization | Median wall time | Median child CPU | Median peak RSS | Aggregate logical bytes |
| --- | ---: | ---: | ---: | ---: |
| 64 KiB threshold, bounded sync batch | 93.5 ms | 26.4 ms | 3,072 KiB | 1,916,002 B |
| 4 KiB threshold, bounded sync batch, one cached reader | 239.8 ms | 40.6 ms | 4,976 KiB | 1,737,673 B |
| 4 KiB threshold, parallel readers and bounded sync batch | 235.1 ms | 49.4 ms | 5,472 KiB | 1,737,673 B |

The 4 KiB pack candidate saves 9.3% aggregate logical bytes in this corpus, but raises Workloom creation to about 2.6× the 64 KiB threshold, with higher CPU and memory. Parallel readers do not improve wall time enough to offset their complexity or resource cost. Keep the 64 KiB threshold and cached single-reader path; retain bounded file-sync batching because it preserves the durability barrier while reducing serialized sync waits. These results are profile-specific, and the local benchmark's cache state is uncontrolled.

### Earlier 4 KiB threshold retest (2026-10-20, superseded)

The threshold trade-off was retested after verified Workloom source reuse landed. Each profile used ten fresh release trials, 100 mixed 4 KiB files, the six-file Rust fixture, four sparse-edit revisions with ten edited paths each, and two Worklooms. Tool order alternated, starting with Git for the 64 KiB control and Patchwork for the 4 KiB candidate. Cache state was uncontrolled. Raw reports: `/private/tmp/patchwork-pack-threshold-64k-20261020.json` and `/private/tmp/patchwork-pack-threshold-4k-20261020.json`.

| Metric | 64 KiB control | 4 KiB candidate |
| --- | ---: | ---: |
| Aggregate logical bytes (median primary + additional Worklooms) | 1,987,010 B | 1,987,020 B |
| Workloom creation median wall | 94.6 ms | 92.8 ms |
| Workloom creation p95 wall | 123.6 ms | 369.0 ms |
| Workloom creation median child CPU | 26.6 ms | 27.3 ms |
| Workloom creation median peak RSS | 3,520 KiB | 3,528 KiB |

The two profiles reported byte-identical swatch storage, including the same individual-swatch collection size, despite the 4 KiB setting. That evidence does not show that the candidate pack threshold was exercised, so exclude these timings and byte counts as a threshold comparison. The reason is not recorded; the prior conclusion that the lower threshold saved no space is withdrawn. A rebuilt release comparison that verified the actual swatch representation is recorded below.

### 4 KiB swatch-pack threshold with verified Workloom source reuse (2026-10-21)

Five counterbalanced release pairs used the same 100 mixed 4 KiB files, six-file Rust fixture, four sparse-edit revisions, ten edited paths per revision, and two Worklooms. The baseline used the 64 KiB setting; the candidate used 4 KiB, with verified Workloom source reuse enabled in both. Each candidate's storage breakdown shows `.pws` packs and a reduced `singles/` collection, confirming the setting was active. All five pairs completed the benchmark's content and repository-integrity checks. Raw reports are `/private/tmp/patchwork-pack-threshold-100x4k-pair<pair>-<current|packed4k>.json`.

| Metric | 64 KiB current | 4 KiB candidate | Paired median candidate/current |
| --- | ---: | ---: | ---: |
| Initial include wall / child CPU | 156.4 ms / 39.5 ms | 82.5 ms / 20.6 ms | 0.528× / 0.543× |
| Later include wall / child CPU | 67.8 ms / 10.0 ms | 51.9 ms / 8.9 ms | 0.791× / 0.826× |
| Later record wall / child CPU | 51.4 ms / 9.2 ms | 56.0 ms / 9.0 ms | 1.069× / 0.976× |
| Workloom creation wall / child CPU / peak RSS | 94.8 ms / 26.4 ms / 3,520 KiB | 128.1 ms / 45.3 ms / 3,936 KiB | 1.426× / 1.706× / 1.118× |
| Primary logical bytes | 1,143,839 B | 920,876 B | 0.805× |
| Aggregate logical bytes (primary + two Worklooms) | 1,986,931 B | 1,763,968 B | 0.888× |

The active 4 KiB representation reduces primary logical storage 19.5% and aggregate logical storage 11.2%, and speeds inclusion substantially. It still leaves aggregate logical storage about 21.3% above the packed Git control. Workloom creation rises 35% versus the current Patchwork representation and has a paired median ratio of 1.785× versus Git; child CPU rises 71% versus current Patchwork. This misses the balanced local latency target, so keep the 64 KiB default and retain 4 KiB only as an experimental setting while seeking a more balanced representation. The fresh sample-codebase workflow also passed with `PATCHWORK_EXPERIMENTAL_SWATCH_PACK_THRESHOLD_BYTES=4096`: all 45 blocking stitches, guarded evolution/sync/undo, cross-thread weave, trial-loom promotion, loom-mark and swatch-bundle restore, thread exchange, native integrity, and offline tests in restored and received projects. This is a measured space/write-path trade-off, not a general efficiency win.

### Large-pattern record packing candidate (rejected)

A separate candidate packed a large `pattern` and its `revision` together when the encoded pattern crossed the 64 KiB swatch threshold. It was checked on 2026-10-18 with three fresh alternating-order repository runs, 1,500 generated 4 KiB files, four later revisions, ten edited paths per revision, and one Workloom. The candidate was then compared with the same release build with only this packing gate disabled. Raw reports are `/tmp/patchwork-adaptive-pack-on-fresh.json` and `/tmp/patchwork-adaptive-pack-off.json`; the runs were sequential rather than interleaved, so treat small differences as exploratory.

| Metric | Packed candidate | Separate swatches | Change |
| --- | ---: | ---: | ---: |
| Later record median wall time | 379.2 ms | 371.5 ms | 2.1% slower |
| Later record median child CPU | 144.7 ms | 130.6 ms | 10.8% higher |
| Later record median peak RSS | 5,888 KiB | 3,984 KiB | 47.8% higher |
| Primary logical storage | 13,281,998 B | 13,245,990 B | 0.3% larger |
| Workloom logical storage | 6,155,139 B | 6,155,139 B | unchanged |

The packed candidate did not earn its added pack/map work: it showed no space reduction and regressed record CPU and memory in this sample. It has been removed; record retains the separate-swatch batch. Revisit only with a design that reduces durable I/O without increasing metadata or transient memory costs.

## Optimization work already applied

- Workloom creation tries copy-on-write clones (macOS `clonefile`, Linux `FICLONE`) from verified immutable file swatches, with a portable copy fallback. It syncs copied files and batches directory synchronization before publishing the Workloom; cloned content relies on its already-durable immutable source swatch.
- `include` syncs each new immutable file swatch before updating pending changes, then syncs each touched swatch shard directory once per invocation rather than once per file.
- Record recovery journals store a domain-separated pending-change digest rather than a second full copy of the path map; recovery still compares the current pending state and reads earlier full-map journals.
- Revision metadata points to a separately hashed pattern swatch. Pattern swatches use a versioned binary representation with prefix-compressed sorted paths and raw 32-byte file identities. A unit test verifies round-trip behavior and that 500 representative paths use less than half the equivalent JSON pattern size.
- Status reads the revision and pattern index without loading every stored file swatch. `verify` remains the full swatch-integrity scan; a regression test confirms status can inspect the working files while verification reports a missing stored swatch.
- `history --summary --json [--limit N]` returns bounded revision metadata without embedding each full pattern.

## Next measured priorities

1. Measure unique physical storage savings for copy-on-write Worklooms on supported filesystems; `st_blocks` is not sufficient on APFS.
2. Reduce primary repository bytes through measured swatch compression or pack/compaction. Preserve canonical swatch identities and recoverability.
3. Reduce initial `include` and `record` latency with a packed immutable-swatch layout or another measured write-batching design; preserve canonical swatch identities and do not acknowledge pending state before its content is durable.
4. Repeat each workload several times with recorded cache state, add all-text and binary-heavy profiles, and set resource budgets only after measurement variance is known.

## Small swatch sync scheduling experiment

A candidate change synced batches smaller than eight swatches sequentially, retaining the existing bounded worker pool for larger batches. The intent was to avoid starting worker threads for the two small metadata swatches normally published by `record`. It was rejected after three alternating release runs per binary on the same host. Each run used 100 generated 4 KiB mixed-content files, five later revisions, ten edited files per revision, no Worklooms, and the sample Rust fixture; cache state remained uncontrolled. The result for each run is the median `revision-record` subprocess measurement within that run.

| Variant | Per-run medians | Median across runs | Median child CPU | Median peak RSS |
| --- | --- | ---: | ---: | ---: |
| Existing parallel sync | 0.221, 0.270, 0.243 s | 0.243 s | 0.0782 s | 2,944 KiB |
| Inline small-batch sync | 0.281, 0.290, 0.276 s | 0.281 s | 0.0945 s | 2,912 KiB |

Inline syncing was about 16% slower by wall time and 21% higher in child CPU, with negligible memory change. The existing parallel sync path was restored. This points away from worker startup as the record bottleneck on this host; future record work should measure durability calls and recovery/operation metadata costs before changing sync scheduling.

## Independent-thread record scaling

`compare_parallel_records.py` builds matched fresh repositories, prepares independent Git working directories and Patchwork Worklooms on separate threads, then records concurrently with 1, 2, 4, and 8 processes. It reads the repositories and Worklooms before each timed group, alternates tool order, verifies Patchwork thread tips and repository integrity, and runs `git fsck`. The JSON report includes group wall time, per-child wall time, aggregate child CPU, and per-child peak RSS. Add `--trace-durability` to aggregate Patchwork sync counts and cumulative durations from worker stderr; traced timings are diagnostic and must not be compared with untraced timings. Cache eviction is uncontrolled, and child peak RSS values must not be summed as simultaneous process-group memory.

### Independent-thread record throughput refresh (2026-10-20)

The benchmark was refreshed on macOS 26.6.2 arm64 after fixing its call to the shared corpus writer. Three fresh runs used 50 mixed 4 KiB corpus files, the six-file sample fixture, one 4 KiB new file per worker, and independent Worklooms/threads. The harness verified every Patchwork worker thread advanced, ran full Patchwork integrity verification, and ran `git fsck` on each Git repository. Raw measurements: `/tmp/patchwork-parallel-records-refresh-20261020.json`.

| Concurrent records | Git median group time | Git throughput vs one | Patchwork median group time | Patchwork throughput vs one |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 44.7 ms | 1.00× | 72.7 ms | 1.00× |
| 2 | 47.8 ms | 1.87× | 105.8 ms | 1.37× |
| 4 | 57.3 ms | 3.12× | 148.7 ms | 1.96× |
| 8 | 90.6 ms | 3.95× | 224.4 ms | 2.59× |

Patchwork used lower aggregate child CPU and lower maximum per-process RSS at each level, but its measured group throughput scaled less than Git in this workload and its single-writer group was slower. At eight writers, median aggregate child CPU was 201 ms for Patchwork and 305 ms for Git, while maximum child RSS was 5,024 KiB and 6,112 KiB respectively. There were only three runs, and process scheduling/cache residency are uncontrolled; the eight-writer p95 group time was 558 ms for Patchwork, which exposes substantial tail variation. This is a narrow baseline, not evidence that the independent-change throughput target is met. The result supports investigating cross-process publication contention while retaining the current recovery and durability guarantees.

### Parallel record durability trace (2026-10-20)

Two traced runs used the same 50-file profile and 1, 4, and 8 parallel writers. In each eight-writer group, eight independent record processes emitted 32 atomic-file syncs, 16 Patchwork-root directory syncs, 16 shard-directory syncs, and 8 each for seam and thread directories. Summed sync durations overlapped across workers: in one group they totaled about 652 ms against a 220 ms group wall time. A second group showed the same count pattern and about 761 ms summed sync time against 233 ms wall time. At one writer there were four atomic-file syncs, two Patchwork-root directory syncs, and one each for seam/thread directories, plus swatch-file and shard syncs. Trace rows are in `/tmp/patchwork-parallel-records-trace-20261020.json`. These two traced runs locate substantial concurrent sync work but do not establish its causal share of wall time; the standalone throughput profile above is the comparable timing evidence. Do not remove durability barriers based on this trace. A batching design would need a separate failure model and crash-recovery proof before replacing per-record publication.

A 10-trial mixed-content run on macOS 26.6.2 arm64 (50 generated 4 KiB files, four sample-fixture files, and one 4 KiB new file per writer) produced:

| Writers | Git median group wall | Patchwork median group wall | Patchwork speedup vs one writer | Patchwork p95 per-record latency |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 0.086 s | 0.142 s | 1.00× | 0.188 s |
| 2 | 0.040 s | 0.112 s | 2.53× | 0.134 s |
| 4 | 0.054 s | 0.168 s | 3.37× | 0.205 s |
| 8 | 0.082 s | 0.288 s | 3.94× | 0.297 s |

Before the recovery-path change, eight-writer Patchwork throughput narrowly missed the provisional 4× target at 3.94×; p95 per-record latency was 1.58× its one-writer result. At eight writers, median aggregate Patchwork child CPU was 0.151 s versus Git's 0.265 s, and the largest per-child peak RSS was 3,136 KiB versus 6,112 KiB. These are process-level measures, not a simultaneous aggregate-memory measure. Patchwork group wall time at eight writers was 0.288 s versus Git's 0.082 s. The baseline report is `/tmp/patchwork-parallel-records-mixed-10-20261018.json`.

The normal recovery entry path acquired shared lifecycle locks on each invocation even when no journal existed. Recovery now checks the known journal locations first and skips lifecycle locking when none is present; explicit `patchwork recover` still forces the locked scan. A second 10-trial run on the same host and corpus measured eight-writer throughput at 4.26× and p95 per-record latency at 1.36× its one-writer result, meeting the provisional concurrency thresholds on this profile. Median group wall time fell from 0.288 s to 0.256 s at eight writers, while median child CPU remained nearly unchanged (0.151 s before, 0.153 s after) and max per-child RSS changed from 3,136 KiB to 3,168 KiB. At eight writers, Git group wall time in the second run was 0.079 s, leaving Patchwork 3.24× slower in absolute group time. One-writer Git median varied from 0.086 s in the baseline set to 0.129 s in the after set; cache residency and process/filesystem noise remain uncontrolled. Thus the throughput target passed narrowly, but the comparison does not isolate causality or demonstrate an overall performance win. The after report is `/tmp/patchwork-parallel-records-mixed-10-after-20261018.json`.

The fast path still scans the known journal paths before deciding to skip locks. It relies on each mutating operation's resource-specific lock to protect journal publication and the state that journal recovers. Keep explicit recovery serialized, and continue validating process interruption at every durable boundary. Repeat this profile and add text-only, binary-heavy, larger-file-count, same-thread contention, and multi-host storage runs before treating this as a general scaling result.

After adding the repository access gate for swatch pruning, three alternating-order runs with 100 mixed 4 KiB files and eight independent writers measured Patchwork throughput scaling at 5.31× versus 14.29× for Git. Median eight-writer group wall time was 0.280 s for Patchwork and 0.078 s for Git; aggregate child CPU was 0.245 s and 0.265 s, and maximum per-child RSS was 3,232 KiB and 6,112 KiB respectively. The shared gate did not serialize ordinary writers, but Patchwork remained 3.60× slower in absolute group time. This three-run small workload does not isolate the gate's overhead or replace the earlier ten-run baseline; repeat the paired benchmark at full size. Raw data: `/tmp/patchwork-parallel-access-gate-3-20261018.json`.

## Current small-file local refresh

A 10-run paired release benchmark on the same host used 100 generated 4 KiB mixed-content files, four revisions, ten edited files per revision, two Worklooms, and the sample Rust fixture. Each run used fresh matched repositories, alternated tool order, and pre-read both stores before each measured pair. The cache was not controllable. Full data is in `/tmp/patchwork-small-mixed-10-20261018.json`.

| Operation | Git median wall / CPU / peak RSS | Patchwork median wall / CPU / peak RSS | Wall-time ratio |
| --- | ---: | ---: | ---: |
| Initial add / include | 0.127 s / 0.073 s / 5,312 KiB | 0.389 s / 0.040 s / 3,656 KiB | 3.06× |
| Initial record | 0.041 s / 0.025 s / 5,520 KiB | 0.076 s / 0.011 s / 3,168 KiB | 1.85× |
| Later include / add (10 paths) | 0.032 s / 0.020 s / 5,280 KiB | 0.076 s / 0.008 s / 2,736 KiB | 2.40× |
| Later record | 0.039 s / 0.023 s / 5,824 KiB | 0.080 s / 0.014 s / 3,072 KiB | 2.07× |
| Status | 0.023 s / 0.015 s / 5,480 KiB | 0.016 s / 0.008 s / 2,960 KiB | 0.69× |
| History | 0.022 s / 0.014 s / 4,912 KiB | 0.006 s / 0.003 s / 2,224 KiB | 0.25× |
| Workspace creation / Workloom creation | 0.067 s / 0.037 s / 5,472 KiB | 0.100 s / 0.025 s / 2,976 KiB | 1.50× |

Initial include's durability work differs from Git's add behavior; report the wall, CPU, and memory separately rather than treating that ratio as a like-for-like win or loss. For later record, Patchwork used less child CPU but took about twice as long, pointing toward synchronization and metadata publication costs.

| Storage area | Git logical / allocated-block estimate | Patchwork logical / allocated-block estimate | Patchwork logical difference |
| --- | ---: | ---: | ---: |
| Primary repository and control data | 658,611 B / 1,441,792 B | 1,074,524 B / 1,196,032 B | +63.1% |
| Two additional working directories / Worklooms | 840,404 B / 876,544 B | 841,478 B / 909,312 B | +0.1% |
| Aggregate | 1,499,015 B / 2,318,336 B | 1,916,002 B / 2,105,344 B | +27.8% |

The summed allocated-block estimate is about 9.2% lower for Patchwork, but it is not a measurement of unique physical extents; APFS clone accounting remains unresolved. The logical storage target is missed, especially in the primary store. This points the next storage investigation at repository history/content representation rather than Workloom copies. Compression must be evaluated with Workloom materialization cost and durable publication included, not only pack size.

### Rejected 4 KiB pack-threshold experiment

The current uncompressed baseline keeps file swatches below 64 KiB as individual, cloneable files. A 5-run candidate lowered the pack threshold to 4 KiB, causing the generated corpus files to use compressed pack entries. Primary logical storage fell from 1,074,524 B to 896,195 B (16.6%); aggregate logical storage fell from 1,916,002 B to 1,737,673 B (9.3%). However, median Workloom creation rose from 0.100 s to 0.607 s, median child CPU from 0.025 s to 0.169 s, and peak RSS from 2,976 KiB to 4,624 KiB. The size improvement did not justify losing clone-first Workloom materialization.

A second 5-run candidate combined the same threshold with a bounded materialization pool of up to four workers. Workloom creation improved to 0.389 s, but remained about 3.9× the uncompressed baseline; child CPU was 0.167 s and peak RSS 5,432 KiB. Record timing also varied substantially in these short candidate sets, so no record-latency gain is claimed. Both candidates were rejected and the 64 KiB threshold plus serial clone-first materialization were restored. Raw reports are `/tmp/patchwork-small-mixed-pack4k-5-20261018.json` and `/tmp/patchwork-small-mixed-pack4k-parallel-5-20261018.json`. A future space optimization needs to preserve efficient Workloom creation and avoid syncing every decoded payload serially; lowering the threshold alone does not meet that requirement.

A second candidate grouped the Workloom revision pointer and empty pending-change state into one atomic publication batch, reducing two parent-directory synchronizations to one while keeping both payloads individually synced and the recovery journal durable. It also added a crash point after the first rename, and that recovery test passed. Three alternating release runs per binary used the same 100-file, five-revision workload. Existing publication measured 0.265, 0.277, and 0.268 seconds per run (median 0.268 s; child CPU median 0.0905 s); grouped publication measured 0.274, 0.262, and 0.283 seconds (median 0.274 s; CPU median 0.0981 s). The 2.5% wall-time and 8.3% CPU increases do not support keeping the added mechanism, so it was removed. One instrumented debug record showed cumulative time through swatch publication and final recovery as the largest stages, but that single debug trace is diagnostic only. Continue by measuring syscall-level durability and metadata costs before another record-path change.

## V7 parallel swatch durability batch

The small-swatch include path now writes temporary swatches first, syncs those files with a bounded pool of up to eight workers, publishes them, and syncs each touched directory once. Pending changes are written only after all swatches and directory entries are durable. A crash before publication can leave only unreferenced temporary files. This keeps per-file durability while removing the serial wait between file syncs.

Three full default mixed-workload runs were collected on 2026-10-17 with the same host and harness above. Raw reports are `/tmp/patchwork-v7-parallel-sync{,-2,-3}.json`. These are exploratory warm-cache-prone measurements; the harness does not control cache state.

| Measurement | Patchwork median | Git median | Observation |
| --- | ---: | ---: | --- |
| Initial include / add, 500 generated files plus fixture | 3.957 s | 4.011 s | About even by wall time in this run set. Patchwork child CPU was 0.658 s vs 1.079 s, and peak RSS was about 3.4 MiB vs 5.5 MiB. |
| Initial record | 0.211 s | 0.113 s | Patchwork remains about 1.9x slower. |
| Later include / add, 10 files | 0.085 s | 0.072 s | Patchwork remains slower for small follow-up edits. |
| Later record | 0.166 s | 0.056 s | Patchwork remains slower for follow-up revisions. |
| Workloom / workspace creation | 0.204 s | 0.191 s | Close, with Patchwork about 7% slower. |
| Status | 0.062 s | 0.029 s | Patchwork remains about 2.1x slower, with lower peak RSS. |
| History summary | 0.006 s | 0.028 s | Patchwork remains faster and emits its bounded JSON summary. |
| Primary repository logical bytes | 4,662,944 B | 3,264,136 B | Patchwork uses about 42.9% more logical bytes. Eight additional Worklooms/workspaces remain nearly equal by logical bytes. |

The include batching change improves the initial include path against the earlier three-run set (7.185 s median before this change), but does not establish an overall efficiency win. Record, status, and later small edits remain optimization targets; disk, memory, and CPU goals must be judged separately. The full crash-recovery test suite covers interruption during include and passed with this implementation. The sync pool is bounded to limit resource use, but throughput under concurrent writers, slow/network filesystems, and power-loss behavior still needs dedicated measurement.

## V7 refresh after check-run and Workloom identity work

Three sequential default mixed-workload runs were collected on 2026-10-17 using the release build after check-run environment binding and Workloom task/actor provenance changes. This refresh reruns the same local harness; it is still warm-cache-prone and does not isolate the cost of those features. Raw reports are `/private/tmp/patchwork-agent-benchmark-{1,2,3}.json` on the measurement host.

| Measurement | Patchwork median | Git median | Observation |
| --- | ---: | ---: | --- |
| Initial include / add | 3.491 s | 3.387 s | Patchwork was about 3% slower by wall time, with lower child CPU (0.172 s vs 0.312 s) and lower peak RSS (3,424 KiB vs 5,568 KiB). |
| Initial record | 0.191 s | 0.094 s | Patchwork remained about 2x slower by wall time, with lower peak RSS (3,472 KiB vs 5,680 KiB). |
| Later include / add, 10 files | 0.115 s | 0.088 s | Patchwork was about 1.3x slower by wall time. |
| Later record | 0.201 s | 0.060 s | Patchwork remained about 3.3x slower. |
| Workloom / workspace creation | 0.211 s | 0.193 s | Patchwork was about 9% slower; peak RSS was lower (2,992 KiB vs 5,576 KiB). |
| Status | 0.059 s | 0.030 s | Patchwork remained about 2x slower, with about half the peak RSS. |
| Bounded history | 0.0067 s | 0.0274 s | Patchwork was about 4x faster and used less peak RSS. |
| Primary logical bytes | 4,664,877 B | 3,264,909 B | Patchwork used about 43% more. |
| Eight additional Worklooms / workspaces | 16,446,008 B | 16,441,984 B | Logical sizes were essentially equal; this is not unique physical storage. |

This run set confirms the existing profile: bounded history is a clear latency and memory win, while common status, record, and later include remain slower; primary logical storage is still larger. It does not show an overall disk, CPU, or latency advantage. The next optimization should target durable record cost and status wall time separately, then repeat the same workload and a binary-heavy workload before changing storage policy.

## Status metadata lookup cleanup

The status path continues hashing file contents for accuracy and derives executable mode from metadata already read to identify the file, avoiding a second metadata lookup. An alternate implementation carried metadata forward from the directory walk; it showed no wall-time improvement and was removed as unnecessary machinery.

Three runs of the current implementation gave Patchwork status a 0.0652 s median wall time and 0.0302 s median child CPU, compared with 0.0622 s and 0.0301 s in the previous set. Git status was 0.0302 s wall and 0.0179 s CPU in the current set. There is no measurable status improvement in these results; the metadata cleanup is retained as a local syscall reduction, not an efficiency claim. Reports are `/tmp/patchwork-v7-exec-mode{,-2,-3}.json`.

## Streaming status content hashing

Status compares tracked files by Patchwork content identity. It now hashes regular files with a fixed 64 KiB buffer instead of loading each complete file into memory. Symlink target bytes continue to be hashed directly, and the streaming helper is tested against buffered IDs across empty, binary, and multi-buffer inputs.

A three-run exploratory check used one 32 MiB binary file plus the Rust fixture, no later revisions, and no Worklooms. The pre-change side is one run; the after side is three runs. Patchwork status peak RSS fell from 35,360 KiB to 2,656 KiB (about 92.5% lower), while median child CPU was 0.0719 s after versus 0.0780 s before and median wall time was 0.0772 s versus 0.0836 s. The after-run medians were consistent at 2,656 KiB RSS, 0.0719–0.0721 s CPU, and 0.0746–0.0780 s wall. Git status used about 5.4 MiB RSS and 0.012 s CPU. Cache state was uncontrolled and the before measurement had one sample, so treat the CPU and wall changes as directional; the large RSS reduction is the main result. Raw reports are `/tmp/patchwork-streaming-status-{before,after,after-2,after-3}.json`.

## Bounded parallel status scan

Status now hashes tracked files concurrently in batches of at most four workers when a Workloom has at least 128 tracked paths. Smaller Worklooms stay on the sequential path. The scan reports missing tracked files as modified; the earlier optional result accidentally treated them as unchanged. A 160-file regression test covers same-size edits, a missing tracked file, and a new unrecorded file through the parallel path.

Three paired release runs alternated sequential and four-worker binaries on macOS 26.6.2 arm64 with 1,000 generated 4 KiB mixed-content files, four later revisions, ten changed files per revision, and two Worklooms. Cache state was uncontrolled. The report timing includes full benchmark setup; the first and repeated status subprocess measurements are summarized below.

| Measurement | Sequential | Four workers | Observation |
| --- | ---: | ---: | --- |
| First status median wall | 0.1193 s | 0.0443 s | About 63% lower latency. |
| First status median child CPU | 0.0557 s | 0.0619 s | About 11% higher CPU. |
| First status median peak RSS | 3,344 KiB | 3,728 KiB | About 384 KiB higher. |
| Repeated status median wall | 0.1032 s | 0.0409 s | About 60% lower latency. |
| Repeated status median child CPU | 0.0447 s | 0.0519 s | About 16% higher CPU. |
| Repeated status median peak RSS | 3,360 KiB | 3,728 KiB | About 368 KiB higher. |

An eight-worker trial was slower than the four-worker cap and used more CPU and RSS. Four workers is the current compromise for large Worklooms: much lower polling latency with a modest absolute increase of roughly 0.006 seconds of CPU and 0.4 MiB RSS per scan in this workload. The all-file content hash remains authoritative; no metadata cache is used. Git's median status was 0.0264 seconds in the four-worker paired set, so Patchwork remains slower on this synthetic 1,000-file workload. Repeat on a binary-heavy corpus and other supported platforms before treating the threshold or worker cap as final.

## Repeated Workloom status experiment

The benchmark now measures a second consecutive status request to represent agents polling the same Workloom. A one-run default mixed workload without a persistent cache measured Patchwork status at 0.0587 s wall / 0.0271 s child CPU and Git status at 0.0279 s / 0.0169 s. A metadata-signature cache prototype was then measured once: its first status took 0.0776 s / 0.0346 s, and the repeated status took 0.0464 s / 0.0103 s. Git measured 0.0370 s / 0.0218 s first and 0.0307 s / 0.0183 s repeated in that run. The cache raised Patchwork's primary logical storage from 4,684,338 B to 4,855,225 B (about 171 KB) for this workload. It was removed: the first call regressed and repeated wall time remained slower than Git. The combined two-call time was 0.124 s; the earlier one-call baseline is not a direct comparison. This is one uncontrolled-cache run and the measurements are directional only. Raw data: `/tmp/patchwork-status-baseline.json` and `/tmp/patchwork-status-cache.json`.

## V7 adaptive compression for large swatches

Pack format v2 compresses file and symlink payloads independently with Zstandard level 1 when compression saves at least 12.5% and 1 KiB. Other payloads stay raw, avoiding expansion for high-entropy data. File IDs continue to hash uncompressed bytes. Readers accept v1 raw packs, and the derived SQLite index adds encoding and original-size columns while defaulting old rows to raw. A compressed/raw round-trip test verifies stable IDs and Workloom materialization; another test opens a v1 pack with the old index schema and verifies the index migration and read path.

For a larger workload, the harness ran 50 generated 64 KiB files, four later revisions, and two Worklooms. The text profile has three runs; binary and mixed profiles have one run each. Logical sizes below include the real Rust sample fixture. The runs are on the same host but cache state is uncontrolled.

| Profile | Patchwork / Git primary logical bytes | Initial include | Workloom creation | Observation |
| --- | ---: | ---: | ---: | --- |
| Text, 3-run median | 3.52 / 3.38 MB | 0.633 / 0.716 s | 0.309 / 0.243 s | Patchwork primary storage is about 4.1% larger; include is close, Workloom creation about 1.27x slower. |
| Binary, single run | 9.41 / 9.24 MB | 0.246 / 0.326 s | 0.307 / 0.200 s | Compression stays raw; primary storage is about 1.9% larger and Workloom creation about 1.54x slower. |
| Mixed, single run | 5.16 / 5.01 MB | 0.520 / 0.551 s | 0.316 / 0.207 s | Primary storage is about 3.0% larger and Workloom creation about 1.53x slower. |

Across these profiles, Patchwork peak RSS was about 4.1–4.4 MiB versus Git's 5.3–5.4 MiB. Patchwork child CPU was also lower in these runs, including compression. These figures are single-host exploratory measurements and do not include energy or unique APFS extent accounting.

The first text run exposed a duplicate file sync and a directory sync per extracted file. Packed Workloom materialization now syncs each output file once and batches directory syncs at the unpublished Workloom boundary. That changed one text run from 1.377 s before the duplicate-sync fix to 0.305 s after both fixes; the three-run median after the fixes is 0.309 s. This storage tradeoff is much better than the earlier raw-pack experiment (which reported 8.08 MB Patchwork primary storage versus 4.74 MB Git on a large mixed workload), but only the text profile has repeated runs. These results do not establish a universal disk or speed win; repeat on controlled filesystems and include CPU, memory, and large binary-heavy content before finalizing the threshold or codec policy.

## V7 pattern and revision record batching experiment

`record` now stages the immutable pattern and its revision in one swatch batch. Both payloads are synced before either is referenced by the thread pointer, and the batch syncs touched shard directories after publication. The revision keeps its canonical metadata-derived identity; the batch accepts that precomputed ID instead of hashing its serialized bytes again.

Three default mixed-workload runs after this change measured the initial Patchwork record between 0.144 and 0.172 seconds; paired Git measurements ranged from 0.075 to 0.125 seconds. One earlier pre-change run measured 0.188 seconds for Patchwork and 0.071 seconds for Git, so these uncontrolled measurements are not a reliable before/after comparison. Later records measured 0.179–0.193 seconds for Patchwork versus 0.050–0.057 seconds for Git, with no observable improvement. Keep this as a narrow batching experiment, not an efficiency claim. Raw post-change reports are `/tmp/patchwork-benchmark-batched-record{,-2,-3}.json` on the measurement host.

A follow-up deferred directory synchronization until the record journal had published the operation event and cleared pending state. Its three-run medians were 0.179 seconds for initial records and 0.194 seconds for later records, compared with 0.161 and 0.185 seconds for the pattern/revision batch alone. The deferred-sync variant was removed because it showed no improvement and added recovery complexity. Its exploratory reports are `/tmp/patchwork-benchmark-record-sync-batch{,-2,-3}.json` on the measurement host.

## Concurrent shard-directory durability trial

On 2026-10-18, a paired comparison tested syncing newly published swatch shard directories concurrently, after syncing the parent `swatches/singles` directory. The durability order was unchanged: file contents were synced before publication, the collection directory was synced before shard directories, and pending changes were updated only after every sync succeeded. Three sequential release runs alternated the sequential and concurrent variants on macOS 26.6.2 arm64 using 100 generated 4 KiB mixed-content files, four later revisions, ten edited files per revision, and two Worklooms. Cache state was uncontrolled.

| Patchwork operation | Sequential shard sync | Concurrent shard sync | Observation |
| --- | ---: | ---: | --- |
| Later record median wall time | 0.1001 s | 0.1029 s | No improvement; concurrent sync was about 2.8% slower by median. |
| Later record median child CPU | 0.02325 s | 0.02332 s | Essentially unchanged. |
| Later record median peak RSS | 2,928 KiB | 2,936 KiB | Essentially unchanged. |

The small timing difference is within the run-to-run variation, so the concurrent implementation was removed. This experiment does not explain or resolve the durable-record latency gap; reducing the number of durable boundaries would require a storage transaction redesign and separate crash-recovery review.

## Swatch shard fan-out comparison and format 11 default

Format 11 writes individual swatches into one-character ID shards by default. It reads and prunes both one- and two-character layouts; format 10 repositories upgrade on first access, retain their existing two-character swatches, and write new swatches into one-character shards. The benchmark-only `PATCHWORK_EXPERIMENTAL_SWATCH_SHARD_WIDTH=2` override reproduces the prior layout for paired comparisons.

Ten paired sparse-edit trials at 100 mixed, text, and binary 4 KiB files measured one-character/two-character initial-include wall-time ratios of 0.697x, 0.645x, and 0.653x. Child CPU ratios were 0.783x, 0.762x, and 0.769x; peak RSS was effectively unchanged. Five paired trials at 500 mixed 4 KiB files measured 0.576x wall time and 0.822x CPU. Later include/record, Workloom creation, status, and history were near parity. Logical and allocated storage totals matched. A 100-file durability trace found 16 touched shard directories instead of 85. Cache residency remains uncontrolled; larger-store verification/pruning and cross-platform behavior remain open. Paired reports: `/tmp/patchwork-shard-paired-{mixed-100,text-100,binary-100,mixed-500}-20261020.json` on the measurement host.

### Small-swatch sync worker-cap comparison

After the one-character shard layout became the repository default, five alternating-order tool pairs per worker cap used 100 mixed 4 KiB files, four revisions, ten edited files per revision, and two Worklooms. The benchmark default was corrected to use the current one-character layout. The `PATCHWORK_SWATCH_SYNC_WORKERS` limit compared caps of 8, 16, and 32 bounded swatch-sync workers; no sync was skipped or weakened.

| Swatch-sync worker cap | Initial include median | Later include median | Later record median | Workloom creation median | Status median |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 118.7 ms | 52.7 ms | 76.1 ms | 86.2 ms | 16.5 ms |
| 16 | 115.7 ms | 50.4 ms | 78.3 ms | 90.0 ms | 16.8 ms |
| 32 | 117.0 ms | 50.0 ms | 77.6 ms | 90.2 ms | 17.5 ms |

The higher caps improved include medians by only 1–5%, while Workloom creation was 4–5% slower and status was slightly slower. These differences are too small to distinguish from host variation, so the production limit remains eight; the override stays available for future platform-specific profiling. A separate three-run trace at the production cap observed 106 individual swatch-file syncs and 16 shard-directory syncs on initial include. The sync durations sum to more than wall time because the file syncs overlap; the profile points at per-swatch durability as a limit, but batching them into packs must preserve fast clone-based Workloom materialization. Cache residency remains uncontrolled. Raw comparisons: `/tmp/patchwork-swatch-sync-workers-{8,16,32}-5-20261020.json`; diagnostic trace: `/tmp/patchwork-post-shard-sync-profile-width1-3-20261020.json`.

To reduce order drift, six fresh 2,000-file, 1 KiB mixed-content runs were then interleaved in width order `2, 1, 1, 2, 2, 1` (three per layout), with the same three revisions and no Worklooms. Median Patchwork first-include time was 1.68 s at width 2 and 1.12 s at width 1; child CPU medians were 693 ms and 599 ms, and peak RSS medians were 17,264 KiB and 16,848 KiB. One first-include run per layout was a clear outlier (9.30 s at width 2 and 2.46 s at width 1), so the wall-time result remains suggestive. Later include medians were effectively equal (61.1 ms versus 60.1 ms), record medians were close (470 ms versus 447 ms), status medians favored width 1 but included a 301 ms width-2 outlier (116 ms versus 87 ms), and repeated status was effectively equal (83.5 ms versus 84.3 ms). Logical and allocated storage totals matched exactly across all six runs. The interleaved raw reports are `/tmp/patchwork-shardwidth-interleaved-{1..6}-20261019.json` on the measurement host.

The binary reads either layout and the swatch-prune scan accepts both, so mixed layouts remain usable by this build. The paired harness now balances shard-width order and first-tool order, and records wall time, child CPU, peak RSS, and per-variant storage:

```sh
python3 product-os-patchwork/benchmarks/compare_swatch_shards.py \
  --patchwork product-os-patchwork/target/release/pw \
  --files 100 --bytes-per-file 4096 --revisions 4 \
  --edited-files-per-revision 10 --worklooms 2 --runs 10 \
  --content-profile mixed \
  --json-out /tmp/patchwork-swatch-shards.json
```

Ten paired runs per profile on 2026-10-19 measured width-one/width-two initial-include wall-time ratios of 0.65 for mixed content (all ten pairs faster), 0.83 for text (eight of ten faster), and 0.71 for binary content (all ten pairs faster). Median child-CPU ratios were 0.70, 0.95, and 0.78 respectively; peak RSS and logical storage were effectively unchanged. Later include, record, status, and Workloom creation medians were mostly close to parity, but pair-to-pair variation was high and some ratios had large host-stall outliers. Raw reports are `/private/tmp/patchwork-swatch-shards-100{mixed,text,binary}-10pair-20261019.json` on the measurement host. The complete sample-codebase workflow passed with width one, including verification, checks, trial loom promotion, swatch-bundle restore, and offline tests; `experimental_single_swatch_shards_remain_readable_and_prunable` also covers both widths. Keep width one experimental for now: the 100-file result does not establish behavior for larger stores, where its 16 shard directories could become high-fanout, and older binaries cannot read this layout. Repeat larger-corpus materialization, verification, pruning, and compatibility tests before any repository-format default or migration decision.

Additional paired profiles used the same ABBA layout order (`2, 1, 1, 2`), three revisions, and no Worklooms: 100 text files of 4 KiB, then 500 binary and 500 mixed files of 4 KiB. Median initial include was 384 ms versus 186 ms (text), 5.07 s versus 404 ms (binary), and 748 ms versus 465 ms (mixed), for widths 2 and 1 respectively. The binary width-2 samples were 9.53 s and 600 ms, showing severe host drift; these two-run medians are not reliable estimates. Text and mixed samples were more consistent, but each layout still has only two runs. Later record, status, and repeated status were generally close and varied by corpus; no broad regression or win is established. Logical and allocated totals were identical within each corpus. Raw reports are `/tmp/patchwork-shardwidth-{text,binary,mixed}-{1..4}-20261019.json` on the measurement host.

## Pattern/revision pack publication trial

On 2026-10-18, a prototype wrote the pattern and revision produced by `record` into one v3 swatch pack instead of the existing small-swatch batch. This reduced the explicit file and directory sync calls for those metadata swatches, but added pack compression/manifest work and a durable swatch-map update. Ten-run release comparisons used the same 100-file, 4 KiB mixed-content corpus, four revisions, ten edited files per revision, and two Worklooms. Cache residency remained uncontrolled. Raw reports are `/tmp/patchwork-record-single-10-20261018.json` (separate metadata swatches) and `/tmp/patchwork-record-pack-10-20261018.json` (packed metadata).

| Later record measure | Separate swatches | Packed metadata |
| --- | ---: | ---: |
| Patchwork median wall time | 82.24 ms | 85.31 ms |
| Patchwork median child CPU | 16.03 ms | 16.67 ms |
| Patchwork median peak RSS | 3,136 KiB | 4,944 KiB |
| Git median wall time | 41.08 ms | 43.44 ms |

The packed variant did not improve record latency and used more CPU and peak memory in this profile, so record continues to use the separate-swatch batch. The sync-count reduction alone is not enough to justify changing the record storage path. The v3 reader's revision identity validation remains covered as a format capability; a future publication change needs a clear end-to-end latency or space win and crash-recovery coverage before adoption.

## Parallel swatch-shard synchronization trial

An opt-in `PATCHWORK_TRACE_DURABILITY=1` diagnostic reports sync kind and elapsed nanoseconds without file paths. A 100-file include trace counted 100 swatch-file syncs, 83 directory syncs, and three atomic-file syncs; directory sync time summed to 239 ms. A thresholded variant synchronized 16 or more touched swatch shard directories with up to eight workers, after the parent collection sync and all content syncs. It was compared with a fresh serial-path 10-run release profile using the same 100-file, 4 KiB mixed corpus, four revisions, ten edited files per revision, two Worklooms, and pre-reading before each timed pair. Cache residency remained uncontrolled. Raw reports are `/tmp/patchwork-include-serial-10-20261018.json` and `/tmp/patchwork-include-parallel-shards-10-20261018.json`.

| Initial include measure | Serial shard sync | Parallel shard sync |
| --- | ---: | ---: |
| Patchwork median wall time | 355.65 ms | 378.64 ms |
| Patchwork median child CPU | 54.08 ms | 134.08 ms |
| Patchwork median peak RSS | 3,704 KiB | 3,808 KiB |

The parallel variant did not improve the Patchwork result and raised child CPU; independent Git medians also varied sharply (109 ms to 285 ms), confirming substantial host noise. The thresholded variant was removed. Batching publication boundaries remains the more promising direction, but it must preserve fast Workloom materialization and prove crash recovery before adoption.

## Warm-pass three-run alternating-order refresh

The harness creates fresh repository pairs per trial, alternates which tool runs first, and reads all regular files in both repositories before each measured command pair using a 1 MiB buffer. This attempts a warm-cache baseline; page-cache eviction and residency remain uncontrolled. Three sequential trials per profile were collected on 2026-10-18, macOS 26.6.2 arm64, using 50 generated 64 KiB files, four later revisions, ten edited files per revision, and two Worklooms/workspaces. Trial order was Git-first, Patchwork-first, Git-first. Raw reports are `/tmp/patchwork-efficiency-warm-{text,binary,mixed}-20261018.json`.

| Profile | Primary logical bytes, Patchwork / Git | Initial include/add, Patchwork / Git | Later record, Patchwork / Git | Workloom/workspace creation, Patchwork / Git | Status, Patchwork / Git | Status peak RSS, Patchwork / Git |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Text | 3.56 / 3.39 MB | 0.125 / 0.217 s | 0.254 / 0.118 s | 0.295 / 0.138 s | 0.024 / 0.029 s | 2,896 / 5,408 KiB |
| Binary | 9.45 / 9.24 MB | 0.078 / 0.112 s | 0.124 / 0.049 s | 0.299 / 0.208 s | 0.024 / 0.034 s | 2,912 / 5,456 KiB |
| Mixed | 5.19 / 5.02 MB | 0.127 / 0.223 s | 0.280 / 0.141 s | 0.403 / 0.243 s | 0.024 / 0.027 s | 2,880 / 5,408 KiB |

Primary logical storage was 2.2–5.0% higher for Patchwork; additional Workloom/workspace logical bytes were effectively equal. In these warm-pass trials, initial include was faster, later record was 2.0–2.5 times slower, and Workloom creation was 1.4–2.1 times slower. Status was 1.1–1.4 times faster and used about half the peak RSS; bounded history was 3.7–4.1 times faster. These workload-specific figures do not establish an overall efficiency win. The warm pass improves repeatability but does not control cache residency, and allocated-block estimates do not identify unique physical extents on APFS.

## Current baseline with repository access gate and swatch pruning

On 2026-10-18, the release CLI was measured after adding the shared repository access gate needed to keep swatch pruning from racing with new references. Three alternating-order runs used 100 mixed 4 KiB files, four revisions, and two Worklooms. Raw data is `/tmp/patchwork-small-after-swatch-prune-lock-20261018.json`. Median Patchwork later-record latency was 0.0781 s versus Git's 0.0396 s; Workloom creation was 0.0899 s versus Git's 0.0635 s; status was 0.0155 s versus 0.0230 s; history was 0.0054 s versus 0.0219 s. Patchwork peak RSS remained lower for these operations. Primary logical bytes were 1,074,524 versus 658,607, and aggregate logical bytes were 1,916,002 versus 1,499,011 (27.8% higher for Patchwork); allocated-block estimates were 9.2% lower but do not measure unique physical extents. This short run does not isolate the gate's overhead from run/cache variation; the shared lock's effect on the eight-writer workload needs a paired concurrency measurement. Swatch-prune latency and reclaimed filesystem extents are not measured here.

## Pending-entry ownership transfer

The record and patch-piece-evolution paths now compute the pending-state digest before moving pending entries into the revision pattern. This removes an unnecessary clone of the pending-entry map; the durable journal continues to store the same digest and recovery behavior is unchanged. Five-run release comparisons on 2026-10-18 used 1,000 generated mixed 4 KiB files, two 250-path revisions, one Workloom, and the sample Rust fixture. The old binary ran first, followed by the candidate; filesystem cache residency was not controlled. Raw reports: `/tmp/patchwork-entry-move-before.json` and `/tmp/patchwork-entry-move-after.json`.

| Later record measure | Before ownership transfer | Candidate |
| --- | ---: | ---: |
| Median wall time | 277.04 ms | 277.48 ms |
| Median child CPU | 95.49 ms | 91.42 ms |
| Median peak RSS | 3,992 KiB | 4,032 KiB |

Wall time was unchanged. The apparent CPU reduction is not conclusive: one pre-change outlier raised its median, and after removing that single high sample the baseline median was about 90.49 ms. Peak RSS differed by only 40 KiB and did not show a reduction. Keep the move because it removes a redundant copy from the data flow, but make no speed or memory claim from this run. The sample fixture was included in both sets; later-record latency remains substantially slower than Git in this larger workload.

## Bounded parallel Workloom materialization

Workloom creation now prepares safe parent directories first, then verifies and clones/copies independent individual file swatches through a bounded worker set. Packed swatches and symlinks keep their existing paths. All required copied-file and directory syncs still complete before the staged Workloom is published. A 160-file integration case exercises the parallel path and checks every resulting byte; a process-crash test interrupts one worker mid-file and confirms recovery rebuilds and verifies the complete Workloom with one operation entry.

Five-run release profiles on 2026-10-18 used 1,000 generated mixed 4 KiB files, two 250-path revisions, one Workloom, and the sample Rust fixture. The compared profiles ran sequentially on the same host and filesystem cache state was uncontrolled; these numbers are exploratory. Raw reports: `/tmp/patchwork-entry-move-after.json` (serial materialization), `/tmp/patchwork-workloom-parallel2-after.json`, `/tmp/patchwork-workloom-parallel4-after.json`, and `/tmp/patchwork-workloom-parallel-after.json` (eight workers).

| Materialization strategy | Median wall time | Median child CPU | Median peak RSS |
| --- | ---: | ---: | ---: |
| Serial | 321.5 ms | 176.8 ms | 3,408 KiB |
| Two workers | 222.8 ms | 204.3 ms | 4,832 KiB |
| Four workers | 209.1 ms | 297.2 ms | 5,104 KiB |
| Eight workers | 262.0 ms | 318.2 ms | 5,728 KiB |

Two workers are the current balance: versus serial, median creation wall time fell 30.7%, while child CPU rose 15.5% and peak RSS rose 1,424 KiB. In the same two-worker report, Patchwork created the Workloom in 222.8 ms versus Git's 324.6 ms and used 4,832 KiB versus 5,680 KiB peak RSS; child CPU was 204.3 ms versus 180.6 ms. Four workers were slightly faster but used more CPU and memory, while eight workers regressed wall time as well. Keep the worker cap at two pending concurrent-Workloom and cross-platform measurements; the current benchmark does not establish performance under several simultaneous creators or unique physical-space savings.

## Open-file swatch synchronization trial

The existing swatch batch writes each temporary file, closes it, then reopens it in the bounded sync workers before publication. A candidate retained each file descriptor from write through `sync_all`, removing one open per new swatch while preserving the write-sync-rename-directory-sync order. The candidate was rejected: in sequential 10-run mixed-content profiles on the same host, median later-record wall time increased from 84.13 ms to 120.24 ms and child CPU from 19.11 ms to 23.95 ms; peak RSS changed from 2,944 KiB to 2,912 KiB. Git's later-record median also rose from 45.43 ms to 61.09 ms between the two sets, showing substantial run-to-run variation. The Patchwork/Git ratio moved from 1.85× to 1.97×, so the candidate did not demonstrate a relative gain. The implementation was removed. Reports: `/private/tmp/patchwork-swatch-open-before.json` and `/private/tmp/patchwork-swatch-open-after.json`. These development-binary profiles are exploratory and do not isolate cache or host-load effects.

## Atomic metadata `sync_data` trial

An opt-in candidate used `File::sync_data` instead of `sync_all` for atomic metadata temporary files, while retaining the parent-directory sync after rename. The intent was to avoid flushing file metadata not needed to read the newly published record. Two sequential ten-run release profiles used the same 100 mixed 4 KiB files, six-file Rust fixture, four revisions, ten edited files per revision, and two Worklooms; tool order alternated within each profile. Baseline report: `/tmp/patchwork-efficiency-followup-20261020.json`. Candidate report: `/tmp/patchwork-efficiency-metadata-data-sync-20261020.json`. Page-cache state remains uncontrolled.

| Patchwork operation | `sync_all` wall / CPU | `sync_data` wall / CPU | Median wall change |
| --- | ---: | ---: | ---: |
| Initial record | 69.0 / 15.2 ms | 65.9 / 14.6 ms | −4.5% |
| Later record | 81.1 / 20.8 ms | 80.1 / 20.1 ms | −1.2% |
| Initial include | 120.2 / 38.2 ms | 119.3 / 38.1 ms | −0.8% |
| Later include | 55.1 / 8.9 ms | 54.3 / 9.1 ms | −1.4% |
| Workloom creation | 89.0 / 26.0 ms | 88.9 / 25.2 ms | −0.1% |

Peak RSS was effectively unchanged. Git medians also shifted by roughly 1–5% between the two sequential profile sets, comparable to the candidate movements, so this does not isolate a Patchwork benefit. Restore the `sync_all` implementation and do not add a durability setting based on this result. A future optimization should compare candidate variants within alternating paired trials and target the directory/publication stages without weakening crash recovery.

## Precreated swatch shard fan-out

Format markers for newly initialized repositories now record the active swatch shard width. Initialization creates and syncs that full fan-out before publishing the format marker. `SwatchBatch` continues to sync every touched shard, and syncs the collection directory whenever the marker is absent, the active width differs, or a batch creates a missing shard. This lets later batches on fresh repositories skip only the redundant collection-parent sync. Old repositories remain on the conservative path.

Ten alternating-order release runs used the same 100 mixed 4 KiB files, six-file Rust fixture, four revisions, ten edited files per revision, and two Worklooms. The before profile is `/tmp/patchwork-efficiency-followup-20261020.json`; the candidate is `/tmp/patchwork-efficiency-shard-fsync-20261020.json`. These are separate sequential profile sets, not within-pair variant trials; cache state remains uncontrolled.

| Patchwork operation | Before | Candidate | Wall change |
| --- | ---: | ---: | ---: |
| Initial include | 120.2 ms | 116.4 ms | −3.1% |
| Initial record | 69.0 ms | 62.1 ms | −10.0% |
| Later include | 55.1 ms | 53.1 ms | −3.7% |
| Later record | 81.1 ms | 75.6 ms | −6.8% |
| Workloom creation | 89.0 ms | 87.7 ms | −1.5% |

Patchwork child CPU fell by 2–7% on include/record while peak RSS was effectively unchanged in these initial separate profile sets. Git control medians moved between profile sets by +0.4% to +5.2% for matching add/record commands, so this first timing result was provisional; the later alternating comparison below gives stronger evidence. The 100-file storage profile kept the same allocated-block estimate and differed by only 27 B in regular-file logical storage from the added format marker. On a freshly initialized empty repository, an `st_blocks` walk estimated 12,288 B both with all 16 empty shards and with only one; this platform did not charge measurable additional blocks for the precreated fan-out. An integration test confirms traces omit `directory-swatch-singles` for include/record on the precreated layout while still syncing shard directories; a unit test confirms missing-shard and legacy-marker paths retain the parent sync. Validation passes with 72 unit tests, 193 integration tests, strict Clippy, formatting, and the release sample-codebase workflow (45 blocking stitches, advisory workflow, swatch-bundle restore, integrity, and restored-codebase tests). Keep the timing conclusion provisional across filesystems and larger repositories.

### Alternating conservative-sync comparison

The benchmark harness now has an experimental `--sync-swatch-collection` control that restores the conservative collection-directory sync while using the same binary and repository format. Eight single-run profiles alternated conservative and optimized settings (`conservative, optimized, optimized, conservative, optimized, conservative, conservative, optimized`), and alternated which comparison tool ran first. Each profile used 100 mixed 4 KiB files, the six-file Rust fixture, four revisions, ten edited files per revision, and two Worklooms. Raw reports are `/tmp/patchwork-paired-sync-20261020/profile-1.json` through `profile-8.json`.

| Patchwork operation | Conservative sync | Optimized sync | Change |
| --- | ---: | ---: | ---: |
| Initial include | 125.19 ms | 122.18 ms | −2.4% |
| Initial record | 65.25 ms | 66.24 ms | +1.5% |
| Later include | 53.73 ms | 49.54 ms | −7.8% |
| Later record | 77.39 ms | 74.02 ms | −4.4% |
| Workloom creation | 93.85 ms | 86.38 ms | −8.0% |

These medians come from four independent profiles per setting; repeated revision measurements within each profile are not independent samples. CPU and peak RSS were effectively flat, and measured logical and allocated storage were identical. The mixed-corpus latency signal initially looked encouraging for include, but the multi-corpus follow-up below finds no consistent include improvement and only small, noisy record and Workloom changes. Separate traced runs confirm the implementation detail: optimized include/record skips only the redundant `directory-swatch-singles` sync, while retaining the touched-shard sync; conservative mode performs that collection sync. Do not claim broad performance improvement from this sample. The candidate remains on the provisional path because it preserves the durability invariant and costs no measurable space on this APFS sample; larger repositories, other filesystems, and independent paired host runs remain necessary.

### Text, binary, and mixed corpus follow-up

To check corpus sensitivity, 24 additional one-run profiles used the same eight-profile alternating order for each of text, binary, and mixed 100-file corpora. The workload retained 4 KiB files, four revisions, ten edited files per revision, the six-file Rust fixture, and two Worklooms. Raw reports are `/tmp/patchwork-sync-corpus-20261020/{text,binary,mixed}-1.json` through `-8.json`.

| Corpus | Later include, conservative → optimized | Later record, conservative → optimized | Logical/allocated bytes |
| --- | ---: | ---: | --- |
| Text | 55.41 → 56.34 ms (+1.7%) | 78.44 → 76.08 ms (−3.0%) | Identical |
| Binary | 49.46 → 48.62 ms (−1.7%) | 84.71 → 77.80 ms (−8.2%) | Identical |
| Mixed | 53.38 → 52.91 ms (−0.9%) | 77.59 → 76.09 ms (−1.9%) | Identical |

Later-include CPU and RSS were effectively flat in all three corpora; later-record CPU was flat except for a modest binary-profile reduction. Git control timings confirm host noise: initial-record medians shifted by +18% in the text set and −16% in the binary set, while later-record controls stayed within 1%. Treat the small later-operation timing deltas as inconclusive. The measurements do support that the optimization is content-independent, adds no measurable storage on this filesystem, and removes one redundant collection sync while preserving touched-shard durability. Keep it as a durability-preserving sync reduction, not as a claimed performance win, until repeated paired host and filesystem measurements establish a reliable latency effect.

## Multi-file weave batching

`compare_weave.py --files 2` repeats the same large source file under two paths, applies independent edits to both, then verifies byte-identical results from Git and Patchwork. The Patchwork apply path now computes clean text weaves once, stages all resulting large swatches in one bounded packed batch, and publishes that batch only after conflict choices validate. Unresolved conflicts discard the staged batch. Workloom capture similarly batches large file swatches, reducing pack and map transactions from one per file to one per logical capture or weave.

Two sequential ten-run profiles on 2026-10-20 used two 598 KB source files and eight edit markers per history. Before removing duplicate weave calculation, Patchwork/Git medians were 157.81/88.99 ms wall time, 83.86/60.04 ms child CPU, and 12,768/14,496 KiB peak RSS. The later profile measured 139.61/93.58 ms wall time, 64.20/63.46 ms CPU, and 12,512/14,496 KiB RSS. Both verified identical output bytes. The profiles used slightly different input sizes and were run sequentially with uncontrolled cache state; treat the difference between profile sets as directional only. In the latest profile Patchwork remains 1.52x slower by wall time, is effectively even on child CPU, and uses 0.86x peak RSS. Raw reports: `/tmp/patchwork-weave-batch-two-files-20261020.json` and `/tmp/patchwork-weave-batched-two-files-20261020.json`. This is not evidence of an overall efficiency win; larger multi-file and concurrent-thread workloads remain to be measured.

## Full default workload refresh (2026-10-20)

Three fresh release runs used the harness defaults: 500 generated 4 KiB mixed files, the six-file Rust fixture, eight full-rewrite revisions touching ten files each, and eight isolated Worklooms. Tool order alternated, files were pre-read before matched command pairs, and Git storage was measured after `git gc`. The report is `/tmp/patchwork-default-refresh-20261020.json` on the measurement host (macOS 26.6.2 arm64). Cache residency remains uncontrolled, and allocated-block estimates do not report unique APFS extents.

| Operation | Git median wall / CPU / peak RSS | Patchwork median wall / CPU / peak RSS | Patchwork/Git wall ratio |
| --- | ---: | ---: | ---: |
| Initial include / add | 423.7 ms / 302.3 ms / 5,520 KiB | 375.1 ms / 152.2 ms / 8,016 KiB | 0.89× |
| Initial record | 48.2 ms / 30.3 ms / 5,680 KiB | 134.0 ms / 44.4 ms / 5,664 KiB | 2.78× |
| Later include / add (10 paths) | 31.7 ms / 22.3 ms / 5,376 KiB | 62.4 ms / 9.7 ms / 3,256 KiB | 1.97× |
| Later record | 47.6 ms / 29.4 ms / 6,048 KiB | 185.8 ms / 73.2 ms / 5,376 KiB | 3.90× |
| Status | 27.3 ms / 18.0 ms / 5,520 KiB | 33.8 ms / 37.8 ms / 3,968 KiB | 1.24× |
| History | 29.3 ms / 17.9 ms / 5,072 KiB | 7.6 ms / 3.9 ms / 2,512 KiB | 0.26× |
| Workspace / Workloom creation | 195.8 ms / 104.6 ms / 5,616 KiB | 151.4 ms / 104.8 ms / 4,256 KiB | 0.77× |

Storage totals were 3.17 MB Git versus 4.90 MB Patchwork for the primary repository (+54.7%); the eight additional workspaces were nearly equal at 16.47 MB versus 16.48 MB. Aggregate logical storage was 19.64 MB versus 21.38 MB (+8.8%); aggregate allocated-block estimates were 20.12 MB versus 21.88 MB (+8.8%). Initial include and history were favorable on this profile, and Workloom creation used similar CPU with lower peak RSS. Later include, record, and status were slower; later record was the clearest latency/CPU bottleneck. Patchwork does not meet the broad disk, CPU, or latency goal on this workload, despite lower memory for most operations. Treat this as a measured default-workload refresh, not a stable product claim: there are only three independent repository runs, cache state is uncontrolled, and physical shared extents are unknown. Prioritize record publication latency and status scanning, then repeat a paired profile after changes.

### Rejected batched swatch-verification candidate

A candidate reused open pack files and a zstd decompressor while verifying every swatch referenced by a pattern. This preserved full content-hash verification, but a three-run full-default comparison did not show a gain: Patchwork later-record medians moved from 185.8 ms wall / 73.2 ms CPU / 5,376 KiB RSS to 189.7 ms / 76.3 ms / 5,456 KiB; the Git control moved from 47.6 ms to 45.0 ms. The Patchwork/Git wall ratio shifted from 3.90× to 4.21×. These are separate three-run profile sets with uncontrolled cache state, so they do not prove a regression, but they provide no evidence that the extra batching complexity helps. The candidate was removed. Reports: `/tmp/patchwork-default-refresh-20261020.json` and `/tmp/patchwork-default-batched-verify-20261020.json`.

### Record metadata reuse experiment (2026-10-20)

The default 500-file profile was repeated for three alternating-order release runs after changing ordinary `record` and patch-piece evolution to reuse the already-verified immutable revision/pattern metadata. Before recording, Patchwork still checks every referenced swatch's map entry, kind, and backing-file presence. It does not rehash every unchanged file swatch on every record; explicit `verify`, materialization paths, and configured checks retain full content verification. A focused regression test confirms that missing referenced swatches prevent recording and leave pending edits intact, while unrelated record work does not mask corruption from explicit `verify`.

| Operation | Prior Patchwork median | Candidate Patchwork median | Candidate Git median | Candidate wall ratio | Candidate child CPU ratio | Candidate peak RSS ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Later record | 185.8 ms / 73.2 ms CPU | 72.3 ms / 18.3 ms CPU | 57.2 ms / 34.4 ms CPU | 1.26× | 0.53× | 0.88× |
| Later include | 62.4 ms / 9.7 ms CPU | 62.2 ms / 11.0 ms CPU | — | — | — | — |
| Status | 33.8 ms / 37.8 ms CPU | 38.2 ms / 43.6 ms CPU | 38.2 ms / 24.1 ms CPU | 1.00× | 1.81× | 0.73× |

This separate-run comparison has uncontrolled cache residency and a slower Git timing control, so the relative wall ratio is directional. The candidate reduced Patchwork's median record wall time by 61% and CPU by 75% against the prior profile; peak RSS changed little. The primary logical storage remained 4,897,225 B versus Git's 3,166,243 B (54.7% higher), and aggregate logical storage remained 21,376,793 B versus 19,639,611 B (8.8% higher); allocation estimates were 21,880,832 B versus 20,115,456 B (8.8% higher). The change trades repeated integrity hashing for immutable-reference validation on ordinary record. Full integrity checks remain available through `verify` and occur before configured checks materialize code. Keep this optimization only with that boundary documented and covered by integrity tests. It materially improves the record path but does not meet the overall storage/status efficiency goal. Raw report: `/tmp/patchwork-record-metadata-presence-default-20261020.json`; the earlier five-run small-profile report is `/tmp/patchwork-record-metadata-presence-after-20261020.json`.

### Compressed Workloom observation cache (2026-10-20)

A three-run full-default profile measured the Unix status observation cache on 500 mixed 4 KiB files, eight revisions, and eight Worklooms. The harness now includes an unchanged repeat and a same-size edit followed by status and a repeat. The cache reuses a file's verified swatch identity only while its size, modification and change timestamps, device, inode, and executable bit remain unchanged. It stores compressed derived data in each Workloom's `.patchwork/loom-observations.zst`; `status --fresh` forces a full content read. Corrupt cache bytes are ignored and rebuilt.

| Operation | Git median wall / CPU / peak RSS | Patchwork median wall / CPU / peak RSS | Patchwork / Git wall ratio |
| --- | ---: | ---: | ---: |
| First status, including cache creation | 39.4 ms / 24.3 ms / 5,488 KiB | 53.9 ms / 54.4 ms / 4,912 KiB | 1.37× |
| Unchanged repeat | 43.9 ms / 27.4 ms / 5,472 KiB | 19.5 ms / 16.7 ms / 5,088 KiB | 0.44× |
| Status after one same-size edit | 50.4 ms / 33.6 ms / 5,520 KiB | 38.2 ms / 21.5 ms / 5,504 KiB | 0.76× |
| Repeat after edit | 46.6 ms / 30.9 ms / 5,520 KiB | 23.1 ms / 19.5 ms / 5,088 KiB | 0.50× |

The first status pays to hash tracked content, compress observations, and durably publish the derived map. Repeated status was 56% faster by wall time and 39% lower in child CPU than the prior no-cache default profile, though the runs were separate and host cache/scheduling are uncontrolled. A status immediately after one file edit remained faster than Git in this candidate profile; the repeated check after that edit retained most of the savings. The compressed map added 23,702 logical bytes (0.48%) and 24,576 allocated-block estimate bytes (0.48%) to the primary repository; aggregate logical storage rose by about 0.12%. The Git controls varied materially across runs, so ratios are directional. `status --fresh` is the authoritative full-content path when agents need to bypass metadata reuse. Keep this cache only if a repeated paired profile confirms the benefit and the full test suite passes. Raw report: `/tmp/patchwork-loom-observation-compressed-edits-default-20261020.json`.

### Observation-cache change tracking (2026-10-20)

Status no longer clones its complete observation map before checking files. It tracks changes while applying per-path cache updates and stale-entry pruning, and rewrites the compressed map only when a value actually changes. The prior and candidate builds were run separately with the same three-run profile (500 generated 4 KiB mixed files, four revisions, two Worklooms); cache residency and process scheduling remain uncontrolled.

| Operation | Prior median wall / CPU / peak RSS | Candidate median wall / CPU / peak RSS |
| --- | ---: | ---: |
| First status | 35.41 ms / 31.88 ms / 4,960 KiB | 42.45 ms / 32.36 ms / 5,024 KiB |
| Unchanged repeat | 13.20 ms / 10.80 ms / 5,168 KiB | 12.19 ms / 9.97 ms / 4,960 KiB |
| Status after edit | 21.88 ms / 10.92 ms / 5,552 KiB | 23.45 ms / 10.87 ms / 5,440 KiB |
| Repeat after edit | 12.60 ms / 10.31 ms / 5,152 KiB | 12.29 ms / 10.30 ms / 4,928 KiB |

This did not show a stable wall-time improvement. It removes a full map clone and full-map equality pass from each call, so retain the simpler change-tracking implementation, but do not treat these timing differences as an efficiency win. The focused status-cache regression test and complete Rust/sample workflows are the correctness gates. Raw reports: `/private/tmp/patchwork-status-observation-copy-before.json` and `/private/tmp/patchwork-status-observation-copy-after.json`.

### Format 12 single-swatch compression policy (2026-10-20)

The candidate stores 16–64 KiB file and symlink swatches in a versioned Zstandard envelope only when it saves at least 4 KiB. Its environment switch is experimental and defaults off. Three independent alternating-order runs compared 200 mixed 32 KiB files, four revisions, and three Worklooms. The JSON records the policy setting and worker cap. Raw reports:

- Default raw writes: `/private/tmp/patchwork-format12-default-200x32k-mixed.json`
- Compression enabled: `/private/tmp/patchwork-format12-compression-on-200x32k-mixed.json`
- Compression enabled with four materialization workers: `/private/tmp/patchwork-format12-compression-on-workers4-200x32k-mixed.json`

| Store policy | Primary logical bytes | Aggregate logical bytes | Aggregate allocated-block estimate | Workloom creation median | Child CPU | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Packed Git | 8,603,456 | 28,297,769 | 28,553,216 | 102.9 ms | 56.8 ms | 5,552 KiB |
| Patchwork, raw default | 14,370,350 | 34,066,988 | 34,324,480 | 108.5 ms | 58.8 ms | 3,840 KiB |
| Patchwork, compression on, two workers | 8,683,905 | 28,380,543 | 29,335,552 | 285.5 ms | 73.2 ms | 4,240 KiB |
| Patchwork, compression on, four workers | 8,683,901 | 28,380,539 | 29,335,552 | 302.2 ms | 81.4 ms | 4,592 KiB |

On this workload compression lowered aggregate logical storage 16.7% and allocated-block estimates 14.5% relative to Patchwork's raw default, bringing storage close to packed Git. It increased Workloom creation wall time 2.6× and child CPU about 24%; four workers did not improve latency. The policy therefore remains opt-in. Default mode preserves the fast copy-on-write materialization path but leaves a substantial storage gap. Compression of these content units helps the primary store, while each Workloom still needs fully materialized bytes. The 16 KiB source-size and 4 KiB savings limits are candidate thresholds, not cross-platform guarantees: allocation sizes differ by filesystem, and this suite does not measure unique copy-on-write extents, energy, transfer, or remote replication. A future design should reduce storage without requiring every Workloom creation to inflate and durably write each compressed file before the optimization can become default.

An extension attempted to reuse matching compressed individual swatches from the current source Workloom, after hashing the source bytes against the canonical file ID. A five-run comparison on 50 text files of 32 KiB, three revisions, two Worklooms, with compression enabled measured prior/candidate Workloom creation at 192.2/199.9 ms median, 28.8/36.3 ms child CPU, and 3,728/3,904 KiB peak RSS; p95 was 549/654 ms. Aggregate storage was effectively unchanged. The separate batches also shifted Git controls, so this does not establish a stable regression, but it shows no benefit to justify an extra code path. The extension was removed; compressed singles use the existing verified decode/materialize path. Raw reports: `/private/tmp/patchwork-compressed-source-reuse-previous-code.json` and `/private/tmp/patchwork-compressed-source-reuse-on.json`.

The earlier 500-file mixed 4 KiB trial used a 32-byte savings floor and compressed most text swatches. Its `swatches/singles/` collection measured 870,699 logical bytes but 2,658,304 allocated-block-estimate bytes; 4 KiB files still occupied one block each, so the smaller logical payload did not yield a physical allocation win. This report is `/private/tmp/patchwork-format12-compression-500-mixed.json`. That result motivated the 16 KiB source-size and 4 KiB minimum-savings filters.

### Sample-backed 10-run baseline with p95 reporting (2026-10-20)

Ten fresh release trials used 100 generated mixed 4 KiB files, the six-file sample Rust crate, four full-rewrite revisions touching ten generated files each, and two Worklooms. Command order alternated, each repository was pre-read before measured pairs, and Git storage was packed after timing. Raw report: `/private/tmp/patchwork-current-sample-10run.json`.

| Operation | Median Patchwork/Git wall | Nearest-rank p95 Patchwork/Git wall | Median Patchwork/Git child CPU | Median Patchwork/Git peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Initial include / add | 1.57× | 1.42× | 0.50× | 0.84× |
| Later include / add (10 paths) | 1.51× | 1.05× | 0.44× | 0.61× |
| Later record | 1.33× | 0.77× | 0.37× | 0.85× |
| First status | 1.09× | 0.62× | 0.58× | 0.73× |
| Unchanged repeated status | 0.35× | 0.17× | 0.34× | 0.71× |
| History | 0.29× | 0.09× | 0.26× | 0.49× |
| Workloom creation | 1.32× | 0.86× | 0.64× | 0.63× |

Primary repository logical bytes were 1.75× Git (+75.4%) and allocated-block estimates 1.59× (+58.6%). The two additional Worklooms were near parity: 1.002× logical bytes and 1.028× allocated-block estimates. In the final trial's breakdown, Patchwork's individual swatch files used 611.6 KiB and its complete swatch store 673.2 KiB; Git's packed history used 172.4 KiB. The working files were byte-for-byte equal. This locates the primary gap in retained content representation, although the single-swatch totals include current and historical content and do not by themselves show which representation change will preserve fast Workloom creation. The p95 of ten samples is the maximum, and the host page cache remains uncontrolled; these ratios identify the next work, not a stable guarantee. The current profile points to durable write latency for include/record and version storage in the primary repository, while repeated status and history are not leading bottlenecks. Patchwork still misses the overall space and median write-latency targets.

### Experimental small-file fragments (2026-10-20)

The opt-in `--small-file-fragments` profile applies 1 KiB minimum / 2 KiB target / 4 KiB maximum content-defined fragments to file swatches from 4 KiB up to (but not including) the normal 64 KiB individual-swatch threshold. The benchmark uses five fresh repositories per profile, 100 mixed 4 KiB files, four revisions, ten sparse-edited files per revision, the six-file Rust fixture, and two Worklooms. Raw reports:

- Default layout: `/private/tmp/patchwork-small-fragment-coarse-default-final-5run-20261020.json`
- Small fragments: `/private/tmp/patchwork-small-fragment-coarse-enabled-final-5run-20261020.json`

| Profile | Primary logical bytes | Primary allocated-block estimate | Workloom creation median | Child CPU | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Current layout | 1,143,969 | 1,286,144 | 90.4 ms | 26.9 ms | 3,576 KiB |
| Small-file fragments | 1,023,365 | 1,208,320 | 248.7 ms | 51.3 ms | 5,656 KiB |

The coarse profile cut primary logical storage 10.5% and allocated-block estimates 6.1% versus the current Patchwork layout, but Workloom creation was 2.75× slower, child CPU 1.91× higher, and peak RSS 1.58× higher. Primary storage still exceeded the Git control by 67.2% logical and 56.9% allocated-block estimate. A finer 512-byte target increased both primary storage and Workloom cost; five full-rewrite trials also increased primary storage 6.0%. Keep this as an opt-in experiment only. It is not a default improvement, and the sparse-edit result does not establish benefits for other file sizes or workloads. Cache state is uncontrolled, allocated-block estimates are not unique physical extents, and only this macOS host was measured. The full all-features suite passed with 97 unit and 205 integration/recovery tests. The `smoke_sample_codebase.py --small-file-fragments` workflow passed 45 blocking stitches, Workloom operations, swatch-bundle restore, thread exchange and verification, and offline tests in restored and received sample projects. That smoke found that receiving a second valid representation could make full verification consult the wrong duplicate; verification now reconstructs each fragment-list entry from its containing pack, with a focused regression test.

### Verified source reuse during Workloom creation (2026-10-20)

When a requested file is represented by packed or fragmented swatches rather than an individual swatch, Workloom creation may clone the matching file from the current source Workloom. It hashes the candidate against the requested whole-file identity before accepting it; missing, changed, unsafe, or unreadable candidates fall back to verified swatch reconstruction. Candidate paths must remain inside the canonical source Workloom. This keeps the canonical swatch identity and packed fallback authoritative while avoiding swatch reconstruction for unchanged files. Source reuse uses up to eight workers by default; ordinary individual-swatch materialization remains capped at two. Set `PATCHWORK_EXPERIMENTAL_LOOM_SOURCE_REUSE=off` to disable the fast path; the benchmark CLI exposes this as `--loom-source-reuse off`. The benchmark metadata reports both the reuse setting and worker bounds.

Five alternating release trials on the same 100-file sparse-edit profile measured Workloom creation at 142.7 ms median, 59.8 ms child CPU, and 4,080 KiB peak RSS with small-file fragments and source reuse. The earlier small-fragment-only run measured 248.7 ms, 51.3 ms CPU, and 5,656 KiB RSS. Reuse therefore improved wall time and RSS relative to fragment reconstruction but used more CPU in this comparison. It remained slower than the non-fragmented baseline (90.4 ms, 26.9 ms CPU, 3,576 KiB RSS). Primary logical storage was 1,023,522 bytes, still 67.2% above packed Git; additional Workloom storage was near parity. Raw report: `/private/tmp/patchwork-small-fragment-source-reuse-default-5run-20261020.json`. Keep small-file fragments opt-in; evaluate source reuse separately against a controlled no-reuse variant and broader cross-platform workloads.

A ten-run A/B comparison used 20 mixed 256 KiB files, three revisions, two sparse edits per revision, and two Worklooms. The two settings were measured in separate fresh-repository batches, with the first-tool order counterbalanced. Source reuse on/off measured median Workloom creation at 282.9/304.5 ms, p95 at 467.4/414.7 ms, child CPU at 32.7/30.4 ms, and peak RSS at 3,808/5,328 KiB. The Patchwork median improved 7.1% with reuse, while child CPU rose 7.6%, peak RSS fell 28.5%, and p95 worsened; the Git control medians also shifted (92.3 ms in the reuse-on batch, 81.2 ms in reuse-off). Patchwork took 3.1× the Git median in the reuse-on batch and 3.75× in reuse-off. Storage was unchanged between settings. This is a mixed result, with separate-batch/cache limits and no cross-platform data; it supports the bounded-memory tradeoff but not a general latency win. Raw reports: `/private/tmp/patchwork-packed-source-reuse-on-10run-20261020.json` and `/private/tmp/patchwork-packed-source-reuse-off-10run-20261020.json`. The implementation also has regression coverage for source mismatch fallback and directory-symlink escape in addition to successful verified reuse.

### Rejected data-only swatch payload sync (2026-10-21)

The initial-include durability trace showed per-file swatch payload syncs as a substantial cost. I compared `sync_all()` with `sync_data()` only for newly written immutable swatch payload files; atomic metadata writes, directory syncs, publication order, and recovery barriers were unchanged. The first ten-pair 100-file profile favored data-only sync (paired median initial-include wall ratio 0.863× and child-CPU ratio 0.937×), with essentially unchanged memory. That apparent gain did not carry to the larger workload.

Ten fresh paired release profiles used 500 mixed 4 KiB files, four revisions, ten sparse-edited files per revision, two Worklooms, and alternating build/tool order. Outputs, integrity checks, and storage measurements were produced by the same comparison harness. For initial include, the paired median candidate/baseline ratios were 1.05× wall, 0.935× child CPU, and 0.994× peak RSS; individual wall ratios ranged from 0.66× to 2.33×. Per-build median wall times were 685 ms (`sync_all`) and 720 ms (`sync_data`). Later include and record paired wall ratios were 0.922× and 0.931×, but their paired CPU ratios were 0.993× and 0.994×; Workloom creation was effectively flat (1.006× wall, 1.038× CPU, 1.003× RSS). Storage differed by less than 1 KiB between variants. Host I/O latency varied substantially, including multi-second outliers, so these small later-operation differences are not attributable to the payload sync call.

The candidate was removed: across the 500-file workload it does not establish a reliable improvement in the operation it targets, and its smaller-profile gain is workload-specific. Retain `sync_all()` for newly written swatch payloads. The test and recovery guarantees remain unchanged. Raw ten-pair reports are `/private/tmp/patchwork-swatch-sync-500-10pair-<pair>-<all|data>.json`; five-pair exploratory reports are `/private/tmp/patchwork-swatch-sync-500-<pair>-<all|data>.json`; the first 100-file results and summary are `/private/tmp/patchwork-swatch-sync-<pair>-<all|data>.json` and `/private/tmp/patchwork-swatch-sync-10pair-summary.json`. These remain single-host exploratory profiles, not a cross-platform conclusion.

### Swatch sync worker-cap sweep (2026-10-21)

The existing sync pool defaults to at most eight workers. A sequential three-run sweep on the same 500-file corpus measured initial-include medians of 2,242 ms at one worker, 635 ms at two, 448 ms at four, 516 ms at eight, 540 ms at sixteen, and 606 ms at thirty-two. The sequence ran in ascending worker count, so cache warm-up and host load are confounded with the setting; it suggests that extreme concurrency is not useful but does not establish four as a better default.

A first counterbalanced four-versus-eight follow-up completed only three pairs before the filesystem returned `disk I/O error` during a record. The paired wall ratios (four/eight workers) were 1.24×, 9.38×, and 0.45×, with the middle pair containing a multi-second four-worker outlier. The run was stopped after confirming the host volume had only 141 MiB free and reported 100% capacity; the failure was environmental, not attributed to a worker setting. After the volume recovered, a fresh five-pair counterbalanced run completed all ten profiles. Four workers were slower in four of five pairs: paired median four/eight ratios were 1.423× wall, 1.047× child CPU, and 0.998× peak RSS. Wall ratios ranged from 0.821× to 2.762×, confirming noisy host I/O and no four-worker advantage. Keep the existing eight-worker cap; do not add adaptive concurrency based on this profile. Raw reports are `/private/tmp/patchwork-swatch-sync-workers-<count>-500x4k-3run-20261021.json`, `/private/tmp/patchwork-swatch-sync-workers-paired-<pair>-<count>-500x4k.json`, and `/private/tmp/patchwork-swatch-sync-workers-balanced-<pair>-<count>-500x4k.json`.


### Large-file Workloom observation reuse (2026-10-21)

The existing source-file reuse path cloned or copied files from the current Workloom and then hashed the destination to confirm its whole-file swatch identity. A temporary candidate reused the source Workloom's already verified observation when its stable file stamp and expected swatch identity matched, then rechecked the source stamp after cloning. Five paired release profiles compared the current full-hash behavior with the candidate on four 8 MiB text files, two sparse-edit revisions, and two Worklooms; each pair used fresh repositories, primed status observations before Workloom creation, alternated which binary ran first, and passed the benchmark's content/integrity checks. Raw JSON: `/private/tmp/patchwork-loom-observation-reuse-4x8m-pair1-<baseline|cache>.json` through `pair3`, then `/private/tmp/patchwork-loom-observation-reuse-4x8m/pair{4,5}-<baseline|cache>.json`.

| Pair | Candidate/baseline wall | Candidate/baseline child CPU | Candidate/baseline peak RSS |
| --- | ---: | ---: | ---: |
| 1 | 0.947× | 0.150× | 1.066× |
| 2 | 0.728× | 0.111× | 1.061× |
| 3 | 1.035× | 0.184× | 1.068× |
| 4 | 0.229× | 0.150× | 1.125× |
| 5 | 0.705× | 0.099× | 1.066× |
| Paired median | 0.728× | 0.150× | 1.066× |

The paired CPU result consistently indicates that avoiding a second full read/hash matters for large packed files. Wall time is less conclusive: one pair was essentially flat, and the unusually large gain in pair four coincided with a baseline outlier. Peak RSS rose by about 6.6% at the paired median, while content storage did not change. A separate small-file profile showed no value when observations were loaded without any source files needing reuse, so the production implementation loads observations lazily and only skips destination hashing for matching files at least 1 MiB. It validates the source stamp before and after cloning, the cached swatch ID, and executable state; if any check fails, it retains the full-hash validation and normal swatch fallback. Platforms without a stable supported file stamp use that fallback. This cache is an optimization, never the content authority. Focused regression tests cover a matching large-file observation and a stale observation. The full all-features test suite, strict Clippy, formatting, release build, and sample-codebase workflow passed after integration. Keep the optimization, but do not claim a general Workloom latency or memory win until it is measured on more file sizes, filesystems, and platforms.


### Swatch-bundle path-count and inventory memory (2026-10-21)

`swatch_bundle_streaming.py` now accepts `--bundle-files` and `--bundle-file-bytes` to create unique untracked project files independently of large payloads. This isolates the bundle entry-count path from fragment, swatch, and large-payload behavior; after restore, the harness checks a spread sample of up to 64 probe files byte-for-byte; Patchwork verifies the complete bundle and earlier full 50,000-file runs compared every restored probe. A 5,000-file 32-byte probe produced 5,064 verified entries, 5,069 bundle files including the manifest, and 4,116,216 logical bundle bytes. A follow-up 10,000-file probe produced 10,064 verified entries, 10,069 bundle files, and 5,381,216 logical bytes. The one-run 10,000-file measurements were create 99.34 s / 5.41 s child CPU / 16,432 KiB peak RSS, verify 1.50 s / 0.67 s / 9,184 KiB, and restore 6.75 s / 3.40 s / 10,048 KiB. The create cost is substantial at this count; verify and restore memory remain modest on this host, but these single-run numbers do not establish a memory bound or latency target. Run with `--large-files 0 --bundle-files 10000 --bundle-file-bytes 32`; raw report: `/private/tmp/patchwork-swatch-bundle-10000-vector-inventory.json`.

Create copies, source-snapshot revalidation, verification checksums, and restore extraction now process independent entries through the same bounded worker pool. It defaults to up to eight workers for 32 or more entries; `PATCHWORK_SWATCH_BUNDLE_WORKERS=1..8` sets the per-process cap. Verification performs one inventory traversal that records path type and executable state, compares the complete sorted manifest inventory, then checks independent payload digests in parallel. Create still revalidates the source snapshot and fully verifies the staged bundle before publication. Restore still verifies the bundle before parallel extraction and verifies the restored repository afterward. The cap bounds worker memory, and the checksum format and on-disk manifest remain unchanged.

The earlier 10,000-file profile found parallel create much faster: two 8-worker runs took 5.63/5.72 s at 26,256/26,400 KiB RSS versus a prior sequential create at 99.34 s and 16,432 KiB. Two 2-worker runs took 51.40/48.49 s at 25,392/19,296 KiB RSS, so eight workers were the better elapsed-time trade on that workload. Parallel verification had regressed in an earlier 10,000-file profile, so the pool was initially limited to copying. A later same-bundle comparison used five alternating one/eight-worker pairs on one immutable 50,069-file bundle. Median verify time was 17.11 s with one worker and 6.79 s with eight; every pair favored eight, and the median paired one/eight wall ratio was 2.82×. Median peak RSS was 32,096/32,672 KiB, a 576 KiB increase; CPU time rose with concurrency. This same-bundle evidence supports bounded parallel verification. An earlier unpaired comparison suggested 14×, but separate-run cache and host state were uncontrolled, so that figure is withdrawn. A follow-up with source-snapshot revalidation in the pool measured create at 40.95 s / 20.81 s CPU / 74,944 KiB RSS, verify at 13.06 s / 4.04 s CPU / 32,688 KiB RSS, and restore at 13.27 s / 16.28 s CPU / 36,464 KiB RSS; another run measured create at 45.97 s, so no stable create-time gain is claimed. Other 50,000-file runs varied substantially, especially create and restore; the paired verification comparison is the stronger evidence. Bundle size was 15,501,216 logical bytes across 50,069 files. Full checksum verification passed, and one earlier run compared all 50,000 restored probes byte-for-byte; the current harness spreads 64 post-restore comparisons to reduce redundant validation time. Filesystem cache state is uncontrolled and these are single-host results. Raw reports: `/private/tmp/patchwork-swatch-bundle-10000-parallel-candidate.json`, `/private/tmp/patchwork-swatch-bundle-10000-parallel-8-repeat.json`, `/private/tmp/patchwork-swatch-bundle-10000-parallel-4.json`, `/private/tmp/patchwork-swatch-bundle-10000-parallel-2.json`, `/private/tmp/patchwork-swatch-bundle-10000-parallel-2-repeat.json`, `/private/tmp/patchwork-swatch-bundle-10000-parallel-baseline.json`, `/private/tmp/patchwork-swatch-bundle-50000-single-inventory.json`, and `/private/tmp/patchwork-swatch-bundle-50000-parallel-verify.json`, `/private/tmp/patchwork-swatch-bundle-50000-parallel-source-check.json`, `/private/tmp/patchwork-swatch-bundle-50000-paired-verify.json`, and `/private/tmp/patchwork-swatch-bundle-50000-paired-verify-5.json`.

A separate four-by-32-MiB payload profile showed no large-file regression: create 1.182 s / 0.975 s CPU / 5,760 KiB RSS, verify 0.393 s / 0.332 s / 5,344 KiB, and restore 0.415 s / 0.318 s / 4,816 KiB. Its 137,069,860-byte bundle is effectively the same size as earlier runs. This large-payload run is consistent with the previous sequential medians, but one run is not enough to claim an improvement. Raw report: `/private/tmp/patchwork-swatch-bundle-4x32m-parallel.json`.

The inventory implementation now sorts a vector of discovered paths and compares it to borrowed paths from the manifest instead of building duplicate B-tree path sets. Source-snapshot inventory uses the same approach. Content digests, source-file digest comparison, symlink and path validation, complete missing/extra detection, and the final full bundle/repository verification remain. Mismatch diagnostics report total counts and at most five example paths on each side. The on-disk manifest stays at version 2.

One same-workload release run against the pre-change build and the new build measured:

| Operation | Prior peak RSS | New peak RSS | Prior wall | New wall | Prior child CPU | New child CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Create | 10,960 KiB | 10,752 KiB | 38.51 s | 48.80 s | 2.67 s | 3.05 s |
| Verify | 8,048 KiB | 7,472 KiB | 1.19 s | 0.86 s | 0.45 s | 0.40 s |
| Restore | 8,128 KiB | 7,776 KiB | 3.04 s | 4.77 s | 1.57 s | 2.16 s |

This single run suggests a modest auxiliary-memory reduction, strongest in verification, but does not show a consistent latency improvement. The result is exploratory, from one macOS arm64 host with uncontrolled filesystem cache state. The manifest and sorted inventory vectors still require memory proportional to path count; this change does not establish large-repository memory bounds.

A separate copy-and-hash candidate replaced `fs::copy` plus a destination digest pass with a custom buffered copy that hashed source bytes as they were written. Three paired runs on the same 5,000-file profile had candidate/baseline create wall ratios of 1.186×, 0.588×, and 1.397×; child CPU ratios were 1.355×, 0.755×, and 1.010×. The paired medians (1.186× wall, 1.010× CPU) did not justify the custom copy path; it was removed, retaining the existing portable copy semantics. Raw paired results are `/private/tmp/patchwork-swatch-bundle-5000-paired/pair{1,2,3}-<baseline|candidate>.json`; inventory before/after reports are `/private/tmp/patchwork-swatch-bundle-5000-btree-inventory.json` and `/private/tmp/patchwork-swatch-bundle-5000-vector-inventory.json`. The all-features suite and sample-codebase workflow passed after the inventory change, including 45 blocking stitches, swatch-bundle restore, thread exchange, integrity verification, and offline tests in restored and received projects.

### Current paired default-workload refresh (2026-10-21)

Three alternating-order release runs used 500 generated mixed 4 KiB files, eight revisions touching ten files each, eight Worklooms, and the six-file Rust fixture. Before each matched command pair, the harness read both repositories to attempt a warm-cache baseline. Raw report: `/private/tmp/patchwork-current-after-ignore-500x4k-3run.json`.

| Operation | Patchwork/Git median wall | Patchwork/Git median child CPU | Patchwork/Git median peak RSS |
| --- | ---: | ---: | ---: |
| Later record (24 operations per tool) | 0.83× (102.3 / 122.6 ms) | 0.48× (32.3 / 67.7 ms) | 5,296 / 6,120 KiB |
| First status | 1.23× (99.1 / 80.6 ms) | 1.55× (71.0 / 45.9 ms) | 5,040 / 5,520 KiB |
| Unchanged repeated status | 0.38× (31.3 / 82.7 ms) | 0.52× (23.1 / 44.3 ms) | 4,896 / 5,536 KiB |
| History | 0.24× (17.9 / 75.9 ms) | 0.21× (8.9 / 42.0 ms) | 2,528 / 5,104 KiB |

The first-status median remains a candidate for work, while cached repeated status and record are faster in this profile. The p95s contain large outliers (including 1.36 s for Patchwork revision include and 0.47 s for record), so these three repository trials do not establish stable tail latency or a universal result. Primary logical storage was 4,920,702 B versus 3,166,233 B for Git (+55.4%); aggregate repository-plus-eight-Workloom logical storage was 21,400,270 B versus 19,639,601 B (+9.0%). The broad storage target remains unmet. Use this result to prioritize first-status measurement and storage representation; do not reopen already improved record work based on older snapshots alone. Host cache residency remains uncontrolled.

A follow-up build replaced the first-status worklist's cloned path strings and file entries with borrowed references. A separate three-run refresh measured first status at 39.0 ms for Patchwork and 27.7 ms for Git, versus 99.1 ms and 80.6 ms in the preceding run set; repeated status and unrelated operations also shifted substantially, so those runs were not comparable. We then built otherwise identical old/new binaries from the current source, differing only in owned versus borrowed worklist entries, and ran 30 alternating first-status pairs on fresh copies of the same 500-file recorded Workloom with no observation cache. The median paired borrowed/owned wall ratio was 1.027× and the candidate won 14/30 pairs; child CPU ratio was 0.956× with 18/30 wins. Wall-time noise included large outliers, and the 2.7% median paired wall regression does not support keeping the added lifetime complexity for a small CPU change. The borrowed worklist was reverted; the original owned representation remains. Raw paired data: `/private/tmp/patchwork-status-worklist-paired-10.json` and `/private/tmp/patchwork-status-worklist-paired-20-more.json`.

### Include-seeded Workloom observations (2026-10-22)

`include` already reads and hashes regular files to create swatches. It now records a best-effort file observation when the file's metadata stamp remains unchanged across that read. The next `status` can compare the current stamp and reuse the verified swatch ID; if the stamp differs, the cache is absent/corrupt, or `--fresh` is requested, status reads and hashes file contents as before. Observation storage is derived and disposable: writes do not sync, cache failures do not fail include/status, and status rebuilds invalid data. The same cache accelerates Worklooms created by a sequence of includes. This preserves content verification while moving the cold-status hashing cost onto the already-required include read.

Three pre-change alternating-order runs used 500 mixed 4 KiB files, eight sparse-edit revisions, eight Worklooms, and the six-file Rust fixture. First status measured 67.7 ms wall / 57.2 ms CPU for Patchwork versus 52.1 ms / 29.5 ms for Git; unchanged repeated status measured 22.9 ms / 17.4 ms versus 46.5 ms / 28.8 ms. A ten-run refresh with include-seeded observations measured first status at 26.6 ms / 19.3 ms versus Git's 61.4 ms / 31.9 ms; repeated status was 30.9 ms / 21.9 ms versus 81.8 ms / 40.1 ms. This comparison is directional: the pre-change set has only three repositories, and Git timings shifted between sessions. In the exact retained implementation, after changing cache writes to best-effort non-syncing file writes, a fresh three-run profile measured status at 16.1 ms / 12.7 ms versus Git's 31.9 ms / 21.2 ms; repeated status was 14.4 ms / 11.8 ms versus 30.3 ms / 20.1 ms. Status after a sparse edit remained 15.3 ms / 11.9 ms versus Git's 29.5 ms / 19.6 ms. Raw reports are `/private/tmp/patchwork-refresh-500x4k-8r-8l-20261022.json`, `/private/tmp/patchwork-refresh-500x4k-8r-8l-observation-seed-10pair-20261022.json`, and `/private/tmp/patchwork-refresh-500x4k-8r-8l-observation-seed-nondurable-20261022.json`.

The ten-run include-seeded profile's initial include was 756.7 ms versus Git add at 631.1 ms; the three-run retained implementation measured 481.3 ms versus 362.6 ms. Earlier no-seeding runs also varied substantially, so these do not isolate the cache-write cost. The current measurements support a cold-status wall-time improvement, but include remains slower than Git in this workload and the exact end-to-end tradeoff needs a counterbalanced old/new comparison on more than one corpus and platform. Peak status RSS remained bounded around 4.7–5.0 MiB. Primary logical storage was 4.85 MB versus Git's 3.11 MB; repository plus eight Worklooms was 21.33 MB versus 19.58 MB. The broad storage target remains unmet. Full offline all-features tests pass with 106 unit and 209 integration/recovery tests; strict Clippy, formatting, and the final self-hosting smoke pass. That 42-file workflow reported a 128.244 ms median weave preview and 288.711 ms apply while checking clean Worklooms, integrity, formatting, and offline package tests. Do not treat these results as a general performance claim.

### Status worker ceiling sweep (2026-10-22)

Two five-trial sweeps per setting compared the current four-worker ceiling with a temporary eight-worker candidate on fresh 1,000-file, 4 KiB Worklooms. The second sweep reversed the setting order. Each trial made three cached and three forced-fresh status calls in alternating order; the benchmark recorded per-process wall time, CPU, and peak RSS. Combined across ten trials per setting, the median total for three cached calls was 62.35 ms at four workers and 56.54 ms at eight (9.3% lower); median per-process RSS rose from 5,968 to 6,040 KiB. For three forced-fresh calls, median wall time fell from 167.69 to 160.44 ms (4.3% lower), while median RSS rose from 6,208 to 6,544 KiB. These bounded increases support the elapsed-time-first default of up to eight workers. CPU rose modestly, as expected from added parallelism. This is a single-host 1,000-file result; larger path counts and concurrent independent status processes still need aggregate memory measurement. Raw reports: `/private/tmp/patchwork-status-workers-4-5run.json`, `/private/tmp/patchwork-status-workers-8-5run.json`, `/private/tmp/patchwork-status-workers-8-5run-reverse.json`, and `/private/tmp/patchwork-status-workers-4-5run-reverse.json`.

After selecting the eight-worker ceiling, the offline all-features suite passed (110 unit and 226 integration/recovery tests), strict Clippy and formatting passed, and a release `pw` passed `smoke_self_hosting.py` on a fresh 44-file package copy. The workflow verified guarded piece evolution, recoverable exclusion/undo, small and large text weaves, clean status in both Worklooms, native integrity, formatting, and offline tests in the copied package. Median weave preview was 155.398 ms and apply was 333.111 ms. The copied package test runner is capped at two threads because the host's temporary filesystem filled during the default-parallel smoke run; the main package suite still passes at its normal concurrency. This smoke result is specific to the current host and is not a cross-platform claim.

### Eight simultaneous Workloom status calls (2026-10-22)

A single-run spot check prepared eight independent Worklooms from a 1,000-file, 4 KiB repository, warmed each Workloom's observation cache, then launched eight `pw status` processes simultaneously (each with a worker ceiling of eight). Cached status completed in 51.6 ms group wall time with 219.5 ms aggregate child CPU; forced-fresh status completed in 286.4 ms with 962.7 ms aggregate child CPU. The largest individual peak RSS was 6,112 KiB cached and 6,640 KiB fresh. Summing all eight individual process peaks gives conservative upper bounds of 46.7 MiB and 51.2 MiB; this sum is not a direct simultaneous process-group RSS measurement. The profile suggests the bounded per-process workers do not create an enormous memory soak at this scale, while cached status retains a strong wall-time advantage. One run does not establish concurrency tail latency or larger-workload behavior. Raw report: `/private/tmp/patchwork-concurrent-status-8-1000.json`.

### Tracked-only status with many untracked paths (2026-10-22)

The reusable `compare_untracked_status.py` benchmark creates matching fresh Git and Patchwork repositories with one tracked file and 5,000 small untracked files. It runs one warm-up per command, then seven rounds in rotated order; child stdout/stderr are redirected to `/dev/null`, and POSIX `wait4` reports per-process wall time, CPU, and peak RSS. Patchwork is queried through the optional `git` shim; Git uses `/usr/bin/git`. On this macOS arm64 host, median Patchwork tracked-only status was 8.727 ms / 3.683 ms CPU / 2,800 KiB RSS, versus its full status at 38.462 ms / 33.468 ms / 4,592 KiB. Pairwise median wall ratio was 0.226, with all seven runs faster. This is a 77% wall-time and 89% CPU reduction for this fixture; peak RSS was 39% lower. Git tracked-only status measured 33.413 ms / 14.562 ms / 5,296 KiB versus full Git status at 40.012 ms / 15.553 ms / 5,328 KiB, a smaller wall-time gain. Raw samples: `/private/tmp/patchwork-untracked-status-5000-7run-warmup-20261022.json`. These results establish that Patchwork's tracked-only mode skips its untracked traversal and reduces work on this corpus; they are not a cross-platform or general repository-size guarantee. The full offline all-features suite passes with 107 unit and 217 integration/recovery tests after the implementation; strict all-target/all-feature Clippy and formatting pass.
### Small-swatch sync cap refresh on the 500-file workload (2026-10-22)

To prioritize elapsed time for durable include, I reran the full 500-file mixed 4 KiB, eight-revision, eight-Workloom comparison with ten fresh repositories per profile, comparing the current adaptive default (capped at eight), and explicit caps of 16 and 32 workers. The harness alternates Git/Patchwork order, pre-reads both repositories before each timed pair, reports child CPU and peak RSS, and keeps the same sync/durability sequence. Cache residency remains uncontrolled; these are separate 10-run profiles, so treat the comparison as directional rather than a paired old/new result.

| Swatch-sync cap | Initial include median | Initial include CPU / peak RSS | Later include median | Later include CPU / peak RSS | Later-include p95 |
| ---: | ---: | ---: | ---: | ---: | ---: |
| Adaptive default (max 8) | 427.31 ms | 164.31 ms / 8,952 KiB | 60.68 ms | 10.26 ms / 4,944 KiB | 101.99 ms |
| 16 | 374.82 ms | 159.28 ms / 9,000 KiB | 56.33 ms | 10.24 ms / 4,960 KiB | 75.13 ms |
| 32 | 296.37 ms | 167.07 ms / 8,984 KiB | 55.31 ms | 10.36 ms / 4,960 KiB | 82.62 ms |

The 32-worker cap reduced median wall time versus the prior eight-worker maximum by 31% for initial include, with nearly unchanged per-process peak RSS; child CPU was essentially flat. For later include, only ten files are changed, so both explicit 16- and 32-worker caps resolve to at most ten workers (bounded by pending swatches). Their 56.33 ms and 55.31 ms medians are effectively the same; the prior default profile used at most eight workers. A separate three-pair counterbalanced test ran eight concurrent processes, each including 64 small files. Explicit cap 32 lowered median group wall time from 2.78 s to 2.44 s (paired median ratio 0.836×), while child CPU rose from 0.236 s to 0.258 s and the sum of each process peak RSS rose from 43,584 to 43,872 KiB. This RSS sum is a conservative upper bound, not a simultaneous process-group measurement. The result supports making 32 the default per-include ceiling for high-fanout I/O; actual worker count is bounded by both 32 and pending swatches. No sync barrier is removed or weakened. They do not establish a cross-platform win or concurrent multi-process memory bound, so test concurrent high-fanout includes on other filesystems before claiming one. After the default change, the complete offline suite passes (107 unit / 219 integration-recovery tests), strict Clippy and formatting pass, and the release self-hosting workflow passes on a disposable 44-file package copy. The suite includes a regression that runs eight concurrent include processes with 24 small swatches each, records the combined 192-path result, and verifies integrity; aggregate simultaneous RSS remains unmeasured. Raw reports: `/private/tmp/patchwork-current-priority-refresh-500x4k-10run-20261022.json`, `/private/tmp/patchwork-current-priority-refresh-500x4k-16sync-10run-20261022.json`, `/private/tmp/patchwork-current-priority-refresh-500x4k-32sync-10run-20261022.json`, and `/private/tmp/patchwork-sync-cap-paired-8x64-3run-20261022.json`.


### Cached versus fresh status at 1,000 files (2026-10-22)

The current release build was measured on ten fresh disposable repositories, each with 1,000 mixed 4 KiB files, one baseline record, and five cached plus five forced-fresh status calls in alternating order. The benchmark now records per-process wall time, child CPU, and peak RSS with POSIX `wait4`; other platforms retain wall-time measurements and report CPU/RSS as unavailable.

Median time for five cached status calls was 88.54 ms total (17.71 ms/call), versus 292.00 ms total (58.40 ms/call) for forced content hashing, a 0.303× ratio. All ten trials favored cached status. Median child CPU summed across five calls was 81.31 ms cached versus 344.11 ms fresh. Median per-process peak RSS was 5,984 KiB cached versus 6,208 KiB fresh (224 KiB, or 3.6%, lower for the cached form). This shows a clear time win without added process memory on this workload; RSS is measured per command, not as aggregate memory across concurrent agents.

Include took 4.83 s median and was not compared with Git in this run, so this does not establish the full include/status workflow advantage or overall Patchwork efficiency. Raw report: `/private/tmp/patchwork-status-current-1000x4k-rss.json`.

### Initial include and record at 1,000 files (2026-10-22)

A three-run alternating-order release comparison used 1,000 mixed 4 KiB files, one revision, one Workloom, and the six-file Rust fixture. Each matched command pair followed the harness's warm-read procedure. Patchwork's initial include median was 587.83 ms wall / 307.49 ms child CPU / 13,904 KiB peak RSS, versus Git add at 793.91 ms / 571.26 ms / 5,632 KiB. Initial record was 67.62 ms / 12.29 ms / 4,880 KiB versus Git commit at 52.33 ms / 36.47 ms / 5,872 KiB. Thus, in this corpus Patchwork include was faster with lower CPU but about 8.1 MiB more per-process peak RSS; initial record was about 29% slower by wall time despite lower CPU and RSS. The median paired include-plus-record total was 644 ms for Patchwork versus 846 ms for Git. Three trials are directional, not a broad scaling claim.

A separate status-cache harness on 1,000 repeated-text files recorded a 4.83 s median for include. That corpus and harness differ from this mixed-content Git comparison, and the timing spread is unexplained; do not combine those measurements into one estimate. Re-run larger alternating paired trials on both text and mixed corpora before changing include internals. Raw report: `/private/tmp/patchwork-vs-git-1000x4k-3run.json`.

A separate traced 1,000-file run measured a 97.07 ms baseline record with 13.14 ms child CPU. It reported four atomic-file syncs, two swatch-file syncs, two touched-shard syncs, one seam-directory sync, one thread-directory sync, and two repository-root syncs. The many separate durability barriers leave little CPU work to remove; the trace does not justify weakening sync ordering. Tracing adds overhead and the 97 ms timing is diagnostic, not comparable to the untraced three-run median. Raw report: `/private/tmp/patchwork-record-trace-1000x4k.json`.

### Workloom observation path-count smoke (2026-10-22)

`compare_status_observations.py` now reports the compressed observation-cache byte count alongside per-command wall time, child CPU, and peak RSS. A single diagnostic trial at 500 files of 64 bytes measured a 23,320-byte cache, 31.5 ms observed status at 4,944 KiB peak RSS, and 50.3 ms fresh status at 5,440 KiB. At 1,000 files, the cache was 45,807 bytes, observed status 34.0 ms / 6,064 KiB, and fresh status 65.2 ms / 6,528 KiB. These trials used the available release binary built before the schema-v2 stamp change, so the reported compressed sizes slightly undercount the current records; Unix status logic was otherwise unchanged. Both fixtures used one trial, so these are not scaling guarantees. Include took 2.4 and 4.9 seconds respectively while the host volume reported 100% capacity with about 130 MiB free; a 5,000-file setup failed with `ENOSPC`. The harness now accepts `--shared-content` to hard-link separate paths to one payload and reduce fixture storage. A 100-path linked fixture completed (450-byte cache, 3,808 KiB observed-status RSS, 30.5 ms observed status), validating the fixture mode only. Larger attempts hit `ENOSPC` during setup at 2,260 and 4,839 links, while a 1,000-path linked fixture reached include and then failed without captured diagnostics. No linked-fixture measurements beyond the 100-path smoke are usable. Treat all include and status timings here as host-pressure diagnostics, not an optimization comparison. The cache size and RSS are consistent with approximately linear growth through 1,000 paths, but larger path-count and repeatability measurements need a host with adequate free space. Raw reports: `/private/tmp/patchwork-status-pathscale-100-hardlink.json`, `/private/tmp/patchwork-status-pathscale-500.json`, and `/private/tmp/patchwork-status-pathscale-1000.json`.

### Current-schema observation cache and paired small-file include (2026-10-22)

After rebuilding the current release source with disk headroom restored, ten fresh repositories with 1,000 unique 64-byte files measured five cached `status` calls at 220.32 ms median total versus 603.54 ms for five `status --fresh` calls (2.74× faster). The observation cache was 46,202 bytes median. Median summed child CPU was 173.28 ms cached versus 551.84 ms fresh; per-command peak RSS medians were 6,152 and 6,648 KiB. This replaces the earlier schema-v1 cache-size point. Include measured 5.304 s median in this harness, but ranged from 2.520 to 38.609 s, indicating severe host/filesystem timing noise; do not treat that number as a stable include estimate. Raw report: `/private/tmp/patchwork-status-pathscale-1000-v2-10run.json`.

A separate untraced, alternating-order comparison on ten fresh repositories with the same 1,000 × 64-byte text corpus and no source fixture measured Patchwork initial include at 555 ms median versus Git add at 790 ms (Patchwork 0.70× wall time). Child CPU was 335 versus 587 ms; peak RSS was 13,824 versus 5,760 KiB. Patchwork record was 59.8 ms versus Git commit at 55.2 ms. The include p95 (nearest-rank maximum with ten samples) was 3.73 s, so the median win comes with a large observed tail outlier and needs more controlled filesystem trials. That untraced outlier used 0.99 s child CPU, leaving most of its wall time outside CPU execution. A separate five-run traced profile included the six-file Rust fixture: traced medians were 1.61 s Patchwork / 1.46 s Git and were distorted by an 11.66 s Patchwork outlier. That run's trace counted 1,006 swatch-file syncs and 16 shard-directory syncs, with 19.04 s of accumulated file-sync time across workers; this exceeds command wall time because worker intervals overlap. Both the low CPU fraction and trace are consistent with file-sync waiting contributing to the tail, but the traced run also had high Git control times and does not isolate filesystem or host-load effects. Keep durability barriers unchanged; this evidence does not establish a safe batching improvement. Raw reports: `/private/tmp/patchwork-include-1000x64-empty-fixture-10run.json` and `/private/tmp/patchwork-include-trace-1000x64-5run.json`.

The rebuilt release binary also passed the self-hosting workflow on a fresh 44-file package copy: patch-piece evolution, pending-change exclusion and undo, small- and large-file disjoint text weaves, native integrity, clean state in both Worklooms, formatting, and offline package tests. Five preview calls had a 248.339 ms median and weave apply took 583.757 ms including process and repository I/O. This is a diagnostic smoke, not a paired weave-performance comparison. The current source then passed all-features tests (110 unit / 226 recovery-integration), strict Clippy, formatting, and diff checks. These results revalidate behavior; V1 scale, cross-platform runtime, and efficiency gates remain open.
