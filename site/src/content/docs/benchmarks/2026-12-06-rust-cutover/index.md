# Rust cutover benchmark

The Rust engine ran **11.9–15.4× faster** on four complete replays. Its peak
RSS was **51–72% higher** on those replays. Both engines produced byte-identical
sorted match JSON across all five fixtures, including a truncated replay.

[Parser Performance](../../deep-dives/parser-performance.md#rust-cutover) covers
the cutover decision. [Measurement records](runs.json) include the individual
observations in run order, fixture hashes, and batch results.

## Build and method

Both engines ran from the same macOS ARM64 wheel built by
[HY-631 CI](https://github.com/whanyu1212/gem-dota/actions/runs/47615040510)
with maturin `--release --locked`. The PR head was `6ca648d`, and its source
tree matches the [squash merge](https://github.com/whanyu1212/gem-dota/commit/70bac9075c3423ec2184c0020b2a1eccdc2b9e27).
The wheel SHA-256 was
`9d57b3581ff2bab649a7ba1f64c25ee1d7c1a587f41774f1a0973e5c15075995`.

The host was an Apple M2 with four performance cores, four efficiency cores,
and 16 GB of memory, running macOS 27.0.1 and CPython 3.10.19 on AC power.
Each observation ran `gem.parse(path, backend=...)` once in a fresh process
after importing gem and its extension. Timing includes ingestion, collectors,
lazy imports within the call, and Python result assembly. JSON serialization
and hashing ran after the measurement. Darwin's reported peak RSS is the
process high-water mark through parse return, including the interpreter and
imports. Engines ran sequentially, alternating order between repeated pairs.
The filesystem cache was left in its ordinary state.

## End-to-end parse time and memory

Times and RSS are medians for three-run fixtures and individual measurements
for one-run fixtures. Speedup uses wall time.

| Replay | Runs per engine | Wall s, Python / Rust | Speedup | CPU s, Python / Rust | Peak MiB, Python / Rust |
| --- | ---: | ---: | ---: | ---: | ---: |
| `9097870389` · 7.42 · 25:16 | 3 | 49.957 / 3.642 | 13.72× | 49.937 / 3.642 | 251.00 / 379.94 |
| `8974053011` · 7.41 · 37:59 | 1 | 62.439 / 5.256 | 11.88× | 61.938 / 5.189 | 313.14 / 502.16 |
| `9101479361` · 7.42 · 38:16 | 3 | 76.864 / 5.005 | 15.36× | 76.815 / 4.974 | 315.89 / 488.91 |
| `9101299342` · 7.42 · 73:31 | 1 | 131.777 / 11.057 | 11.92× | 130.728 / 10.924 | 565.72 / 972.17 |
| Committed truncation · `4166767845` | 3 | 0.710 / 0.060 | 11.83× | 0.704 / 0.051 | 75.81 / 72.50 |

Wall-time ranges for the repeated fixtures, with Python followed by Rust.

- `9097870389` ran in 49.929–58.472 s / 3.640–3.927 s.
- `9101479361` ran in 70.139–79.175 s / 4.801–5.312 s.
- The truncated fixture ran in 0.676–0.833 s / 0.051–0.068 s.

## Replay integrity and JSON parity

Every complete replay parsed without error. Both engines returned ten players
and the same `TruncatedReplayError` at byte 5,241,481 and tick 2,375 for the
truncated replay. Sorted `gem.to_json()` payloads were byte-identical across
engines and repeated observations. The input sizes and hashes match the
[fixture manifest](https://github.com/whanyu1212/gem-dota/blob/70bac9075c3423ec2184c0020b2a1eccdc2b9e27/tests/fixtures/opendota/manifest.json)
and the committed truncated replay.

| Replay | Input bytes | Input SHA-256 | Sorted JSON SHA-256 |
| --- | ---: | --- | --- |
| `9097870389` | 96,251,075 | `3f545fdf30d9a5722ee014c30a045cf14693b71c1fcfae9b8e9238f7586826ce` | `c221c8935e4b0e94c0d617c5e8d6a20a1caf74f3f2f92cd3e75d50ec809bfdfe` |
| `8974053011` | 128,411,224 | `8e17a913425908be62aa85d0fd501a3527c54f8a76d896120f3943249886b1da` | `0082fb74d3126e1d6002ab2a5bd5cdefa266c939dac2c118edadfe9ad979ed4e` |
| `9101479361` | 139,859,371 | `6a6f094f332a10f73d8afe9178abd8f73a88062883513752d9c9c0ba695d48b3` | `6fb5aca152000ef0d7c687fc8f21d11bca5be6139008bffa59c7c3a1b460f020` |
| `9101299342` | 267,419,395 | `7baa1d999e9a82f02b2069c62457575e94a0aca73de9b215c5fd8ca309b8ed22` | `64c1a23ed28042de47944a09daef7ef930187e5129c14b8d0a90ec304b1d02e2` |
| Committed truncation | 5,242,880 | `a743f44fda8eb008bfc897e5fee027585c058379bd165b7134eb6896b9ef48f9` | `e7609d2887dc1a01f7cc7170ff25d717ebcaddc1be9a20424cccabdfdc75d764` |

## Two-worker batch and Parquet export

The batch included `9097870389`, the truncated replay, and a missing file.
Both engines returned the same success and completeness flags, JSON digests,
and partial replay error. Both recorded `FileNotFoundError` with errno 2 for
the missing file. On the comparison wheel, the Rust exception used a
`PosixPath` as `filename` and added `(os error 2)` to `strerror`. The cutover
preserves the former Python filename and OS error text.

With the `analysis` and `opendota` groups enabled, all 68 Parquet files were
byte-identical, covering 174,186 rows. The Arrow schemas and all 34 combined
`gem.read_parquet_table()` results also matched. Each operation was timed once.

| Operation | Python | Rust | Speedup |
| --- | ---: | ---: | ---: |
| `gem.parse_many()` | 50.651 s | 3.784 s | 13.39× |
| `gem.parse_many_to_parquet()` | 54.285 s | 7.976 s | 6.81× |
