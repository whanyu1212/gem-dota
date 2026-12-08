# Cross-Parser Benchmark Suite (GCS + GCE)

Benchmarks `gem` against actively maintained Source 2 Dota 2 replay parsers on an
ephemeral GCE VM (`c3-standard-8`, `us-central1`) using the GCS replay corpus:

- **Track A (End-to-End Full Match Extraction):** `gem.parse()` vs `odota/parser`
  (cold CLI, warm CLI loop, warm HTTP server `POST /?blob`, and warm HTTP + Python `json.loads`).
- **Track B (Core Engine Parity — Matched Minimal Workload):** `gem-core` (minimal +
  full collectors) vs `source2-demo` (Rust), `manta` (Go), and `clarity` 5.0.1 (Java 21,
  cold and warm), all decoding full entity state, sampling hero coordinates every 30 ticks,
  and counting combat-log entries. (`gem-core` mirrors `gem`'s shipping release profile
  with `lto = "thin"`, while `source2-demo` uses its own `d2-examples` release profile
  with `lto = "fat"` and `codegen-units = 1`; `gem-core-full` omits neutral-camp centers
  and hero catalog lookups.)
- **Track C (63-Match Corpus Throughput & Multi-Core Scaling):** single-worker and
  4/8-worker throughput (`gem.parse_many`, `gem.parse_many_to_parquet`, `odota/parser`
  warm HTTP server, plus single-threaded Track B core sweep).

## Quick Runbook

```bash
# 1. Create ephemeral VM in us-central1 (same region as GCS bucket)
./benchmarks/cross_parser/provision_gce.sh create

# 2. Copy repo to VM, install toolchains, build release binaries, stage corpus
gcloud compute ssh gem-bench-c3 --zone=us-central1-a
# On VM:
export GEM_CORPUS_BUCKET=gs://my-gem-corpus
git clone https://github.com/whanyu1212/gem-dota.git /mnt/bench/gem
cd /mnt/bench/gem
bash benchmarks/cross_parser/setup_vm.sh
python3 benchmarks/cross_parser/stage_corpus.py --bucket "${GEM_CORPUS_BUCKET}"

# 3. Smoke-test correctness on 1 replay, then run full benchmark suite and upload to GCS
/mnt/bench/work/venv/bin/python benchmarks/cross_parser/run_benchmarks.py --smoke
/mnt/bench/work/venv/bin/python benchmarks/cross_parser/run_benchmarks.py \
  --micro --corpus --upload-bucket "${GEM_CORPUS_BUCKET}"

# 4. Delete VM immediately after results are uploaded
./benchmarks/cross_parser/provision_gce.sh delete
```
