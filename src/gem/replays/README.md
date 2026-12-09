# gem.replays

`gem.replays` is the *bulk + acquisition* layer. It does not parse the binary
format itself — it sits on top of `gem.parse()` and answers two operational
questions the core parser leaves open:

1. **Where does a replay come from?** (`fetch.py`) — download and decompress a
   `.dem` from the OpenDota / Valve CDN given a match ID, and optionally enrich a
   parsed match with Game-Coordinator scalars from the OpenDota API.
2. **How do I parse many at once?** (`batch.py`, `_worker.py`) — run
   `gem.parse()` across a directory of replays, returning per-replay results
   (threaded `parse_many`) or writing one Parquet directory per replay in
   parallel subprocess workers (`parse_many_to_parquet`).

Everything here is exposed through the public API (`gem.fetch_replay`,
`gem.parse_many`, …); most callers never import `gem.replays` directly.

## Mental Model

```text
fetch_replay(match_id)  ──►  match.dem  ──►  gem.parse(path)  ──►  ParsedMatch
                                                  ▲
parse_many([paths])           ── ThreadPoolExecutor ───────────┘ (one thread per replay)
parse_many_to_parquet([paths]) ─ subprocess workers (_worker) ─► parse + to_parquet per worker
```

- **`fetch.py`** is I/O over the network: resolve the replay URL, stream-download
  the bz2 blob, decompress to `.dem`. `enrich_with_api_rates` / `apply_api_rates`
  are a separate opt-in step that can overwrite OpenDota's published
  `hero_damage`/`tower_damage`/`hero_healing`/`gpm`/`xpm` scalars on a
  `ParsedMatch`. Complete current replays already provide the same exact values
  in their embedded `CMsgDOTAMatch` postgame summary.
- **`batch.py` / `_worker.py`** handle parallel ingestion: `parse_many` runs
  each replay on a worker thread (`_parse_one`), releasing the GIL during Rust
  ingestion and returning `ParseResult` objects so a failed replay does not
  abort the run. `parse_many_to_parquet` spawns dedicated worker subprocesses
  (`python -m gem.replays._worker`) when `workers > 1` so PyO3 model
  materialization and `to_parquet` DataFrame/Parquet export execute in parallel
  without sharing the GIL or re-importing `__main__`, while `read_parquet_table` loads
  one table back across replays. `parse_many_to_dataframe` is deprecated
  because it keeps every match and table in memory.

## What this layer does NOT do

- It does **not** decode the binary format — that is `binary` → `schema` →
  `state` → `parser`. `replays` only orchestrates calls to the finished
  `gem.parse()`.
- It does **not** require network access for `batch.py`. Only `fetch.py` reaches
  the network; bulk parsing of local files is fully offline.
- `apply_api_rates` only overlays the supplied GC scalars, and it is opt-in.
  Plain `gem.parse()` never calls the network.

## Pitfalls

- **Parquet needs an engine.** `parse_many_to_parquet` requires `pyarrow`
  (recommended) or `fastparquet` in the environment.
- **Bounded batch memory.** `parse_many` retains every `ParsedMatch` in memory
  for the whole batch, whereas `parse_many_to_parquet` keeps at most one replay
  active per worker subprocess (discarding each match immediately after writing
  its Parquet files) and serializes duplicate replay stems so two workers never
  write into the same directory concurrently.
- **API enrichment is rate-limited and best-effort.** `fetch_opendota_match`
  hits the public OpenDota API; for private/high-MMR matches it may return
  nothing, which is exactly the case `gem` exists to handle offline.

## When to add code here

Add to `replays/` when the work is about **acquiring** replays or **scaling**
parsing across many of them — not when it is about *how* a single replay is
decoded (that belongs in the core pipeline) or *what* is extracted from one
(that belongs in `extractors` / `analysis`).
