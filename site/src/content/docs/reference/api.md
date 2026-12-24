# Public API

High-level helpers exposed from `import gem`. The implementation lives in
`gem.api`; `gem.__init__` re-exports this supported package surface.

## Exporting historical state

Use `gem.iter_state_batches()` for a stream of Arrow record batches or
`gem.write_state_parquet()` for one Zstandard-compressed file per table.
Both require PyArrow and an indexed match. They preserve the observations
behind [point-in-time queries](models.md#hero-and-courier-movement).
You can analyze many ticks without writing out the whole world at each tick.

```python
from pathlib import Path
import gem
import pyarrow.parquet as pq

config = gem.StateConfig.from_layers(
    "heroes", "couriers", "creeps", "projectiles", movement_hz=15,
    estimate_tracking=True,
)
match = gem.parse("9097870389.dem", state=config)
directory = Path("state/9097870389")
paths = gem.write_state_parquet(match, directory)  # observations, no tracking estimates
meta, = pq.ParquetFile(directory / "state_metadata.parquet").read().to_pylist()
assert meta["schema_version"] == gem.STATE_SCHEMA_VERSION
assert meta["complete_layers"] and not meta["include_estimates"]

# Export a separate model dataset only when explicitly requested.
gem.write_state_parquet(
    match, "state/9097870389-model", layers=["projectiles"], include_estimates=True
)

for name, batch in gem.iter_state_batches(match, tables=["state_creep_positions"]):
    print(name, batch.num_rows)
```

The destination must be new. The writer stages files beside it and renames the
directory after all writers close. Use a different directory for each replay.
Each batch has at most 65,536 rows. Rust also flushes after a row brings its
string data to 8 MiB. Replay keys, Arrow buffers, compression and the original
match take additional memory. Process batches as they arrive to limit memory.

### Choosing a dataset

- Omitting `state` skips indexing. `state=True` selects heroes, wards, runes,
  couriers, buildings and units. Explicitly select creeps and projectiles.
  Movement requires `movement_hz` on a hero or courier layer. The regular
  JSON, DataFrame and batch Parquet helpers keep their existing schemas.
- `layers=` selects indexed layers. `tables=` selects exact `state_*` names
  plus join parents, metadata and pauses. Unknown or unavailable names raise
  an error. Use complete layers for reconstruction. A projected dataset can
  supply just a particular analysis, such as creep positions by life.
- Tracking estimates require **both** `estimate_tracking=True` during parsing
  and `include_estimates=True` during export. When filtering by table, request
  `state_tracking_estimates` too. Observed launches remain available without
  either switch. The model has its own table and version.
- For joins across files, supply a unique `replay_key` (up to 256 UTF-8 bytes),
  for example a content hash. By default this is the match ID as text, or
  null for an unknown ID. Do not join two cuts of the same replay by match
  ID alone. Every row also has a nullable numeric `match_id`.

### Reading version 1

Read `state_metadata` first. Check `schema_version` and `query_version` (both 1),
`tracking_model_version` (1 when exported, otherwise null), and the complete
list of `tables`. Reject missing tables and unsupported versions. Check `layers`
against `indexed_layers`, `movement_hz`, `include_estimates` and `complete_layers`.
An enabled stream with zero observations has a typed empty table. An omitted
layer has no tables. Null fields retain the index's unknowns and clears.
Some parser fields already have numeric defaults, so an exported zero cannot
always establish what appeared on the wire.

The following table omits the common `state_` prefix. Within a replay use the
latest row at or before the requested tick per key, including rows that clear
earlier values. Treat an explicit `present=false` as absent. Preserve the
native float precision and the original row order when rebuilding sequences.

| Tables | Join and timing rules |
| --- | --- |
| `heroes`, `abilities`, `visibility` | Start at the first sample per `player_id`. Select the latest ability revision and all its rows in `ordinal` order. Visibility changes independently. |
| `hero_inventory`, `hero_items`, `courier_inventory`, `courier_items` | Select the revision by holder, then join children at that exact tick in slot order. Null `unknown_mask` clears the inventory. A set bit marks an unknown slot. A known empty inventory can have no children. |
| `cooldown_sources`, `cooldown_remaining`, `cooldown_lengths` | Join each stream separately by player, kind and slot. Require the current hero and a source handle. The newest of the three ticks is the observation tick. |
| `hero_bindings`, `team_bindings`, `facing`, `respawn`, `buyback` | Preserve entity index, serial and class. Check the hero binding. Include its tick in the observation time and the team binding tick for buyback. Only count down with a known engine clock. |
| `modifier_bindings`, `modifiers`, `teleport_targets` | Keep each player and track separately. Check availability before interpreting an empty set. Sort active rows by parent handle, index and serial. A single teleport modifier supplies a plan, never proof of arrival. |
| `wards`, `runes`, `buildings`, `glyphs` | Use placement or spawn intervals for wards and runes. Buildings by ID and glyphs by team carry the view after each change. Keep protection and destruction observations separate from base health. |
| `couriers`, `courier_samples`, `courier_status` | Use `courier_id` through the observed lifetime. Join the latest sample and status separately. |
| `units`, `unit_status`, `unit_positions`, `creeps`, `creep_identity`, `creep_health`, `creep_positions` | Use `unit_id` or `interval_id`, preserving handle generations and separate life intervals. Identity, health and position have independent ticks. |
| `movement_segments`, `movement_points`, `movement_schedule` | Join by kind, holder and segment. Within a live segment take the latest point by `sample_tick`. The newer of that tick and the latest scheduled tick gives sample freshness. `position_tick` records coordinate provenance. |
| `projectile_events`, `linear_launches`, `tracking_launches` | Events are exact-tick only, in `event_id` order. Join launches by event ID, never by reusable projectile handle. Supported linear positions are estimates from origin and velocity using unpaused age. |
| `tracking_estimates` | Model inputs by launch event ID. During the interval, interpolate toward the fixed destination while unpaused age is less than `duration_ticks`. A missing row means no estimate. |

A lifetime includes its start and excludes its end. A null end means no
observed close. Do not expose a future end as a feature at an earlier tick.
Apply `creep_horizon` and `projectile_horizon` inclusively. Other layers can
carry older observations beyond the final packet. For a time window, retain
the last earlier change per key, overlapping intervals and their launches.

For example, query the last observed position of each active creep in DuckDB.
Ranking before filtering null coordinates preserves clears.

```sql
WITH latest AS (
  SELECT *, row_number() OVER (
    PARTITION BY replay_key, interval_id ORDER BY tick DESC
  ) AS n
  FROM read_parquet('state/9097870389/state_creep_positions.parquet')
  WHERE tick <= 60000
)
SELECT c.interval_id, c.handle,
       CASE WHEN p.x IS NOT NULL THEN p.tick END AS position_tick, p.x, p.y
FROM read_parquet('state/9097870389/state_creeps.parquet') c
JOIN read_parquet('state/9097870389/state_metadata.parquet') m USING (replay_key)
LEFT JOIN latest p ON p.replay_key = c.replay_key
  AND p.interval_id = c.interval_id AND p.n = 1
WHERE c.start_tick <= 60000 AND (c.end_tick IS NULL OR 60000 < c.end_tick)
  AND 60000 <= m.creep_horizon;
```

Use replay ticks for joins. `state_pauses` follows the corrected match clock,
while `state_projectile_pauses` follows packet observations. In 9098298585
these cover [98223, 98385) and [98224, 98384) respectively. Keep the clock
offset, horn time and timer anchor. A complete replay can label pre-horn
times retrospectively, while an early prefix may still lack a clock.
Check `parse_failed`, `truncated_at_tick`, `last_tick` and `post_game_tick`.
A clean cut at a frame boundary can parse successfully. Verify the source
hash independently when file completeness matters.

### Reproducing the corpus check

See [replay state coverage](../benchmarks/2026-12-24-state-coverage/index.md)
for field availability by patch and export checks on 113 matches. The
commands below use the smaller local fixture set.

With a release build and the development dependencies, run one process per
manifest replay and mode. The optional harness verifies the input hash,
compares all IPC and Parquet tables, then reconstructs sampled states from
Parquet and compares them with `match.at(tick=...)`. It reports seconds,
process high-water memory in bytes, row counts, sizes and discrepancies.

```bash
for mode in six observed full 5hz 15hz; do
  for replay in tests/fixtures/opendota/*.dem; do
    timeout 120 uv run python -m scripts.benchmark_state_export "$replay" "$mode" || exit 1
  done
done
```

The local corpus covers one 7.41 and seven 7.42 recordings. `six` uses the
defaults. `observed` enables all layers. `full` adds 30 Hz movement and tracking
estimates. The two lower rates use only heroes and couriers. These checks
measure fidelity to gem's historical queries at sampled ticks. The replay
cannot establish hidden engine state or exact projectile trajectories.
The independent reader in `tests/_state_oracle.py` is a validation aid.
There is no public loader that restores a `ParsedMatch` from these tables.

On one Apple silicon release build, all 7,619 sampled queries matched
across these five modes. The three whole-world configurations below show
totals for the eight files in separate processes. Write time includes
first-use Arrow conversion. Reads used a warm cache and one thread.

| Mode | Rows | Parquet size | Write | Read |
| --- | ---: | ---: | ---: | ---: |
| Six default layers | 6,862,279 | 40.3 MiB | 2.62 s | 0.33 s |
| All eight, observed projectiles | 16,866,617 | 130.2 MiB | 4.07 s | 0.60 s |
| All eight, 30 Hz movement and tracking estimates | 20,682,688 | 184.3 MiB | 5.07 s | 0.80 s |

The largest full-mode process peaked at 850 MiB through parsing and
947 MiB through the Parquet write. Loading every table together for
validation takes more memory. Project just the streams you need.

---

## Generated API

## Module `gem.api`

High-level public API for Dota 2 Source 2 replay parsing.

Source: [src/gem/api.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L1)

### Top-level functions

### `parse`

```python
def parse(path: str | Path, *, state: bool | StateConfig = False) -> ParsedMatch
```

Parse a Dota 2 replay in Rust and assemble structured match data.

Source: [src/gem/api.py:241](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L241)

### `find_player`

```python
def find_player(match: ParsedMatch, hero: str) -> ParsedPlayer | None
```

Look up a player by hero name.

Source: [src/gem/api.py:265](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L265)

### `parse_to_json`

```python
def parse_to_json(path: str | Path, *, analyze: bool = False, include_combat_log: bool = True, include_entity_visibility: bool = True, indent: int | None = None, sort_keys: bool = False) -> str
```

Parse a replay and return the result as JSON.

Source: [src/gem/api.py:285](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L285)

### `parse_to_dataframe`

```python
def parse_to_dataframe(path: str | Path, *, include: Iterable[str] = (), tables: Iterable[str] | None = None) -> dict[str, pd.DataFrame]
```

Parse a replay and return flat tabular projections as pandas DataFrames.

Source: [src/gem/api.py:323](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L323)

### `to_parquet`

```python
def to_parquet(match: ParsedMatch, output_dir: str | Path, *, include: Iterable[str] = (), tables: Iterable[str] | None = None, index: bool = False) -> list[Path]
```

Export DataFrame projections for a parsed match to parquet files.

Source: [src/gem/api.py:372](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L372)

### `parse_to_parquet`

```python
def parse_to_parquet(path: str | Path, output_dir: str | Path, *, include: Iterable[str] = (), tables: Iterable[str] | None = None, index: bool = False) -> list[Path]
```

Parse a replay and export DataFrame projections to parquet files.

Source: [src/gem/api.py:418](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L418)

## Module `gem.results.state_export`

Optional Arrow and Parquet projections of the Rust world-state histories.

Source: [src/gem/results/state_export.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state_export.py#L1)

### Top-level functions

### `iter_state_batches`

```python
def iter_state_batches(match: ParsedMatch, *, layers: Iterable[str] | None = None, tables: Iterable[str] | None = None, include_estimates: bool = False, replay_key: str | None = None) -> Iterator[tuple[str, pa.RecordBatch]]
```

Yield named Arrow batches of sparse world-state histories in table order.

Source: [src/gem/results/state_export.py:182](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state_export.py#L182)

### `write_state_parquet`

```python
def write_state_parquet(match: ParsedMatch, output_dir: str | Path, *, layers: Iterable[str] | None = None, tables: Iterable[str] | None = None, include_estimates: bool = False, replay_key: str | None = None) -> list[Path]
```

Publish one Parquet file per state table in a new directory.

Source: [src/gem/results/state_export.py:259](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state_export.py#L259)
