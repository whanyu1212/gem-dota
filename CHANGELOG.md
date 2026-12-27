# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Select `--corpus hy-728-v1` for 127 on-demand replays. With `--bex-mechanics`,
  check the 14 additional Bex & Bogg games for Scepter transitions, copied
  spells, Tendril outcomes and summon ownership (HY-728).

- Run the on-demand state corpus with `--bex-mechanics` to check Bex & Bogg
  casts, modifiers and summons against frozen replay observations (HY-727).

- Include visible Cosmic Horrors, Lesser Horrors and Tendrils as anonymous
  summons in team queries with `include_entities=True` (HY-727). Losing
  vision ends the sighting. The view omits the form, caster and owner.

- Track Cosmic Horrors, Lesser Horrors and Tendrils in spectator unit
  queries and Arrow and Parquet exports (HY-727). Ownership changes
  preserve a life, and a reused handle can start a new one.

- Opt into enemy HP and mana observations with `StateConfig(capture_vitals=True)`
  and `match.at(..., perspective="radiant", include_vitals=True)` (HY-637).
  Each value and maximum has its own write tick and pause-adjusted age.
  Losing vision clears all four fields. Existing spectator exports are unchanged.

- Add `include_combat=True` to Radiant and Dire queries for anonymous combat
  counts at a tick and historical enemy item uses matched by visible hero
  name (HY-637). Item observations persist in fog and do not establish
  current inventory.

- Request visible non-hero entities with
  `match.at(tick=..., perspective="radiant", include_entities=True)` (HY-637).
  Each anonymous observation reports a category, affiliation and the tick
  when the current period of visibility began. The default stays hero-only.

- Query Radiant or Dire hero observations with
  `match.at(tick=..., perspective="radiant")` or `perspective="dire"` (HY-637).
  The immutable team view separates visible samples from hidden heroes'
  last-seen positions. Spectator queries remain the default.

- Retrieve a team's last visible hero position with
  `HeroVisibilityIndex.last_seen()` when hero movement is enabled (HY-637).
  The [gank warning recipe](examples/cookbook/gank_warning.py) now reports
  the observation tick, position, pause-aware age and time hidden immediately
  before damage. Ordinary parses still provide visibility counts.

- Query one team's recorded hero visibility with `gem.HeroVisibilityIndex`
  after parsing (HY-637). Use `at()` for a replay tick or `intervals()` for a
  half-open window, including time with unknown visibility. The
  [gank warning recipe](examples/cookbook/gank_warning.py) measures each
  attacker's visibility to the victim's team before the first logged hit.

- Compare historical state and export performance across two commits with
  the [on-demand GCP replay validator](benchmarks/state-corpus.md) (HY-684).
  Tracking estimates remain opt-in.

- Export indexed world-state histories as named Arrow batches with
  `gem.iter_state_batches()` or a separate Parquet dataset with
  `gem.write_state_parquet()` (HY-636). Tracking estimates require both
  `estimate_tracking=True` at parse time and `include_estimates=True` at
  export. Existing parse defaults, JSON and DataFrame tables are unchanged.

- Select `gem.StateConfig.from_layers("projectiles")` to query projectile events
  and open linear flights with estimated positions through `match.at(tick=...)`
  (HY-636). Set `estimate_tracking=True` separately to include straight-line
  tracking estimates. The six default layers and exports are unchanged.

- Select `gem.StateConfig.from_layers("creeps")` to query living lane and siege
  creeps through `match.at(tick=...).creeps` (HY-636). Each row reports its
  observed life, variant, health, ownership and latest world position.
  The six default layers and hero/courier movement sampling stay unchanged.

- Sample living heroes and couriers at packet end with
  `gem.StateConfig(movement_hz=15)` (HY-636). Select 5–30 Hz up to the
  recorded packet rate. The optional `movement` field on `match.at()` rows
  reports XY, the full entity handle, sample age and last position change.
  Existing positions and default sampling remain unchanged.

- Inspect supported living summons, illusions, clones, projections, split units
  and converted creeps with `match.at(tick=...).units` (HY-636). Enable
  `state=True` or select the `units` layer. Each observation separates current
  ownership, control and copied hero identity, and identifies the current life
  even when an illusion reuses a handle.

- Query tower, barracks, Ancient, fountain and outpost health, life state,
  position and team with `match.at(tick=...).buildings` (HY-636). Enable
  `state=True` or select the `buildings` layer. Destroyed buildings remain
  available with the tick when their health first reached zero. The same
  layer tracks glyph and backdoor effects per building. Use `state.glyph(2)`
  or `state.glyph(3)` for team glyph uses, cooldowns and available charges
  where the replay reports them.

- With the heroes layer enabled, `match.at()` now exposes `HeroState.teleport`
  (HY-636). Inspect the reported start, planned destination, Travel target
  handle when available, and pause-aware time left on an observed TP channel.

- `match.at()` now reports `HeroState.active_modifiers` with the opt-in heroes
  layer (HY-636). Inspect individual instances, stacks, sources and observation
  ticks, including duplicates. Reported durations never trigger inferred expiry.

- Fight Cooldowns (HY-636) follows four Dire spells through fights 20, 26
  and 30 in match 8974053011. Compare the opening readings with the replay
  clock, jump to casts and inspect each spell’s previous and next use.

- BKB at Death (HY-636) compares six deaths across three replays. Inspect
  main-slot cooldowns, key events, observation ticks and damage by type in
  each hero’s final five seconds.

- The Courier Cargo Timeline (HY-636) follows Centaur’s Tangos, Earthshaker’s
  Magic Stick and Winter Wyvern’s five-item shipment in three replays. Compare
  the owner’s HP and mana with lane net worth, XP, last hits and denies as
  items move between the stash, courier and hero.

- The Fight Readiness cookbook viewer (HY-636) compares both lineups at
  all 33 fight openings in match 8974053011. Inspect a hero's inventory,
  cooldowns, respawn and observation ages, then play the selected fight.

- Four historical state cookbook recipes (HY-636) use `match.at()` to
  compare resources and spell cooldowns at fight openings, check Black King
  Bar before hero deaths and inspect courier cargo at death. Each script
  returns a pandas table and supports single replays and batches.

- `gem.parse_many(..., state=True)` enables `match.at()` on each successful
  result (HY-636). Pass a `StateConfig` to select layers, just as in
  `gem.parse()`. Indexing stays off by default and leaves serialized output unchanged.

- Historical courier health, life state and carried items in `match.at()`
  (HY-636). The opt-in couriers layer tracks each courier by full handle,
  with its observed owner and separate timing for status, inventory and
  movement samples. Default parsing and serialized match data are unchanged.

- Historical hero facing, respawn and buyback cooldowns in `match.at()`
  (HY-636). The opt-in heroes layer exposes yaw, observed engine timestamps
  and pause-aware remaining seconds with independent observation ticks.
  Default parsing and serialized match data are unchanged.

- Historical ability and item cooldowns in `match.at()` (HY-636). With the
  heroes layer enabled, `HeroState.cooldowns` reports each learned ability's
  or held item's last observed remaining seconds, length, slot, handle and
  observation tick. Missing readings stay distinct from zero.

- Historical hero inventory in `match.at()` (HY-636). With the heroes layer
  enabled, `HeroState.inventory` reports occupied main, backpack, stash, TP and
  neutral slots, item handles, names, both charge counts and the tick of the last
  observed change. Default parsing and serialized match data are unchanged.

### Fixed

- Resolve `Bex & Bogg` and `Bex and Bogg` in hero, player and historical state
  lookups while preserving the `Bex` display name and hero ID 150 (HY-727).

- Include Arc Warden’s Tempest Double in historical unit queries and state
  exports as `kind="tempest_double"` (HY-683). Repeated lives can share a
  handle. Use `life_start_tick` to distinguish them.

- Preserve the full 64-bit match ID when a partial replay relies on GameRules
  for its identity (HY-681). The Python and Rust parsers, state exports and
  default replay keys now retain the high bits.

- Keep ward attribution in `match.at()` and state exports stable when later
  replay data supplies a hero name (HY-680). An unresolved `placer` stays
  empty. Retrospective `match.wards` records still include backfilled names.

## [0.18.2] - 2026-12-12

Patch 7.42a hero support (**Bex**), updated Dota 2 protobuf bindings, and the
opt-in `match.at()` world-state reconstruction foundation (#402, #416–#417).
Adds Bex (`npc_dota_hero_bex`, hero ID `150`) and 7.42a abilities to the bundled
catalogs, refreshes the generated Python/Rust protobuf bindings to SteamTracking
`3fd287819317` (Bex MVP accolades and Dark Carnival rewards), and introduces the
opt-in Rust-owned `StateIndex` behind `gem.parse(..., state=...)` and
`ParsedMatch.at()`. No breaking API or schema changes; default `gem.parse()`
keeps zero extra overhead and JSON `schema_version` remains `4`.

### Added

- Patch 7.42a constants (#417): added **Bex** (`npc_dota_hero_bex`, hero ID
  `150`) to the bundled hero catalog (`src/gem/data/heroes.json`, 128 heroes)
  along with Bex's abilities and 7.42a talent updates in
  `src/gem/data/abilities.json`.
- Opt-in point-in-time world-state reconstruction (`HY-636`, foundation, #416):
  `gem.parse(path, state=True | StateConfig(...))` builds a Rust-owned
  `StateIndex` backing `ParsedMatch.at(timestamp | seconds, *, tick=...)` with
  strictly causal (`<= tick`) queries returning immutable `GameState`,
  `HeroState`, `WardState`, `RuneState`, and `CourierState` snapshots
  (`ParsedMatch.state_layers` reports enabled layers; default `state=False`
  keeps zero overhead and `_state_index` is excluded from JSON serialization).
- Signed `MM:SS` / `MM:SS.frac` timestamp parsing via `gem.parse_timestamp()`
  and `GameClock.tick_at_timestamp()` (in both Rust `gem-core` and Python).

### Changed

- Updated bundled Dota 2 protobuf bindings (Python + Rust prost) and generated
  proto field reference docs to `SteamTracking/Protobufs` `3fd287819317`
  (Patch 7.42a Bex MVP accolades and Dark Carnival rewards, #402).

### Fixed

- Updated Pillow resampling constants (`Image.Resampling.BOX` /
  `Image.Resampling.LANCZOS`) in helper scripts (`scripts/trace_river_region.py`,
  `scripts/render_camp_zones_overlay.py`) for Pillow 12 `mypy` compatibility
  (#417).

## [0.18.1] - 2026-12-12

Draft attribution fix, All Pick draft support, and documentation & cookbook
polish release (#407–#413). Fixes Captains Mode `DraftEvent.team` attribution
across both the Rust and Python extractors, adds All Pick / Ranked All Draft
ban and pick extraction, exposes `gem.extractors.lane.lane_for_world()`, adds
three new cookbook recipes (Buybacks and Diebacks, Captains Mode Draft Order &
Lane Conversion, and Power-Spike Items & Neutrals), and polishes the Astro docs
site across all hubs with updated patch 7.42 map annotations. No breaking API
or schema changes; JSON `schema_version` remains `4`.

### Added

- All Pick / Ranked All Draft support in `DraftCollector` and `DraftExtractor`:
  global bans from `m_pGameRules.m_vecNewBannedHeroes` (emitted with
  `team=0`) and revealed hero picks from `CDOTA_PlayerResource` (filtering
  the `1_000_000` blind-pick sentinel and deduplicating pre-game hero swaps).
- `gem.extractors.lane.lane_for_world(x, y)` — public helper that maps a world
  coordinate directly to its OpenDota lane ID using OpenDota's float32 cell
  rounding, removing the need for callers to import internal
  `gem.extractors._cells.od_cell_index`.

### Fixed

- `DraftEvent.team` attribution in Captains Mode (`DraftCollector` and
  `DraftExtractor`): derive team from the team-partitioned
  `CDOTAGamerulesProxy` slot index (0–6 Radiant / 7–13 Dire for bans,
  0–4 Radiant / 5–9 Dire for picks) instead of `m_pGameRules.m_iActiveTeam`,
  which flipped to the next team on the same tick and misattributed slots
  pre-populated at replay start. `resolve_pick_team()` now returns `0`
  for unattributed global bans instead of defaulting to Radiant (`2`).

## [0.18.0] - 2026-12-11

Export, serialization, and API cleanup release (#403–#405). Adds selective
DataFrame/Parquet table export (`tables=`, CLI `--tables`) to skip unselected
streams and analysis builders (~60–87% faster Parquet exports), adds raw-stream
opt-out controls on JSON export (`include_combat_log`, `include_entity_visibility`,
CLI `--no-combat-log` / `--no-entity-visibility`), speeds up `to_dict()` by ~10×
and `to_json()` by ~4.8×, stops serializing internal
`ParsedPlayer._ability_snapshots`, defaults CLI JSON output to compact
(`--indent N` to pretty-print), and removes `gem.parse_many_to_dataframe()`,
`gem.load_json()`, and `gem.from_dict()`.

Upgrading from 0.17: `gem.parse_many_to_dataframe()` (deprecated in 0.10.0),
`gem.load_json()`, and `gem.from_dict()` have been removed — use
`gem.parse_many_to_parquet()` + `gem.read_parquet_table()` for batch tabular
data and `gem.parse()` directly on `.dem` files for `ParsedMatch` objects.
`python -m gem parse --format json` now emits compact JSON by default; pass
`--indent 2` to restore pretty-printed output. JSON `schema_version` remains
`4`.

### Added

- **Selective DataFrame & Parquet table export (`tables=`, CLI `--tables`)**: added a `tables` parameter to `build_dataframes()`, `parse_to_dataframe()`, `to_parquet()`, `parse_to_parquet()`, and `parse_many_to_parquet()` (propagated to subprocess workers), an `ALL_TABLES` constant in `gem.results.dataframes`, and a repeatable/comma-separated `--tables` flag on `python -m gem parse --format parquet` and `python -m gem batch`. Unselected tables — including `combat_log`, `entity_visibility`, and unselected `analysis` builders — are skipped before extraction, cutting Parquet export time by ~60–87% when raw streams are not needed. Optional tables named in `tables` are included automatically without requiring `include`, and any `include` groups passed alongside `tables` are added on top.
- **Raw-stream opt-out controls on JSON export (`include_combat_log`, `include_entity_visibility`, CLI `--no-combat-log` / `--no-entity-visibility`)**: added `include_combat_log: bool = True` and `include_entity_visibility: bool = True` to `to_json()` and `parse_to_json()`, plus `--no-combat-log` and `--no-entity-visibility` flags on `python -m gem parse --format json`. Excluded streams are skipped before dict conversion (omitting the top-level `combat_log` / `entity_visibility_events` keys while keeping per-player logs and `hero_visibility_events`), cutting full-match JSON size by ~90–95% and serialization time from ~0.7 s to ~0.07 s when raw streams are not needed.

### Changed

- **Compact CLI JSON output by default (`--indent`)**: `python -m gem parse --format json` now emits compact JSON (`indent=None`) by default instead of hardcoding `indent=2`, avoiding ~2–4.5 s of formatting overhead and 35–85 MiB of whitespace on typical replays. Pass `--indent N` (non-negative integer, valid with `--format json`) to pretty-print. Also removed dead `batch_dataframe` / `write_dataframe` phase labels from `gem.cli`.
- **Faster `to_dict()` / `to_json()` serialization**: replaced per-instance dataclass reflection (`is_dataclass()` / `fields()` / `read_quietly()`) with direct dict builders for high-volume records (`CombatLogEntry`, `HeroVisibilityEvent`, `EntityVisibilityEvent`) and cached per-class field specs for other dataclasses, cutting `to_dict()` time by ~10× (e.g. `3.03 s → 0.28 s` on a 96 MiB replay) and full `to_json()` time by ~4.8× (`3.53 s → 0.74 s`).
- **Omit internal `ParsedPlayer._ability_snapshots` from JSON output**: marked `ParsedPlayer._ability_snapshots` with `metadata={"serialize": False}` so `to_dict()` and `to_json()` no longer emit internal per-minute ability snapshots (trimming `players` JSON by ~43–47%; `_ability_snapshots` remains populated on `ParsedPlayer` in Python for `ability_level_at_tick()`).

### Removed

- **`gem.parse_many_to_dataframe()`**: Removed after deprecation in v0.10.0. Use `gem.parse_many_to_parquet()` and `gem.read_parquet_table()` instead so batch memory stays bounded by worker count.
- **`gem.load_json()` and `gem.from_dict()`**: Removed in favor of re-parsing `.dem` files directly with the Rust engine (`gem.parse()`, ~1.3 s median) or reading exported Parquet tables (`gem.read_parquet_table()`). JSON output (`to_json()`, `parse_to_json()`, `to_dict()`) is now a write-only interchange format. Also removed `--gem-json-dir` / `--save-gem-json` JSON-cache flags from `scripts/audit_opendota_parity.py`.

## [0.17.1] - 2026-12-10

Core Rust engine performance release. Across the 63-match (`5.86 GiB`) GCE `c3-standard-8` cross-parser corpus (`9f4c509b` vs `v0.17.0` `f29cb650`), the four `gem-core` optimization passes below (#396–#399) cut single-worker `gem-core-minimal` by **31.8%** (`78.39 s → 53.46 s`, **1.47×**, `112.2 MiB/s` — ahead of `manta` at `59.12 s`), `gem-core-full` by **43.4%** (`118.14 s → 66.82 s`, **1.77×**, `89.7 MiB/s`), `gem.parse()` by **38.9%** (`139.53 s → 85.22 s`, **1.64×**, `70.4 MiB/s` — ahead of warm `odota/parser` single-worker CLI/HTTP at `120.26`/`130.41 s`), 8-worker `gem.parse_many()` by **26.1%** (`44.27 s → 32.73 s`, **1.35×**, `183.2 MiB/s`), and 8-worker `gem.parse_many_to_parquet()` by **34.1%** (`38.83 s → 25.59 s`, **1.52×**, `234.3 MiB/s`, `147.7 matches/min`). No public API or schema changes; `schema_version` remains `4` with byte-identical output parity.

### Changed

- Updated Dota 2 protobuf definitions (`proto-upstream.lock.json`, `dota_gcmessages_server_pb2`, and generated proto-field reference docs) to `SteamTracking/Protobufs@9c04e168fd09` (#393).

- Optimized `gem-core` `FieldState` storage, access paths, and collector update signatures (depth-1–3 specialized `FieldState::set`/`set_hot` with compact `HotValue` scalar writes and in-place same-variant slot overwrites, non-ping-ponging `FieldReader` `updated_paths` swap without baseline copies, serializer-sized initial root capacity, 3-component `FieldPath` signature hashing with single-register `path_sig` prefiltering, and exact 6-leaf `TeamPaths` counter matching) while preserving `#![forbid(unsafe_code)]`, public APIs, and exact output parity.
- Reduced `gem-core` outer/inner wire copying and field-path decoding overhead (`BitReader` lazy-refill fast paths and fused entity-header reads, register-local `FieldPath` Huffman loop with 16 inlined real-world opcodes, zero-copy `CDemoPacket`/`CDemoFullPacket`/`CsvcMsgPacketEntities`/`CnetMsgTick` wire slicers with `prost` fallback, zero-memset reusable slab/frame buffers with aligned inner-message borrowing, `SerializerId` `GameRules` lookup, depth-3 `FieldReader` fast paths, and batched `AnglePitchYaw` decoding) without altering `FieldState` layout or output parity.
- Optimized the `gem-core` core decode hot loop (`BitReader` single-load 57–64-bit refill and direct bit-buffer varint/`UBitVar` decoding, 10-bit `FieldPath` Huffman prefix table and inline opcode dispatch, compact 8-byte `HotField` schema tables with depth-1/2 `FieldReader` fast paths and inline `HotCodec` decoding, and reusable `InnerMessageBuffer` slab unpacking) without altering `FieldState` layout or output parity.
- Reduced `gem-core` entity-collector overhead across dispatch, visibility, neutral camps, gold ledger, ward owners, player snapshots, couriers, and draft tracking using serializer-indexed tables, 64-bit `FieldPath` update signature prefilters, deduplicated canonical-hero state, direct `EntityNames` table caching, and lazy post-horn team materialization while preserving output parity.

## [0.17.0] - 2026-12-09

End-to-end throughput, memory, and OpenDota-parity release. Four coordinated
optimization passes — precomputed collector dispatch masks and stack bitsets in
`gem-core` (#390), moving the post-parse assembly/combat/fight pipeline into
`gem-core::post_parse` with direct PyO3 entry materialization (#392),
subprocess worker pools for `parse_many_to_parquet()` (#391), and columnar
DataFrame builders with streaming PyArrow Parquet export (#394) — cut
single-worker `gem.parse()` wall time across a 63-match (`5.86 GiB`) GCE
`c3-standard-8` corpus by **53.1%** (`297.66 s → 139.53 s`, **2.13×** faster at
`43.0 MiB/s`, peak RSS `-53.9%` from `940.2` to `433.4 MiB`), 8-worker
`gem.parse_many()` by **59.0%** (`108.01 s → 44.27 s`, **2.44×** faster at
`135.5 MiB/s`, `85.4 matches/min`), and 4-worker `gem.parse_many_to_parquet()`
by **80.4%** (`228.80 s → 44.95 s`, **5.09×** faster at `133.4 MiB/s`, aggregate
tree RSS `-17.2%` from `2109.1` to `1746.2 MiB`), reaching **154.4 MiB/s**
(`97.3 matches/min`, `38.83 s` total) with 8 Parquet workers.

On the schema and correctness side, 0.17.0 adds `ParsedPlayer.assists_log`
(`AssistLogEntry` and the `player_assists_log` core DataFrame table), per-minute
`tower_damage_t_min` and `camps_stacked_t_min` counter series plus
counter-backed `total_hero_damage_t_min`, non-finite float filtering at
ingestion, the reproducible GCE + GCS cross-parser benchmark suite
(`benchmarks/cross_parser/`), and landing-page / docs polish.

Upgrading from 0.16: no breaking API or schema changes. JSON `schema_version`
remains `4`; additions are additive (`assists_log`, `tower_damage_t_min`,
`camps_stacked_t_min`, `player_assists_log`, and new `players_minute` columns).

### Added

- **Cross-parser GCS+GCE benchmark suite** (`benchmarks/cross_parser/`, #389):
  reproducible GCE `c3-standard-8` harness comparing `gem` (single- and
  multi-worker parse and Parquet) and `gem-core` against `source2-demo`, `manta`,
  `clarity`, and `odota/parser` across micro and 63-match corpus tiers.

- **Landing-page install command switcher (`pip` / `poetry` / `uv`)**: replace
  the single `pip install gem-dota` copy pill on `site/src/pages/index.astro`
  with a toggleable switcher for `pip`, `poetry`, and `uv` that updates the
  displayed command and clipboard payload (`site/src/lib/code-blocks.ts`,
  `site/src/styles/home.css`).

- **Per-player `assists_log` (`AssistLogEntry`, `player_assists_log`)**
  (HY-633, `odota/parser` `224db64f`, `dd4a3e53`, `792c1a69`): track per-tick
  `m_iAssists` counter increments in both `gem-core` and `PlayerExtractor`,
  surface `CMsgDOTACombatLogEntry.assist_players` on S2 `DEATH` entries, pair
  each assist with its same-tick counted hero death onto
  `ParsedPlayer.assists_log` (breaking ties via `killer != assister` and
  `assist_players`, flagging unresolved ties `ambiguous=True`), export the
  `player_assists_log` core DataFrame table, and compare `assists_log` in
  `scripts/audit_opendota_parity.py`.

- **Per-minute counter series (`tower_damage_t_min`, `camps_stacked_t_min`)**
  (#315, `odota/parser` `1794624c`, `38887d1c`): sample
  `m_vecDataTeam.%i.m_flTowerDamage` (rounded half-up) and `m_iCampsStacked` on
  minute boundaries onto `ParsedPlayer` (`[]` on replays lacking the counter)
  and export `tower_damage`, `hero_damage`, and `camps_stacked` columns in the
  `players_minute` DataFrame.

- **Per-page meta descriptions and README fight-player preview**: extract
  per-page `<meta name="description">` and Open Graph / Twitter Card
  descriptions in `DocLayout.astro` from frontmatter or the opening prose
  paragraph (`site/src/lib/description.ts`), and embed a screenshot of the
  interactive fight player in `README.md`.

### Changed

- **Columnar DataFrame builders and streaming PyArrow Parquet export**: replace
  per-row `dataclasses.asdict()` / `deepcopy()` materialization in
  `gem.results.dataframes` with direct columnar extractors (single-pass
  extractors for `combat_log`, `entity_visibility`, `hero_visibility_events`,
  and `courier_snapshots`; cached `attrgetter` column extraction for flat
  dataclass tables; direct list-extend builders for series tables) feeding a
  PyArrow `pa.Table` fast path with a NumPy/pandas nullable extension-array
  fallback when `pyarrow` is absent, and stream `gem.to_parquet()` one table at
  a time directly via `pyarrow.parquet.write_table()` with exact `b"pandas"`
  schema metadata. Cuts `build_dataframes()` and `to_parquet()` by ~92%
  (~13× faster), end-to-end `parse_to_dataframe()` / `parse_to_parquet()` by
  ~67% (~3.1× faster) with up to ~37% lower peak RSS, and 4-worker
  `parse_many_to_parquet()` wall time by ~68% (3.1× faster) with identical
  schemas, dtypes, and cell values.

- **Rust post-parse pipeline and direct PyO3 record materialization**: move the
  post-parse replay pipeline (combat-log starting-item interleaving, pre-horn
  backfill, rune retiming, `CombatAggregator`, kill categorization, non-hero
  kill crediting, assist pairing, `SmokeExtractor` + `VisionModifierExtractor`
  with binary-searched snapshot lookups, player dense/minute/interval series,
  advantage curves, lane heatmap/assignment/advantage, buybacks, gold ledgers,
  ward logs/maps, objectives + chat alignment, neutral camp killers/stacks,
  sweep-line `detect_fights`, and `detect_opendota_teamfights`) into
  `gem-core::post_parse` running inside `py.detach()`, eliminate ephemeral
  `PlayerStateSnapshot` PyO3 transfer for `gem.parse()`, and construct
  `CombatLogEntry`, `HeroVisibilityEvent`, and `EntityVisibilityEvent` directly
  in `gem-py` while preserving object identity and byte-identical output. Cuts
  Python/GIL post-parse overhead by ~74%, end-to-end `gem.parse()` time by
  ~32–33%, and 4-worker `gem.parse_many()` wall time by ~53% (scaling from
  1.74× to 2.55× on 4 cores).

- **Multi-process worker pool for `parse_many_to_parquet`**: execute both
  replay parsing and Parquet DataFrame export inside dedicated worker
  subprocesses (`python -m gem.replays._worker`) when `workers > 1` (running
  in-process for `workers == 1`), breaking the Python GIL bottleneck across
  match assembly and `build_dataframes()` while staying safe from `<stdin>`,
  unguarded scripts, and multithreaded parents across macOS, Linux, and
  Windows. Workers cap BLAS/OpenMP/PyArrow threads to 1, release unused Arrow
  buffers between replays, recycle after 32 replays to bound long-batch RSS,
  and serialize duplicate replay stems without cross-process races.

- **Native collector dispatch and hot-path optimizations**: precompute
  per-serializer collector dispatch masks and flat `Vec` lookup tables in
  `gem-core`, cache resolved `FieldPath`s in the courier, ward, and visibility
  controller collectors, replace heap-allocated visibility word sets with
  stack bitsets and XOR bit-diff emission, gate `m_vecDataTeam` re-reads on
  modified root paths, and inline `FieldPath` equality/hashing — cutting full
  native collector overhead by ~76% and end-to-end `gem.parse()` wall time by
  ~23–30% with byte-identical output.

- **Upstream reference pin bump (`odota/parser`)**: advance the pinned
  `odota/parser` revision in `upstream-refs.lock.json` and `CLAUDE.md` to
  `3ed84066`.

- **Landing page copy and favicon cache-busting**: tightened wording across the
  Astro docs home page (hero lede/facts rail, chapter intros, Figure 1–3
  captions and camp legend, recipe cards, and Chapter 04 start cards) and
  appended a build-time SHA-256 query parameter (`FAVICON_HASH`) to the favicon
  link in `site/src/layouts/BaseLayout.astro`.

- **Logo and README banner**: replaced the glossy hexagonal logo (`site/public/logo.svg`
  and `site/public/favicon.svg`) with the flat-faceted Luminous River-Cut Prism mark,
  and regenerated the README banner (`site/public/gem-readme-banner-wordmark-subtitle-spaced.png`)
  with the new mark.

- **Counter-backed `total_hero_damage_t_min`** (#315, `odota/parser`
  `fbfac677`): populate `ParsedPlayer.total_hero_damage_t_min` from
  `m_vecDataTeam.%i.m_flHeroDamage` (rounded half-up) on minute boundaries when
  present, falling back to the combat-log sum on older replays without the
  counter (dense `PlayerTimeSeries.total_hero_damage_t` stays on the combat log).

- **Recipe findings before code**: move `## On one match` and `## Across the
  fixtures` ahead of `## The recipe` across the ten cookbook recipe pages so
  readers see the match findings before the full Python script.

- **README and docs-site sync for v0.17.0**: refresh `README.md`,
  `site/src/pages/index.astro`, `site/src/content/docs/architecture.md`,
  `site/src/content/docs/deep-dives/parser-performance.md`,
  `site/src/content/docs/deep-dives/rust-kernel-plan.md`,
  `site/src/content/docs/deep-dives/index.md`, `src/gem/replays/README.md`,
  `site/src/content/docs/reference/batch.md`,
  `site/src/content/docs/reference/dataframes.md`, the Quickstart / Match Data /
  Time-Series / JSON guides, and `site/src/content/docs/changelog.md` with the
  Rust `post_parse` / subprocess Parquet / columnar DataFrame pipeline,
  `assists_log`, `gold_ledger`, and verified GCE `c3-standard-8` benchmark
  numbers, and fix `scripts/generate_api_reference.py` to retain inherited
  public methods (`PlayerExtractor.time_series` / `minute_time_series`).

### Fixed

- **Non-finite float guards at ingestion** (`odota/parser` `c7f45dad`): drop or
  default `NaN` and `±Infinity` values on entity coordinates (`m_vecX`/`m_vecY`),
  hero mana, `m_flTeamFightParticipation`, and Source 2 combat-log float fields
  (`stun_duration`, `location_x`/`location_y`, modifier durations, and
  `timestamp_s` on direct S2 combat-log decoding; full replay parses continue
  rejecting non-finite clock timestamps) across both `gem-core` and the Python
  parser, preventing poisoned `stuns_dealt` totals and strict `to_json()`
  failures.

## [0.16.0] - 2026-12-06

Bundled Rust replay ingestion (`gem-core` + PyO3 `gem-py`, HY-615) replaces
the pure-Python decode loop behind `gem.parse()`, `parse_to_*()`, `parse_many()`,
and the CLI, cutting end-to-end wall time by **16.6×–20.4×** (3.5–3.8 s on
typical 38-minute replays, down from 62–77 s) and lowering peak RSS by
**11–17%** below Python while keeping byte-identical `ParsedMatch` output.
`parse_many()` and `parse_many_to_parquet()` now scale across GIL-releasing
worker threads without multiprocessing or pickling overhead, and prebuilt
`cp310-abi3` wheels ship across five platforms (Linux x86-64/ARM64, macOS
ARM64/Intel, Windows x86-64).

Upgrading from 0.15: no Python API or schema breaking changes. `ParsedMatch`,
DataFrame/Parquet schemas, and JSON `schema_version` 4 stay the same, and the
low-level Python `ReplayParser` remains available for custom callbacks.
Prebuilt wheels include the compiled native extension; building from source
requires Rust 1.85+.

### Added

- **Bundled Rust replay engine and collectors** (`gem-core` + `gem-py`,
  HY-616–HY-632): streams `.dem` frames from disk via `DemoReader`, decodes
  compressed replay frames, send-table schemas, field decoders, all 40 Huffman
  field-path operations, entity deltas, string tables, game events, pause-aware
  game clock, Source 1/Source 2 combat logs, postgame summaries, and all public
  extractors in native Rust with `Arc<str>` interning and chunked PyO3 bridge
  draining.

- **Threaded Rust batch parsing** (HY-630) releases the GIL during replay
  ingestion and works from stdin and scripts without a `__main__` guard.
  Parquet export keeps one outstanding replay per worker.

- **Docs site copyable install pill and social-preview metadata**: the home
  page hero turns `pip install gem-dota` into a click-to-copy pill button, and
  `BaseLayout.astro` emits Open Graph and Twitter Card tags using the README
  banner image.

- **GCS corpus tooling reliability and progress output**:
  `scripts/collect_hardening_corpus.py` and `scripts/run_hardening_corpus.py`
  raise the default `gcloud storage` timeout to 900s (`--gcs-timeout`), add
  `--parallel-uploads` for faster large-replay uploads, stream replay downloads
  with a `--download-timeout` wall-clock cap (default 300s), and flush live
  per-match progress during collection and evaluation.
- **Item-targeted discovery and coverage tracking for the GCS hardening corpus**:
  `scripts/collect_hardening_corpus.py` adds `--item`, `--item-limit`,
  `--item-days`, and `--min-item-matches` for OpenDota Explorer item discovery
  (partitioned across requested items with greedy set-cover selection), plus
  `--backfill-items` to populate `item_keys` on existing `corpus/index.json`
  entries from OpenDota JSONs without downloading `.dem.bz2` archives.
  `scripts/run_hardening_corpus.py` reports `distinct_items` in the sweep
  summary and `summary.json`.

### Fixed

- **Raw outer-frame size limit and corrupt-stream resilience** (HY-615): reject
  raw outer frames claiming more than `MAX_OUTER_FRAME_BYTES` (64 MiB) before
  allocating buffers (closing an unbounded allocation path on corrupt streams
  and pipes), and cover mutated/truncated `.dem` headers and payloads with a
  deterministic non-panic test in `gem-core`.

- **Docs site mobile navigation and stale documentation**: wire `<Sidebar>` on
  `/` (mobile-only) and `/404.html` so the mobile hamburger menu opens on both
  pages; fix the stale parse-time claim in `guides/04_match_data.md`, remove
  stale report/`map-context` references, document `gem.fetch_replay()` in
  Quickstart and `--include gold_ledger` in the CLI guide, add the missing Camp
  Stacks recipe in `README.md`, clarify 7.41 map graphic vs. 7.41/7.42 camp
  catalog coverage, and link to the parser performance study.

### Changed

- **Packaging and release-build hygiene** (HY-615): move `protoc-wheel-0` from
  runtime dependencies to the `dev` dependency group (needed only for
  regenerating protobuf schemas), and strip symbols with thin LTO in
  `[profile.release]` for smaller native wheels.

- **Streaming replay ingestion and draining PyO3 bridge** (HY-615): stream
  `.dem` frames from disk in `gem-core` instead of buffering the full file,
  intern repeated string-table/combat-log/snapshot names with `Arc<str>` and a
  PyO3 `str` cache, release entity/string-table state immediately after
  extraction, and drain collector records in chunked positional tuples rather
  than per-row dictionaries. On the four full cutover fixtures, end-to-end
  wall time improved to 2.82–7.95 s (**16.6×–20.4×** faster than Python) and
  peak RSS dropped 41–51% from the initial cutover to **11–17% below Python**
  (223–476 MiB), with byte-identical output.

- **Rust parser cutover** (HY-632). The public parse helpers and CLI use the
  bundled Rust engine. The Python `ParsedMatch` and export schemas stay the
  same, and the low-level `ReplayParser` remains available for custom extractor
  callbacks.

- **Native wheels** (HY-631) include the Rust backend for CPython 3.10 and newer
  on Linux x86-64 and ARM64 (glibc 2.28+), macOS ARM64 and Intel, and Windows
  x86-64. Building from the source distribution requires a Rust toolchain.

- **README and docs-site positioning and navigation**: tighten `README.md`
  install instructions, add a "Beyond the scoreboard" snippet and "When to use
  gem" comparison (hosted APIs vs. Manta/Clarity vs. gem), highlight
  interactive recipes on the home page alongside the 57-match 7.42 OpenDota
  parity proof, reorder the Guide and Reference sidebars to put consumer APIs
  first, group the Recipes index by theme with view labels, and shorten Figure
  3's live playback caption.

## [0.15.0] - 2026-11-25

Full patch 7.42 support and broad pro + ranked-pub hardening. Bundled constants,
neutral camps, fountain anchors, Tormentor drops (`TormentorKill.drops`), and
the 7.42 map are updated while preserving 7.41 backward compatibility. The gold
ledger reads `summon_kill_gold`, `midas_gold` (verified exact on Hand of Midas
replays), and the experimental gold fields. Hardened against a 57-match /
127-hero tournament + ranked-pub corpus: hero swaps in Ranked All Pick,
tower- and creep-finished kills in `kills_log` (`odota/parser` `a6e8dbf3`),
Spirit Bear exclusion (`8d6ea0c2`), authoritative `CMsgDOTAMatch.tower_status`
T4 bitmasks, pre-horn combat-log timestamps and `max_hero_hit`, Source 2
`CUserMessageSayText2` chat messages, odd-tick pause baselines, and gated
first-blood objectives.

Upgrading from 0.14: no breaking changes. JSON output stays `schema_version` 4
and Python 3.10+ support is preserved.

### Added

- **Tormentor drops** (HY-578): `TormentorKill.drops` lists the items each
  Tormentor carried, also as a `drops` column on the objectives table. On patch
  7.42 that is a Greater Horn of Battle (`"horn_of_battle_greater"`), plus an
  Aghanim's Shard (`"aghanims_shard"`) from the second Tormentor on; on 7.41, an
  Aghanim's Shard. They are read from each Tormentor's own inventory while it is
  alive, so a bought Aghanim's Shard is never counted, and two Tormentors alive at
  once each keep their own. On 7.42 the first Tormentor's
  `killer_player_id` is `-1`: its chat event names no player (OpenDota stores the
  same), while `killer` still names the last hitter.
- **The gold ledger reads the newer gold sources** (HY-575):
  `GoldLedgerSnapshot.summon_kill_gold`, `midas_gold` (new in patch 7.42),
  `experimental_gold` and `experimental2_gold`, also in the `include="gold_ledger"`
  tables. Each is `None` on a replay whose schema lacks the field. With summon-kill
  gold counted, the earned sources now sum to total earned gold for every player
  on the fixtures; they fell short by up to 1,839 gold on 7.42 replays and on one
  7.41 replay.
- **The patch 7.42 map** (`assets/maps/Game_map_7.42.jpg`, 2400 × 2259, 1.3 MB).
  It has the 7.41 map's framing, so `gem.catalog.map`'s calibration places
  replay positions on it as it is; `assets/maps/README.md` records its source and
  checks. `scripts/render_camp_zones_overlay.py --patch 7.42` draws 7.42's camps
  on it.
- **`gem.catalog.camps_on_patch(patch)`** gives one patch's 28 camps from the
  camp catalog, and **`gem.catalog.fountains_on_patch(patch)`** gives one
  patch's fountain positions from `map_constants.json`.
- **Docs pages show where you are and can link to any section** (HY-417). The
  "On this page" outline marks the section on screen as you scroll, the sidebar
  marks the current page with an accent bar, and each h2–h4 shows a `#` link on
  hover or keyboard focus.
- **Code blocks on the docs site say what they are** (HY-418). Each block shows
  its language in the corner (plain text blocks show none), and a block
  imported from a file shows the file's path in a bar above it. A block whose
  lines run past the right edge fades out there until it is scrolled to the
  end. In the dark theme, blocks are a step lighter than the page so they stand
  out. The home page's example matches and gains the copy button.

### Changed

- **The OpenDota parity audit tracks known upstream parser bugs** (HY-576):
  `scripts/audit_opendota_parity.py` now reads `opendota_known_bugs` from
  `tests/fixtures/opendota/manifest.json`, writes `known_bug` in `--json-out` as
  a map from match IDs to sorted event-identity lists, and prints per-match
  counts at the bottom of the text report.
  `9098298585` is annotated for `meepo-aegis-reincarnation` (`1733 s`, Dragon
  Knight on Meepo): `odota/parser` consumes Meepo's Aegis on the first
  `meepo_divided_we_stand` self-death before checking for suicide, so its JSON
  records a kill the scoreboard does not count. Stripping only that pinned kill
  keeps gem's `will_reincarnate` rule while still checking every other kill.
- **The test fixtures are patch 7.42 replays** (HY-574). Seven BLAST SLAM IX games
  replace the 7.41 set: the tournament's shortest (25 min, canonical) and longest
  (73 min, stress), three near its 41-minute median, the Dark Seer game, and one
  with a stolen Aegis. One 7.41 replay (8974053011) stays for the 7.41 camps, its
  denied Aegis and its Dark Seer illusions. Fixture roles are named by role
  (`SHORT_MATCH_ID`, `long_parsed_match`, …) rather than by tournament, and the
  tests that needed a particular event moved to a fixture that has it. The
  farming-route and Roshan conversion corpora are regenerated; 8974053011's
  entries, the one replay in both sets, are unchanged. The 12 retired replays
  stay in the manifest as `deprecated`, each pointing at the fixture that took
  over its role; their OpenDota JSON is removed.
- **The docs site's details are tidier** (HY-419). Links and buttons ease into
  their hover colours, the home page's start cards lift and its recipe columns
  mark their top on hover, the previous/next links carry arrows, and callouts
  are tinted with their colour. The search button matches the other top-bar
  buttons, the version is a badge, the sidebar and outline have thin
  scrollbars, and the outline now follows the text column at the sidebar's gap
  instead of sitting at the page's right edge. Nothing moves with reduced motion.
- **The stacks recipe's figure follows one stack or one player** (HY-389). Each
  player's stacks are a row on the game clock, each stack a bar as tall as its
  creeps and split by who killed them (the stacker, a teammate, the enemy, a lane
  creep, or no player), in place of the flows and the dot timeline. Rows go by
  stacker or by killer, over the first 30:00 or the whole match. Picking a stack,
  a camp or a player shows its stacks in the rows, on the map and in the table,
  and lists them beside the map. The site export's `stacks.json` no longer
  carries `flows`; the rows come from each stack's `cleared`.

### Fixed

- **Source 2 `CUserMessageSayText2` chat messages are emitted in `match.chat`**:
  `ReplayParser` previously subscribed only to `CDOTAUserMsg_ChatMessage` (612)
  and dropped `UM_SayText2` (118, `CUserMessageSayText2`), which carries
  console `say` lines, pre-game lobby/admin chat, and automated chat macros
  (verified on pro match `9098185996` and ranked matches `9104687052` and
  `9104703948`). Sender slot resolution reads `m_nPlayerID` / `m_iPlayerID` /
  `m_iPlayerOwnerID` from `entity_manager.entities[entityindex]`, preserving
  broadcaster/admin slots (e.g. slot 11) and matching `odota/parser`
  `Parse.java` `onAllChatS2`.
- **Pre-horn combat-log entries backfill `game_time_s` from their server
  timestamp**: pre-horn `CombatLogEntry` records arrive before the 0:00
  `GAME_IN_PROGRESS` anchor is known, so `entry.game_time_s` stayed `None` and
  downstream projections (`purchase_log`, `purchase_time`, `first_purchase_time`,
  `kills_log`, `max_hero_hit`, `opendota_teamfights`) fell back to rounding the
  2-tick replay packet tick — drifting by 1 second whenever `timestamp_s` sat
  just below `.5`. Assembly now backfills pre-horn `entry.game_time_s` as
  `round(timestamp_s) - combat_log_start_s`, matching `odota/parser`
  `Parse.java`'s `flushLogBuffer()`.
- **Tower- and creep-finished hero kills are credited in `kills_log`**
  (`odota/parser` `a6e8dbf3`): when a tower or lane creep lands the killing blow
  on a hero while Dota 2 credits the kill to an enemy hero on the scoreboard,
  `PlayerExtractor` now tracks per-tick `m_iKills` / `m_iDeaths` increments on
  `CDOTA_PlayerResource` and assembly pairs unmatched kill increments with
  same-tick non-hero-attacker deaths in `ParsedPlayer.kills_log` (without
  altering `killed` or `killed_by`). `RULE_CHANGES` in
  `scripts/audit_opendota_parity.py` also records `a6e8dbf3`.
- **First-blood objectives are no longer fabricated when the replay emits no
  `CHAT_MESSAGE_FIRSTBLOOD`**: when a match's first hero death is a
  creep/tower-finished kill that produces `CHAT_MESSAGE_HERO_KILL` without
  `CHAT_MESSAGE_FIRSTBLOOD` (observed on ranked matches `9104686971` and
  `9104703948`), `_first_blood_death` now returns `None` instead of falling back
  to the earliest combat-log death, matching OpenDota's `objectives` timeline.
- **Hero swaps in Ranked All Pick resolve to the post-swap hero**: assembly now
  reads each player's `hero_name` and `team` from their last snapshot instead of
  their first (matching OpenDota's `CreateParsedDataBlob.processMetadata`, where
  later intervals overwrite `hero_to_slot`). This fixes swapped `hero_name`,
  `hero_id`, `find_player()`, and downstream `fights`/`opendota_teamfights`
  player-slot attribution (verified on ranked match `9104703948`, where slots 6
  and 7 swapped Marci and Broodmother).
- **End-of-game tower status bitmasks match Steam GC when one Tier-4 tower
  falls**: both Tier-4 towers share the combat-log NPC name `..._tower4`, so
  reconstructing `tower_status_radiant` / `tower_status_dire` from tower kills
  alone could clear bit 9 instead of bit 10 when only one Tier-4 tower was
  destroyed (observed on BLAST SLAM IX match `9099278768` and ranked match
  `9104678882`). `_apply_match_details_match_scalars` now overlays
  `tower_status_radiant` and `tower_status_dire` from the embedded
  `CMsgDOTAMatch.tower_status` postgame summary when present, keeping the
  tower-kill reconstruction as fallback for incomplete replays.
  `barracks_status_*` continues to use combat-log reconstruction because
  Valve's embedded `CMsgDOTAMatch.barracks_status` repeats Radiant's mask for
  both teams.
- **Pre-horn `max_hero_hit` timestamps use the finalized game clock**: when a
  player's largest hero hit occurs before the 0:00 horn (e.g. an early abandon),
  `entry.game_time_s` is `None` during streaming because `game_start_tick` is
  not yet known, causing `ParsedPlayer.max_hero_hit["time"]` to hold raw engine
  `timestamp_s` instead of negative game-clock seconds. Assembly now resolves
  the winning hit's tick against `GameClock` once finalized, matching OpenDota.
  `scripts/audit_opendota_parity.py` also normalizes absent/null `xp_start` and
  `xp_end` fields on pre-horn `teamfights` entries to match OpenDota's Gson
  null-omission.
- **Lone Druid's Spirit Bear is excluded from hero-kill projections**
  (`odota/parser` `8d6ea0c2`): Dota 2's combat log flags the Spirit Bear
  (`npc_dota_lone_druid_bear*`) with `target_is_hero=True`, even though killing
  it is not a hero kill on the scoreboard. `detect_fights`, `_first_blood_death`,
  the `smoke_to_kill` cookbook recipe, and `scripts/audit_opendota_parity.py`'s
  `kills_log` projection now require `target_name.startswith("npc_dota_hero_")`
  so Spirit Bear deaths do not open spurious fights, claim first blood, or leak
  into OpenDota-shaped `kills_log` (while remaining in `ParsedPlayer.kills_log`
  and `killed`, matching OpenDota's `killed` map). `RULE_CHANGES` in the parity
  audit also records `8d6ea0c2`.
- **Ward removal times match OpenDota across odd-tick pauses** (HY-577):
  `GameClockTracker.track_pause` now records the last unpaused
  `m_nTotalPausedTicks` as the baseline for a new pause instead of the value on
  the first `m_bGamePaused=True` packet (which can already be incremented by 1
  when a pause starts on an odd tick between 2-tick packets). On paused fixture
  9098298585 this eliminates the 1–3 tick cumulative drift that pushed 8
  `obs_left_log` and `sen_left_log` entries 1 second later than OpenDota.
- **Dire fountain anchor updated for patch 7.42** (HY-579): 7.42 moved the Dire
  `CDOTA_Unit_Fountain` entity 256 units west and 256 units south, from
  `(23792, 23232)` to `(23536, 22976)`, while the Radiant fountain stayed at
  `(8928, 9446)`.
  `map_constants.json` now records per-patch positions in `fountains_by_patch`
  (exposed via `gem.catalog.fountains_on_patch(patch)`) and sets the top-level
  `fountains` entry and `gem.analysis._shared`'s fallback literal to 7.42's
  position. Normal `region_of` output is unchanged (the fountain anchors are
  only used for its degraded bisector fallback).
- **7.42's neutral camps are in the camp catalog.** 7.42 moved four camps toward
  the map's rims: both small flooded camps and two medium camps, the mediums to
  where the Twin Gates stood. On a 7.42 replay their creeps had no camp (83 on
  match 9101479361), so `neutral_creeps`, `camp_stacks` and the farming routes
  missed them. `camp_zones.json` (version 5) now spans 7.41 and 7.42: camps 5, 8,
  21 and 26 are 7.41 only, and the new positions are camps 29–32, 7.42 only, so
  a 7.41 replay keeps its camp IDs. A camp on some patches only lists them in
  `patches`. Each new camp's type is its spawner's `m_Type` and its owner the
  combat log's `neutral_camp_team`, both checked on the 7.42 fixture. The farming
  routes and the camp audit use the camps whose spawners produced creeps in the
  replay, so a 7.41 position never claims a 7.42 replay's farming; the docs
  site's figures and the README banner draw the 7.41 camps on the 7.41 map.
  A farming route's `camp_map_patch` and `camp_topology_patch` are now the patch
  those camps share (`"7.41"` or `"7.42"`), and `None` when the match has no
  `neutral_creeps` to tell (JSON written before gem recorded them), where they
  used to be the catalog's single patch.
- **Patch 7.42 replays match OpenDota again.** A BLAST SLAM IX match
  (9101479361), now a regression fixture, showed four differences:
  - **The bundled constants know 7.42.** `items.json`, `abilities.json`,
    `heroes.json` and `ancients.json` are rebuilt from dotaconstants `0b0b4a68`
    (10.9.0): 24 new items such as both Horns of Battle, 87 new abilities, and
    Meepo as a universal hero. dotaconstants now lists the ogre seals as
    ancients (they die in ancient camps on 7.42), so their kills count in
    `ancient_kills`, as OpenDota's do. `scripts/build_constants.py`
    keeps items and abilities a new patch drops, since 7.41 replays still buy
    `recipe_harpoon` and `desolator_2`. A renamed item keeps its ID, which
    resolves to the current name: 292 is now `stygian_desolator`.
  - **Damage with no source is keyed `dota_unknown` in `damage_taken`**, as
    OpenDota keys it and as gem's `killed_by` already did, instead of `""`. The
    7.42 fixture has such damage, 1 at a time from 31:46, and 7.41 match
    9040268873 has some too.
  - **A first purchase at exactly 0:00 keeps its time.** OpenDota used to
    replace it with the item's next purchase, and gem copied that, until
    odota/core `7d32aef0` (14 October 2026) kept it. Fixture JSON fetched before
    that change is marked with `opendota_json_predates: ["7d32aef0"]`, and the
    parity audit reports its `first_purchase_time` as stale.
  - **`gold_t[0]` includes gold paid at 0:00.** OpenDota reads its 0:00 interval
    when its tick-start clock reaches the game start, one network tick after the
    replay's own clock does. In the 7.42 fixture every player earns 1 gold on
    that tick, so OpenDota's `gold_t[0]` is 1 where gem's was 0; gem's
    minute-zero read now uses the same clock.
- **The docs site's home page has room above and below its hero on phones**
  (HY-416). At 760px and narrower, the hero's heading started right under the
  top bar and its facts ran into the first chapter, because the narrow-screen
  side padding also reset the top and bottom.

## [0.14.0] - 2026-10-26

Draft hero IDs are right, and entity fields decode as manta and Clarity decode
them: `HeroID_t` and `PlayerID_t` are signed (draft IDs read double), and
`int64`, `BloodType`, `HSequence`, `Quaternion` and the other types they map
read as they read them. gem follows OpenDota's August 2026 rules for Aegis
reincarnations and for kills by an illusion of the victim, and a replay that
declares an encoding gem doesn't decode stops with a named error instead of
decoding wrong values. New facts: every neutral camp creep and every camp stack
(`ParsedMatch.neutral_creeps`, `ParsedMatch.camp_stacks`), with a stacks recipe
on the docs site.

Upgrading from 0.13: the HTML report (`gem.reports`, `python -m gem reports`)
and `VisionSource` are removed, as 0.13 announced; the report's views are
recipes on the docs site, or pin `gem-dota<0.14`. Plotly, Pillow and ipykernel
are no longer installed with gem. Draft `hero_id` values halve (they now equal
OpenDota's), and raw `HeroID_t`, `PlayerID_t` and `HSequence` reads through the
entity API change. JSON output stays `schema_version` 4; files written by 0.13
load, keeping their doubled draft IDs. Python 3.10+ support is preserved.

### Added

- **Camp stacks and camp creeps as facts** (HY-150): `ParsedMatch.camp_stacks`
  (`gem.CampStack`) and `ParsedMatch.neutral_creeps` (`gem.NeutralCreep`).
  - Every creep a neutral camp spawned, with its camp (`camp_zones.json` id), spawn
    and death ticks, and its killer. A lane creep as the killer is a pull.
  - Every stack: a camp that spawned a wave while an earlier wave was alive and that
    the game counted in `m_iCampsStacked` (OpenDota's `camps_stacked`), with the
    camp's tier, the creeps and waves alive, and the credited player.
    `player_exact` says whether the credit left no choice or the camp was matched
    by sampled position. A lone straggler outside its camp lets the camp respawn
    uncounted; that is not a stack (15 and 11 such spawns on 8855188139 and
    8974053011, none on the other fixtures).
  - The combat log's `NEUTRAL_CAMP_STACK` type never appears in these replays; the
    facts come from the camp spawners and the creeps' `m_hNeutralSpawner`. On all
    10 local fixtures every player's stacks equal `camps_stacked`. Killers resolve
    for 95–98% of the creeps of non-flooded camps; the rest died on a tick another
    neutral died to someone else.

- **Recipe: who stacked each camp, who cleared it, and what did the stacks give?**
  (HY-379). `examples/cookbook/stacks.py` reads `match.camp_stacks` and
  `match.neutral_creeps`: every stack with its stacker, every stacked creep (the
  camp's creeps alive at the stack) with its killer and the gold it gave (the
  killer's neutral-kill gold on its death tick, split over that tick's kills),
  who cleared each player's stacks, and each player's stacks, stacked creeps
  killed and gold. Supports are the two players per side with the fewest last
  hits at 10:00, a choice the recipe states. On the 9 fixtures, supports made 129
  of the 229 stacks, 41% of the stacked creeps were killed by their own stacker,
  and cores took 10% of their neutral gold from stacked creeps. Its page has a
  figure of the home page's match: who stacked for whom, the stacked camps on the
  map, when each stack was made, and each player's numbers.

### Changed

- **A replay that declares an encoding gem doesn't decode now stops with a named
  error instead of decoding wrong values** (HY-378). gem used to assume these;
  a future build that changed one would have shifted every later field silently,
  as `fixed8` did (HY-177). On the local fixtures every check passes or does not
  apply, and output is unchanged.
  - The coordinate, normal and angle sizes the send tables declare from build 6956
    (`coord_size_params`) must be the ones gem reads (coord 14+5 bits, normal 11,
    angle 20); otherwise `UnsupportedReplayError` names the parameter and both
    values.
  - A field whose encoder names one of the server's quantized-float aliases
    (`quantized_float_encoder_aliases`, `origin_cell_offset` from build 6956)
    takes the alias's bit count, flags and range; it used to read 32 raw bits. A
    field that declares its own settings and disagrees with the alias is refused.
  - A field the send tables flag as a signed enum (`is_signed_enum`) that gem would
    read unsigned is refused.
  - A variable-length field longer than Clarity's limit at its elements'
    field-path depth (4,096 for a top-level field, 2,048 one level down, …) raises
    `EntityStateError` as a decoder desync, as Clarity does, instead of growing the
    entity's state.
- **`scripts/audit_opendota_parity.py` reports mismatches against OpenDota JSON
  older than a rule change as stale, apart from gem's mismatches** (HY-238).
  OpenDota does not re-parse a match it has already parsed, so the JSON of the 7
  fixtures it parsed before odota/parser `efe5794b` (August 2026: an Aegis
  reincarnation is no longer a death) cannot be refreshed. Their manifest entries
  now carry `opendota_json_predates: ["efe5794b"]`, and the audit counts their
  `teamfights`, `kills_log`, `killed` and `killed_by` mismatches (3 fixtures)
  apart from the field's total. Every other field is compared as before.
- **The fixture corpus gains three post-TI2026 matches and drops 8821954344.**
  9018736585 (PGL Wallachia Season 9 final, 25 min), 9040578015 (BLAST SLAM VIII
  grand final, game 4, 57 min) and 9038120227 (BLAST SLAM VIII playoffs, 65 min)
  have OpenDota parses made after `efe5794b`, so the parity audit compares every
  field on them. No pytest test parses them; the integration suite takes as long
  as before. 8821954344, a deprecated DreamLeague replay OpenDota never parsed,
  is removed from the manifest, and the runes recipe's example of a buff longer
  than usual now comes from 8855242704.
- **The offline integration tests parse each replay once and run on 4 workers**
  (HY-383). A run used to parse 25 whole replays; the canonical one alone
  was parsed 9 times by tests that ran their own parser.
  - A new `corpus` marker (still `slow`) holds the OpenDota parity checks the
    parity audit repeats on every fixture: chat-event times (`runes_log`,
    `objectives`), the interval arrays, the hero-name combat dicts, and the gold
    ledger on 8855242704 and 8856501050. Run them with the audit:
    `uv run pytest -m corpus -n 4 --dist loadgroup`. The `integration` tier now
    parses 10 replays.
  - `canonical_replay_pass` (`tests/conftest.py`) runs the parser once over the
    canonical replay for the tests that read the parser or its extractors
    directly. The camp-spawner check stops after the tick the spawners appear.
  - pytest-xdist joins the dev dependencies. Run `uv run pytest -m "integration
    and not network" -n 4 --dist loadgroup`: a collection hook puts every test
    that shares a parsed replay on one worker, so it is parsed once.

### Removed

- **The HTML report** (HY-137), deprecated in 0.13: `gem.reports`
  (`build_html_report`, `write_html_report`, `ReportOptions`, `ReportAssets`,
  `fetch_match_icons`), the `python -m gem reports` command (it now exits with a
  pointer to the recipes) and `examples/match_report.py`. Its views are recipes on
  the docs site; the Match Reports page lists where each one went. Purchases and
  neutral items, buybacks and the draft have no recipe yet. To keep the report, pin
  `gem-dota<0.14`.
- **`VisionSource`**, deprecated in 0.13: the record type of the removed
  `estimate_vision`. `gem.assess_point_vision(...).sources` returns
  `PointVisionSource`. The deprecation helpers now name 0.15 as the default
  removal release.
- **Plotly, Pillow and ipykernel are no longer installed with gem.** Only the report
  used Plotly; Pillow (the map and banner scripts) and ipykernel (the notebook) move
  to the `dev` group.

### Fixed

- **Entity fields decode as manta and Clarity decode them** (HY-179, #314). gem
  now maps every field type manta `d4e46471` and Clarity `bd37eab0` map:
  - `int64` reads a 64-bit varint. A 32-bit read stops after 5 bytes, so a
    `m_nTotalDamageTaken` past 2^34 would have shifted the rest of the entity.
  - `BloodType` reads 8 raw bits (it agreed with a varint only below 128).
  - `HSequence` is the varint minus one, so `-1` means no sequence. Raw
    `m_hSequence` values read through the entity API drop by one.
  - `Quaternion` reads four floats, `CUtlBinaryBlock` a length and that many
    bytes, `CGlobalSymbol` a string and `ResourceId_t` a varuint64.
  - QAngle follows Clarity's `QAngleDecoderFactory`: `qangle_pitch_yaw` with a
    bit count of 0 or 32 and any 32-bit QAngle read raw floats, and
    `qangle_precise` reads 20-bit angles behind presence bits.

  No output changes on the local fixtures; the values seen there decode the same
  either way. The changes guard against desyncs on values or entities the
  fixtures don't contain.
- **Draft hero IDs are the real hero IDs** (HY-176). `HeroID_t` entity fields are
  zigzag-signed varints, as in Clarity and manta `0efe7e11`, but gem decoded them
  unsigned, so every ID read twice its value and the empty value `-1` read `1`.
  `ParsedMatch.draft[].hero_id` and the draft DataFrame's `hero_id` column were
  doubled; they now equal OpenDota's `picks_bans`. Hero names were already right:
  the draft extractor halved the ID before its `heroes.json` lookup, a workaround
  that is now removed. Raw `HeroID_t` reads through the entity API
  (`m_nSelectedHeroID`, `m_BannedHeroes`, `m_SelectedHeroes`, …) change the same
  way. JSON written by earlier versions keeps the doubled draft IDs when loaded.
- **Ward placers are no longer misnamed by a unit with no player** (HY-176).
  `PlayerID_t` fields (`m_nPlayerID`, `m_iPlayerID`, `m_iPlayerOwnerID`, …) are
  zigzag-signed too. gem halved the unsigned value, as OpenDota does, which reads
  the "no player" value `-1` as slot 0. On 8868259993 an Ember Spirit entity with
  `m_iPlayerID` -1 took slot 0's name, so five of player 0's observer wards named
  Ember Spirit as the placer instead of Winter Wyvern (`wards[].placer`,
  `obs_log[].placer`). Their `player_id` was already right, and no other output
  changes on the local fixtures. Raw `PlayerID_t` reads through the entity API now
  return the slot, or `-1`.
- **`python -m gem` runs from a pip install.** `rich`, which the CLI imports, was
  only a dev dependency, so the command failed with `ModuleNotFoundError: No module
  named 'rich'` outside a development checkout. It is a runtime dependency now.
- **`opendota_teamfights` follows OpenDota's reincarnation rule from August 2026**
  (HY-178, odota/parser `efe5794b`). A death that triggers a reincarnation is not
  counted: the holder's first death within 300 s of an Aegis pickup or steal
  (each pickup covers one death), or Wraith King's when his reincarnation
  modifier lands within 3 s or he is alive again within 4 s without a buyback.
  The old rule tracked a single Aegis holder and counted a hero's second Aegis
  reincarnation, so gem found an extra teamfight on 9040268873. On the local
  fixtures the deaths skipped are exactly those the game flags with
  `will_reincarnate`. OpenDota parses from before August still count some of them,
  so teamfights from older OpenDota JSON can differ by a death.
  `detect_opendota_teamfights` takes `aegis_pickups_s`, OpenDota's pickup seconds,
  which `gem.parse` passes.
- **A kill by an illusion of the victim counts** (HY-237, odota/parser
  `c206d0db`). An illusion of the victim (Dark Portrait, Disruption, Wall of
  Replica) carries the victim's unit name, so gem dropped its kill as a suicide.
  It is now credited to the illusion's owner in `kills_log`, `killed`,
  `killed_by` and `opendota_teamfights`, as OpenDota has done since August 2026.
  On 9039619076 Pangolier dies to Grimstroke's Dark Portrait at 2079 s; gem now
  matches OpenDota there on every audited field. The odota/parser pin moves to
  `5018d019`.

## [0.13.0] - 2026-10-13

Current replays parse again. Since Dota build 6951 (early October 2026), 0.12.0
stops a few minutes into every replay with a `BufferReadError`; this release
reads the new `fixed8` field encoding (#301). The interpretation layer
deprecated in 0.12 is removed: gem presents facts, and the new Recipes pages on
the docs site answer questions from them. New facts: every rune
(`ParsedMatch.runes`), hero HP and mana over time, and an experimental fight
timeline. `gem.analyze` is about 20 times faster, and the docs site is rebuilt.

Upgrading from 0.12: the names that warned in 0.12 are gone (see Removed), and
so are the 0.10 `teamfights` aliases; use `fights`, `gem.find_fights` and
`SmokeAnalysis.first_fight`. JSON output is `schema_version` 4, without the
removed analysis fields; schema 3 files still load. The HTML report
(`gem.reports`) and `VisionSource` now warn and are removed in 0.14, and
`import gem` no longer imports the report. Raw `Entity.get` values of
`AbilityID_t` fields are now signed, half what 0.12 returned. Python 3.10+
support is preserved.

### Added

- **`ParsedMatch.runes` and `gem.Rune`** (HY-151): every power, bounty and
  water rune that spawned, from its `CDOTA_Item_Rune` entity: when and where it
  appeared, its type, and how it ended: `picked_up`, `bottled` (with
  `used_tick`, when the Bottle was used), `denied`, `not_taken`, or
  `still_there`, with the player slot. The bottle and deny chat events were not
  kept before, so a bottled rune showed only as a `PICKUP_RUNE` entry when it
  was used, away from its spot. On the 9 fixtures every rune chat event matches
  a rune: 317 taken, 161 bottled (160 of them used later), 5 denied, 15 not taken.
  `PICKUP_RUNE` entries are unchanged (OpenDota counts bottle uses as pickups).
  Wisdom runes are no entity and stay `PICKUP_RUNE` entries.

- **Recipe: who took each rune, and what happened while a power rune lasted?**
  (HY-135). `examples/cookbook/runes.py` reads `match.runes`: each rune's
  spot (the top or bottom river, or a side's jungle), who took it and when, or
  how else it ended, counted by side over three stages (0:00–6:00, 6:00–20:00,
  20:00 to the end). It lists the four 0:00 bounties with the enemy heroes near
  each pickup and the deaths up to 1:30. For each power rune, taken or used
  from a Bottle, it takes the buff's own window from the combat log (an illusion
  rune's from its illusions) and lists the taker's kills, its damage to Roshan
  and buildings, and the objectives its team took during it or within 30 s
  after. On the 9 fixtures, 51 of the 192 power-rune windows were followed by
  an objective. Its page has a figure of the home page's match with stage
  chips and a timeline.

- **Recipe: how did each lane go?** (HY-127). `examples/cookbook/lanes.py`
  puts each hero in the lane it spent the most of the first 6 minutes in (from
  its positions on OpenDota's lane grid), then reads each lane at 6:00, the end
  of the laning stage, and at 10:00: each side's net worth, XP, last hits,
  denies and earned gold by source, and the deaths, teleports and visits from
  other lanes up to each reading. Across the 9 fixtures the side ahead in a
  lane at 6:00 was still ahead at 10:00 in 22 of 27 lanes. Its page has a
  figure of the home page's match with both readings.

- **Recipe: what moved the gold and XP lead?** (HY-128).
  `examples/cookbook/lead.py` splits the gold lead into the game's own gold
  ledger sources (hero kills and assists, lane and neutral creeps, buildings,
  Roshan, bounty runes, passive income, the rest) at every minute and at the
  end of the game, and the XP lead into the combat log's XP by reason, with
  creep XP split by what died on its tick. The sources add up to
  `radiant_gold_adv` and `radiant_xp_adv` at every minute of the 9 fixtures;
  gold the replay keeps no total for (reason 22, on one newer fixture) is a row
  of its own. Its page has a figure of the home page's match: the lead curve
  with its fights and objectives, what moved it by source and by hero for any
  stretch, and where it changed hands.

- **Recipe: when did each objective fall, and did teams convert their edges?**
  (HY-131). `examples/cookbook/objectives.py` lists every tower, barracks,
  Roshan and Tormentor kill with the side it counted for, the last hit, the
  fight in the 2 minutes before it, and who damaged each building in the 90
  seconds before it fell. It also counts each team's edges (fights it won on
  kills, Aegis windows) by what they led to. Across the 9 fixtures, teams took
  the next objective after 117 of the 303 fights they won on kills, and a
  building followed 22 of the 31 Roshans. Wisdom runes are objectives too
  (HY-149): every rune taken, at which side's shrine, and the XP it gave, and
  for each spawn who took each shrine's rune (`wisdom_runes`); across the 9
  fixtures each side took the other side's rune 23 times out of 126 spawns. Its
  page has a figure of the home page's match: every objective at its place on
  the map (the base as it stood at the end of a picked stretch, the wisdom runes
  around their shrines), each objective's card linking to its fight on the
  fights page, each team's conversion bars with the edges behind them, and who
  took each shrine's runes.

- **Recipe: where were the fights, and who got the kills?** (HY-125).
  `examples/cookbook/fights.py` lists every fight with the kills each side
  scored, where its deaths were, each side's net gold, and the first building or
  Roshan within 2 minutes after it. Across the 9 fixtures, the side with more
  kills got 117 of the 161 that followed a fight. Its page has a figure of the
  home page's match: every fight on the map, a timeline of kills, a size filter
  and each fight's card; picking a fight opens it in Figure 3's player, as a
  breakdown (activity log, death recaps, damage timeline) for every fight and a
  map playback for fights with 3 or more deaths.

- **`gem.analysis.vision.OBSERVER_VISION_RADIUS`**: the vision model's
  observer radius (1,600 world units), public so recipes and figures use the
  model's number instead of repeating it.

- **Recipe: where did each team ward, and what could the wards see?** (HY-126).
  `examples/cookbook/wards.py` lists every ward and how it ended, how long
  observers lasted on each side of the map, and how often the replay's own
  visibility let the warding team see enemy heroes inside its observer circles.
  Its page has a figure of the home page's match: every ward up in a stretch
  you pick on a timeline of wards up each minute, filtered by team and type,
  with each ward's story. Recipe pages can now carry a figure
  (`::: figure name`). Figure 3's legend explains its dashed cast links.

- **Docs: Recipes** (HY-102). Three pages that each answer one question from
  gem's facts and pandas, with no tags, scores or deprecated APIs: whether the
  team that killed Roshan won the next fight, how fast each core farmed from 10
  to 20 minutes and where, and how often a smoke led to a kill. The code lives
  in `examples/cookbook/`, runs on one replay or many, and is tested.

- **Hero HP and mana over time** (HY-121). `ParsedPlayer.hp_t`, `max_hp_t`,
  `mana_t` and `max_mana_t` hold the hero's own health and mana at each sample
  (about one a second), parallel to `times`; HP is 0 while the hero is dead. The
  `player_timeseries` DataFrame gains `hp`, `max_hp`, `mana` and `max_mana`
  columns, and `PlayerTimeSeries` gains `max_hp_t` / `max_mana_t`. The values
  are read from the hero entity (`m_iHealth`, `m_iMaxHealth`, `m_flMana`,
  `m_flMaxMana`); JSON files written by older versions load with the lists
  empty, and their DataFrame columns are missing values rather than 0.

- **Fight timeline (experimental)** (HY-122). `gem.build_fight_timeline(match,
  start_tick, end_tick)` turns a window's combat log into typed records: each
  ability and item use with the heroes it hit and the damage it did to each,
  damage on heroes in half-second bursts (credited to the owner for summons and
  illusions), modifier windows (buffs, debuffs, stuns), deaths with the gold
  lost and the damage taken in the last ten seconds, the kill gold and XP paid
  on each death tick, and buybacks with their cost. A cast's hits are the one
  derived field: the heroes its own ability damaged or debuffed within three
  seconds. See the new Fight Timeline page.

### Changed

- **Docs site** (HY-110). The documentation at
  <https://whanyu1212.github.io/gem-dota/> is rebuilt in Astro with a new design:
  a light theme and a dark one that follows your system setting (or the toggle),
  site search, and sections for Guide, Recipes, Reference, Internals and the
  Changelog. Every existing URL and `#anchor` still works. The home page's
  figures come from a real TI2026 replay: gem's map model, the wards up at the
  match's biggest fight (with observer vision), and that fight played back
  (HY-119, HY-123): each hero's HP and mana, every cast with the heroes it hit
  and the damage it did, damage lines by type, disables, buffs and the gold at
  each death on the map, beside each hero's status and a feed you can filter,
  with a recap for each death. Click a hero to follow it. It also shows which
  heroes were smoked and which the enemy couldn't see (the replay's own
  visibility), starting from the smoke that led into the fight (HY-139), and
  every disable, debuff and buff a hero put on another, each with its duration,
  in the feed, with deaths and buybacks marked along the labelled damage-per-second
  timeline and a 0.5× playback speed (HY-140). The playback reads every hero on
  each replay packet, so a Blink moves its hero and a hit drops HP on the tick of
  the combat-log entry, and every time it shows is gem's own clock; it also plays
  at 0.25× (HY-141). Drag across its timeline, or click a death or buyback on it,
  to list just that stretch in the feed and loop the playback inside it (HY-142).

- **JSON `schema_version` is 4.** The `analysis` section no longer has
  `smoke_fights`, the farming segment `context`, or the Roshan tags, verdicts and
  territory fields. `load_json()` does not decode that section, so schema 3 files
  still load unchanged.
- **Roshan `analysis_status`** no longer turns `partial` because a territory
  window lacked position coverage (`before_territory_unavailable`,
  `during_territory_unavailable`), since territory is gone. On the 9 local
  fixtures no record's status changed.
- **`FarmingRouteSegment` uses `__slots__` again** (it gave them up in 0.12 for
  the deprecated `context` field).
- **`gem.analyze` is about 20 times faster** (HY-7). Farming routes no longer
  scan the whole combat log once per camp visit: neutral-creep deaths and damage
  are indexed by hero once, and each visit looks up its own window. Resource
  endpoints are found by binary search too. The routes are unchanged (identical
  output on all 9 local fixtures). With the 0.12 interpretation removed as well:

  | Fixture | 0.12.0 | Now |
  |---|---:|---:|
  | 8856501050 (92:56) | 164.0 s | 6.6 s |
  | 8974053011 (38:00) | 27.5 s | 1.2 s |

### Removed

Everything deprecated in 0.12 (HY-96, HY-103). gem presents facts; for examples
of answering questions from them, see the Recipes docs.

- **Map context:** the `gem.analysis.map_context` module,
  `build_map_context_timeline`, `score_camp_visit_context`, `MapContextBucket`,
  `CampVisitContext` and `gem.analysis.world_in_bounds`.
- **`estimate_vision`.** Use `gem.assess_point_vision(...).sources`.
- **Farming segment context:** the `gem.analysis.farming_context` module,
  `FarmingRouteSegment.context`, `FarmingSegmentContext`, `FarmingContextTag`,
  `FarmingContextConfig`, `DEFAULT_FARMING_CONTEXT_CONFIG` and
  `build_farming_routes(context_config=...)`. In the DataFrames, the
  `farming_context_tags` table and the `context_*`, presence, point-vision,
  tower, advantage, Aegis, Roshan, Tormentor and territory columns of
  `farming_route_segments`.
- **Smoke-fight insights:** the `gem.analysis.smoke_fight` module,
  `build_smoke_fight_insights` and its 15 types, `MatchAnalysis.smoke_fights`,
  and the `smoke_fight_insights`, `smoke_fight_members` and
  `smoke_fight_followups` tables. Use `SmokeAnalysis.first_fight`.
- **Roshan tags, verdicts and territory:**
  - the `gem.analysis._territory` module;
  - on `RoshConversion`: `conversion_tags`, `conversion_score`,
    `conversion_label`, `aegis_outcome`, `drivers` and
    `enemy_half_farm_share_before` / `_during` / `_delta`;
  - on `RoshDifferentialProfile`: `tags`, `tag_ruleset`, `before_territory`,
    `during_territory` and the six coverage and depth swings;
  - `RoshTagThresholds`, `DEFAULT_ROSH_TAG_THRESHOLDS`, `RoshTerritoryConfig`,
    `RoshTerritoryWindow`, `RoshCoverageCell`, the `ROSH_TAG_*` constants, and
    `build_rosh_conversions(tag_thresholds=..., territory_config=...)`;
  - the `roshan_conversions` columns `aegis_outcome`, the four `*_coverage_pct`
    columns, `coverage_swing_pct`, `depth_swing`, `conversion_tags`,
    `tag_ruleset` and `legacy_conversion_score` / `_label`.
- **The 0.10 `teamfights` names**, renamed to `fights` in 0.11:
  - `ParsedMatch.teamfights` and the `teamfights=` keyword;
  - `MatchAnalysis.teamfight_positioning` and `SmokeAnalysis.first_teamfight`,
    attributes and keywords;
  - `Teamfight`, `TeamfightPlayer`, `detect_teamfights`, `teamfight_at_tick`,
    `is_active_teamfight_participant`, `TeamfightPositioning` and
    `build_teamfight_positioning`;
  - the `gem.extractors.teamfights` and `gem.analysis.teamfight_positioning`
    modules;
  - the `teamfights`, `teamfight_players` and `teamfight_positioning` table
    names in `build_dataframes` and `read_parquet_table`;
  - the rename helpers in `gem._deprecation`.

  JSON files with the old `teamfights` key still load as `fights`. OpenDota's
  `opendota_teamfights` and `teamfight_participation` are unchanged.
- **Calibration tooling for the removed heuristics.**
  - `scripts/calibrate_farming_context.py` is now `scripts/audit_farming_routes.py`,
    and its corpus is `tests/fixtures/opendota/farming_routes_corpus.json`. Both
    keep only the route facts.
  - The Roshan corpus drops its tag observations.
  - The Smoke/Fight Insights docs page is gone, and the calibration pages keep
    only the fact findings.

### Deprecated

- **`VisionSource`**, the return type of the removed `estimate_vision`, warns
  when imported from `gem` or `gem.analysis` and is removed in 0.14. Use
  `PointVisionSource`, from `gem.assess_point_vision(...).sources`.

- **The HTML report** (HY-136). `gem.reports`, `write_html_report`,
  `build_html_report`, `python -m gem reports` and `examples/match_report.py`
  warn and are removed in 0.14. The report's views move to the recipes on the
  docs site, each a question answered from the match's facts (HY-124).
  `import gem` no longer imports the report; `gem.reports` still works, and warns,
  until 0.14. The map calibration (`MAP_XMIN`…`MAP_YMAX`, `world_to_map_image`,
  `map_image_to_world`) moves to `gem.catalog.map`.

### Fixed

- **Replays from Dota build 6951 on parse to the end** (HY-177, #301).
  Since build 6951 the send tables mark 90 field definitions (about 25,000
  serializer slots) with the `fixed8` var encoder (`uint8`, `int8`, enums such
  as `MoveType_t`, `uint8` vectors): the server writes 8 raw bits. gem chose
  decoders by type name only and read them as varints, which agree only below
  128. The first 255, in the
  `CParticleSystem` instance baseline, shifted every later field, so every
  recent replay stopped minutes in with `BufferReadError` and a near-empty
  `ParsedMatch`. `int8` fields such as these were misread as well (41 came out -21).
  `fixed8` now reads 8 bits (signed for `int8`) whatever the type, including
  the elements of `fixed8` variable arrays, as manta d29a0824 and clarity
  17b33df6 do. On 9 recent pro replays (7 from BLAST SLAM VIII, one each from
  EPL Masters and the DreamLeague Season 30 qualifiers) every per-player total
  and per-minute curve checked matches OpenDota. Older builds declare no
  `fixed8` fields and are unchanged. New regression fixture: 9039619076
  (BLAST SLAM VIII, build 6956).

- **Ward placers have the hero's real name.** `WardEvent.placer` was the
  hero's class name lowercased, so compound heroes came out wrong:
  `npc_dota_hero_ancientapparition`, `npc_dota_hero_emberspirit`. It now
  comes from the replay's `EntityNames` table, as `ParsedPlayer.hero_name`
  does, so it matches the player and the combat log (221 of 221 wards on
  8856501050). The class name is only the fallback before the table loads.

- **`AbilityID_t` entity fields decode as signed** (HY-174). They were read
  as unsigned varints, so every item or ability ID came out doubled and the
  `-1` "none" padding read as `1`. They are zigzag-signed: the neutral craft
  picks on the team data entity (`m_vecTrinketChoices`,
  `m_vecEnhancementChoices`) now match the `DOTA_UM_FoundNeutralItem` IDs.
  Pinned Manta and Clarity both leave this type to the unsigned default. No
  gem output read these fields, so only raw `Entity.get` values change.

## [0.12.0] - 2026-10-03

gem now presents replay facts and leaves interpretation to you. The tags, scores
and verdicts layered on top of the facts are deprecated: the `map_context` API,
the farming segment context, the smoke-fight insights, the Roshan conversion
tags, verdicts and territory, and `estimate_vision`. They warn when used and are
removed in 0.13. The map is corrected underneath: the "river" region is the real
river (it was the mid lane), lotus pools are their own regions, and the neutral
camp catalog's types and owners now match the replays. `gem.region_of` and
`gem.MAP_REGIONS` are public. The HTML report is trimmed to facts, and replay and
icon downloads verify TLS certificates.

Upgrading from 0.11: deprecated names keep working with a `DeprecationWarning`
and are out of `__all__`; deprecated dataclass fields warn when read, while gem's
own JSON, DataFrame and report output stay silent and unchanged until 0.13.
Region labels and camp types and owners change with the corrected map, which
moves farming-route sides and Roshan territory numbers (see Fixed).
`map_constants.json` replaces `river_strip` with `regions`, `neutral_camps.json`
is removed (`load_neutral_camps()` reads `camp_zones.json`), and
`SmokeAnalysis.first_fight` now uses a 60-second in-game window. The JSON schema
is unchanged (`schema_version` 3). Python 3.10+ support is preserved.

### Fixed

- **`SmokeAnalysis.first_fight` measures its 60-second window in in-game time.**
  It used 1,800 replay ticks. Pauses stop the game clock but not the ticks, so a
  fight 50 in-game seconds after a smoke could be missed when a pause fell in
  between.
- **Replay fetching now verifies TLS certificates.** `gem.replays.fetch`
  (`fetch_replay`, `fetch_replay_url`, `download_and_decompress`,
  `fetch_opendota_match`, `enrich_with_api_rates`) used to turn off certificate
  and hostname checks for every request. That left the OpenDota API calls open
  to tampering.
  - **Verification.** Requests now use the system trust store, plus `certifi`'s
    roots when `certifi` is installed. `certifi` is not a new dependency.
  - **No CA bundle.** A certificate failure raises `urllib.error.URLError` with a
    hint: run Python's `Install Certificates.command` or `pip install certifi`.
  - **Replay downloads are still plain HTTP.** OpenDota's `replay_url` points at
    `http://replayNNN.valve.net/...`, and those Valve hosts do not accept TLS
    connections. No HTTPS host for the same files was found, so TLS cannot
    protect the replay bytes themselves. Only `https` URLs are verified.
  - **Tests.** The draft integration test now uses the same verifying context.

- **Report icon downloads now verify TLS certificates.** The hero and item icon
  downloader (`python -m gem reports assets download`, `scripts/fetch_*_icons.py`)
  used to turn off certificate and hostname checks, to cope with python.org macOS
  builds that ship without a CA bundle. That left the downloads open to tampering.
  - **Verification.** It now uses the system trust store, plus `certifi`'s roots
    when `certifi` is installed. `certifi` is not a new dependency.
  - **No CA bundle.** If no icon can be verified, the run still reports `FAIL` per
    icon, then prints one hint: run Python's `Install Certificates.command` or
    `pip install certifi`.
  - **CDN host.** `cdn.dota2.com` serves a certificate that does not cover its own
    name, so it only worked with checks off. Item icons (where it was the first
    URL) and the hero fallback now come from `cdn.cloudflare.steamstatic.com`. The
    files are byte-identical, and every hero and item icon still downloads.

- **The analysis "river" region is now the river.** It used to be a band along
  the `x = y` diagonal. That band was really the mid lane: it held both mid T1
  towers, while the power runes and Roshan pits fell into a team half.
  - **River.** The region is now the river traced from the 7.41 map image. It
    runs from the top-lane crossing to the bottom-lane crossing, and includes
    both Roshan pools.
  - **Halves.** They are split by a line along the river's middle, which
    continues straight out to the map edges past the river's ends.
  - **Lotus pools.** A new `top_lotus` / `bottom_lotus` area covers 700 units
    round each lotus pool. Both teams contest it, so it belongs to neither half.
  - **Effect on analysis.** The change reaches Roshan territory coverage, the
    enemy-half ward and farm checks, farming `territorial_advance`, and map
    context `enemy_presence_by_region`. That dict now also has `top_lotus` and
    `bottom_lotus` keys. `score_camp_visit_context` reads only the halves and
    `"river"` from it, so enemy heroes in a lotus area no longer count towards
    its safety or pressure.
  - **Measured on the 9 local fixtures:**
    - `territorial_advance` goes from 1,812 to 1,924 of 8,391 farming segments
      (202 gained, 90 lost).
    - Roshan `vision_expansion` goes from 15 to 18 of 31 conversions; no other
      Roshan tag changes.
    - Roshan `enemy_half_observer_delta` changes on 12 of 31 conversions, and
      the enemy-half farm shares and territory values on all 31.
    - 18 deprecated `conversion_score`s move. Two deprecated
      `conversion_label`s flip: 8855188139 Roshan 1 goes from `map_squeeze` to
      `low_conversion`, and 8855242704 Roshan 1 from `low_conversion` to
      `map_squeeze`.
    - Smoke, smoke-fight and fight-positioning output does not change.
- **The neutral camp catalog now matches the replays** (`camp_zones.json`
  version 4). Each camp's type was checked against its spawner and the creeps
  that spawn there, using the camp compositions on Liquipedia's Neutral Creeps
  page. Each owner was checked against the combat log's `neutral_camp_team`.
  - **Camp 10 is a medium camp,** not large. Its zone shrinks to the medium
    ellipse.
  - **Owners.** Camps 4 and 25 had their owners swapped: 4 is Dire's and 25 is
    Radiant's. Camps 12 and 17 had no owner; they are Radiant's and Dire's. Each
    side now owns 14 camps with the same mix of types.
  - **`gem.catalog.load_neutral_camps()`** returned out-of-date types for 7
    camps (2, 5, 6, 20, 22, 26, 28). It is now built from `camp_zones.json`, and
    `neutral_camps.json` is removed.
  - **Effect on farming routes, measured on the 7 corpus matches:**
    - `border` segments go from 767 to 0;
    - `own_side` goes from 3,145 to 3,532, and `enemy_side` from 1,936 to 2,282;
    - `territorial_advance` goes from 1,378 to 1,607, mostly at camps 12 and 17;
    - the segment total goes from 5,848 to 5,814, because camp 10's zone is
      smaller.
- **`scripts/audit_camp_annotations.py`** no longer reports a flooded camp as an
  ancient camp when it evolves into ancient frogs (camp 16).
- **The report's Laning map puts each hero on its lane.** It used to place a hero
  at the average of all its first-10-minute positions. Time in base, rotations
  and the L-shaped side lanes pulled that average into the river or jungle.
  - **Placement:** each hero now sits at its busiest spot inside its assigned
    lane.
  - **Overlaps:** lane partners' icons are spread apart, and a dot with a short
    line marks each hero's true spot.
- **Reports say which icons are missing.** A stale icon cache used to show
  some heroes and items as names with no notice (Kez, Largo, Muerta, Primal
  Beast and Ringmaster for a cache older than them). `build_html_report` now
  logs one warning naming the missing icons that can be downloaded.

### Added

- **`gem.region_of(x, y)` and `gem.MAP_REGIONS` are public.** `region_of` maps
  a world position to `river`, `radiant_half`, `dire_half`, `top_lotus` or
  `bottom_lotus`. It is a fixed lookup, checked against replay entities, so it
  belongs with gem's facts. It moves from the private `gem.analysis._shared` to
  the new module `gem.analysis.regions`, which the API reference documents.
- **`scripts/trace_river_region.py`** regenerates the river outline and half
  line from the map image. `--check` compares the trace with
  `map_constants.json`, `--write` updates it, and `--overlay` saves a preview.
  It needs OpenCV, which is not a project dependency:
  `uv run --with opencv-python-headless python scripts/trace_river_region.py --check`.
- **`gem.reports.fetch_match_icons(match, assets)`** downloads the hero and
  item icons one match needs into the report asset cache, skipping any already
  there, and returns the assets to render with. `gem.reports.match_icon_shorts`
  lists those icons. `examples/match_report.py` now fetches them before
  rendering; pass `--offline` to skip it. Icons are Valve's artwork, so gem
  still downloads them on the user's machine instead of shipping them.
- **Docs: Map Regions and Camps.** The page shows gem's regions and neutral
  camps on the 7.41 map, and explains how each was checked against the replays.

### Changed

- **New logo and README banner.** The logo is a cut emerald rendered as glass:
  shaded facets, a reflection in the table and lit edges
  (`docs/public/logo.svg`). The docs site's favicon is a heavier version that
  stays legible at 16 px (`docs/public/favicon.svg`).
  The banner pairs it with the wordmark and tagline over the real 7.41 map,
  annotated with gem's own river, halves, lotus pools and camps.
  `scripts/render_readme_banner.py` renders it (text set in Inter and converted
  to outlines). The README's report screenshots are retaken from the current
  report, and its feature list now describes facts rather than the deprecated
  interpretation.
- **`map_constants.json`** (`gem.catalog.load_map_constants()`): `river_strip`
  is replaced by `regions`, which holds `river_outline`, `half_line`,
  `lotus_pools` and `lotus_radius`.
- **`scripts/render_camp_zones_overlay.py`** places camps with the report
  maps' calibrated projection, on `assets/maps/Game_map_7.41.jpg` by default.
  It used to stretch the map over `camp_zones.json`'s `world_bounds`, which
  drew camps up to 115 px from where they are. New options:
  - `--regions` also draws the halves, river and lotus areas;
  - camp IDs sit on chips coloured by owner;
  - `--width` and `--margin` size the output.

  `camp_zones.json` drops `world_bounds` and `source_image`, which only this
  script read.
- **The HTML report shows facts and leaves interpretation to the reader**
  (HY-105). The analysis it no longer renders stays available in Python and the
  DataFrame exports.
  - **Farming** shows each team's cores only. For each team and lane role
    (safe lane → carry, mid → mid, off lane → offlaner), the core is the player
    with the most last hits at 10:00. Each camp visit shows its duration, the
    hero's neutral kills in the camp zone, and the gold and XP earned during the
    visit. The evidence, context-tag and context-evidence columns, the "Why
    these tags?" details and the legacy heuristic reference are gone.
  - **Roshan** (was "Roshan Conversion") is one table:
    - each kill's time, killing team and hero, and drops;
    - the Aegis holder and pickup time;
    - when and how the Aegis ended, with `*` when consumption is inferred;
    - the fights during the hold, and the enemy buildings the holder's team
      destroyed in it (denies excluded).

    A denied Aegis counts as never held. The tags, balance and resource panels,
    occupancy maps, timeline and differential summary table are gone.
  - **Smoke Operations** shows each smoke's time, team, members, when it broke,
    and its first fight (number, in-game delay, winner). These come from
    `SmokeAnalysis.first_fight` rather than the deprecated smoke-fight insights.
    The visibility, nearest-enemy, member-timing and bounded-fight evidence
    columns are gone.
  - **Fight cards** are badged "after Smoke #N" and "during Aegis #N" instead
    of the smoke-fight status and Roshan window-relation labels.
  - The **ward table** drops "Enemies seen".
  - **Map image:** the embedded image is downscaled to 4096 px wide
    (`gem.reports.assets.REPORT_MAP_MAX_WIDTH`). On a TI replay the map drops
    from 12.4 MB to 5.4 MB of the report. The image file is not modified.
  - `build_smokes(..., analyses=)` and `build_fights(..., smokes=)` take
    `SmokeAnalysis` lists in place of `SmokeFightInsight` lists.
    `build_rosh_conversion(match, conversions)` drops its `map_b64` argument.

### Deprecated

gem presents replay facts; the interpretation layer (tags, scores, verdicts) is
leaving the library (HY-96). Deprecated names still work in 0.12, warn with a
`DeprecationWarning` when used, are no longer in `__all__`, and are removed in 0.13.
Deprecated fields (such as `FarmingRouteSegment.context`,
`MatchAnalysis.smoke_fights` and `RoshConversion.conversion_tags`) warn when read. Printing, comparing or serializing an object does not warn, and
gem's own `analyze()`, report, JSON and DataFrame output stay silent.

- **`map_context` API:** `build_map_context_timeline`, `score_camp_visit_context`,
  `MapContextBucket`, `CampVisitContext` and `gem.analysis.world_in_bounds`.
  Nothing in gem uses them. The facts they combine (wards, towers, positions,
  `gem.region_of`) stay on `ParsedMatch`.
- **Farming segment context:** `FarmingRouteSegment.context`,
  `FarmingSegmentContext`, `FarmingContextTag`, `FarmingContextConfig`,
  `DEFAULT_FARMING_CONTEXT_CONFIG`, and `build_farming_routes(context_config=...)`,
  which warns when passed. Their DataFrame table `farming_context_tags` and the
  context columns of `farming_route_segments` go with them. The segments stay:
  camp, owner, lane, area, ticks, neutral kills and damage, XP and gold deltas,
  and evidence strength.
- **Smoke-fight insights:** `build_smoke_fight_insights` and its 15 types
  (`SmokeFightInsight`, `SmokeFightStatus`, `FollowUpWindow`, …),
  `MatchAnalysis.smoke_fights`, and the DataFrame tables `smoke_fight_insights`,
  `smoke_fight_members` and `smoke_fight_followups`. Use
  `SmokeAnalysis.first_fight` instead. The Smoke Analysis docs show how to get
  the delay and which smoked heroes fought.
- **Roshan conversion interpretation** (HY-99). On `RoshConversion`:
  `conversion_tags`, `conversion_score`, `conversion_label`, `aegis_outcome`,
  `drivers` and `enemy_half_farm_share_before` / `_during` / `_delta`. On
  `RoshDifferentialProfile`: `tags`, `tag_ruleset`, `before_territory`,
  `during_territory` and the coverage and depth swings. Also `RoshTagThresholds`,
  `DEFAULT_ROSH_TAG_THRESHOLDS`, `RoshTerritoryConfig`, `RoshTerritoryWindow`,
  `RoshCoverageCell`, and `build_rosh_conversions(tag_thresholds=...,
  territory_config=...)`, which warn when passed.
  - The fields warn when read. `conversion_score` and `conversion_label`, which
    were deprecated in 0.9 without a date, now warn too.
  - The deprecated constructor arguments are optional now, and still accepted.
  - The `roshan_conversions` DataFrame columns `aegis_outcome`, the four
    `*_coverage_pct` columns, `coverage_swing_pct`, `depth_swing`,
    `conversion_tags`, `tag_ruleset` and `legacy_conversion_score` /
    `_label` go with them.
  - The facts stay: kill and attribution, Aegis lifecycle (`aegis_fate`,
    `aegis_fate_source`), window ticks, fights, structures, economy swings,
    forward wards, Tormentors, buybacks, drops, banner plants and
    `timeline_events`. `enemy_half_observer_delta`, a ward count, stays too.
- **`estimate_vision`:** the same coordinate query is
  `gem.assess_point_vision(...).sources`. For what a team could actually see, use
  `gem.hero_visibility_at` / `gem.entity_visibility_at`.

## [0.11.0] - 2026-10-02

Brings gem's OpenDota-compatible output to parity, and fixes the ward and kill
attribution underneath it. On the 8 local OpenDota fixtures (80 players), 105 of
the 108 fields both parsers produce now match exactly; the other 3 (`kills_log`,
`killed`, `killed_by`) differ only where OpenDota counts a death the hero came
back from as a kill. gem's own fight list is renamed `fights` and can be
regrouped after parsing with `gem.find_fights`; `opendota_teamfights` now equals
OpenDota's teamfights. Players gain a gold ledger with exact buyback costs, and
`multi_kills`, `kill_streaks` and `killed_by`.

Upgrading from 0.10: `match.teamfights` is now `match.fights`, and the other
"teamfight" names for gem's own fights are renamed too (see Changed). The old
names keep working with a `DeprecationWarning` for this release, except Parquet
file names (`fights.parquet`) and the keys of the `to_json` `analysis` section.
JSON output is `schema_version` 3; files from 0.10 still load, with an empty
`lane_pos`, which is now OpenDota's `{x: {y: count}}` cell map. `lane_role` has
no roaming value (5); use `is_roaming`. `kills_log` no longer lists deaths the
target came back from, ward kills and expiries are reattributed, and DataFrame
columns use pandas nullable dtypes. Python 3.10+ support is preserved.

### Added

- **`ParsedPlayer.multi_kills`, `kill_streaks` and `killed_by`**, OpenDota's
  per-player fields of the same names.
  - `multi_kills` (`{kills in the chain: count}`) and `kill_streaks` (`{streak
    length: count}`) come from the combat log's own MULTIKILL and KILLSTREAK
    entries (wire types 15 and 16), which gem now decodes as
    `CombatLogType.MULTIKILL` / `KILLSTREAK` instead of `UNKNOWN`. They match
    OpenDota for 80 of 80 players on the local fixtures.
  - `killed_by` (`{unit: count}`) names what killed the player's hero, keyed on
    the combat log's damage source (the owning hero for a summon's kill). Like
    `kills_log`, it leaves out deaths the hero came back from, so it differs from
    OpenDota on the same 3 of 80 players, where OpenDota counts one such death.
  - The `player_breakdown` DataFrame gains rows for all three. The audit now
    compares 108 fields, 105 exactly.
- **`gem.find_fights(match, window_s=15, radius=3000.0)`** regroups a parsed or
  loaded match's hero deaths into fights with your own settings, without parsing
  again. Filtering `match.fights` can only drop fights; on the 8 local OpenDota
  fixtures the default 3,000-unit radius splits 13 of OpenDota's 37 teamfights into
  smaller pieces, which a filter cannot put back together. `radius=None` groups by
  time only, as OpenDota does. With the defaults it returns exactly `match.fights`
  (checked on all 8 fixtures, including matches loaded from JSON).
  `detect_fights` takes the same `window_s` and `radius` keyword arguments, and
  `FIGHT_WINDOW_S` / `FIGHT_RADIUS` are the defaults. The radius is inclusive: a
  death exactly `radius` from a fight's centre joins it (before, it had to be
  strictly closer, which no real replay hit).
- `scripts/audit_opendota_parity.py`: an offline, field-by-field comparison of
  gem's output with OpenDota's parsed match JSON on the local replay fixtures. It
  maps gem's format onto OpenDota's (per-minute arrays, log entries as
  `(key, time)`, the `item_` prefix, …), compares every other shared field as-is,
  and can cache parses and compare against a previous run. It found the gaps
  fixed in this release and those still open.
- **Per-player gold ledger.** `ParsedPlayer.gold_ledger` (`gem.GoldLedger`) breaks
  each player's gold down using the running totals the replay's team data keeps per
  player:
  - earned by source: hero kills, lane creeps, neutrals, passive income, buildings,
    Roshan, bounty runes, wards, couriers, abilities, comeback, denies, other, plus
    shared gold;
  - spent on items, consumables, support items and buybacks;
  - lost on death.

  `final` (a `gem.GoldLedgerSnapshot`) is read at the game-end tick, and
  `per_minute` runs parallel to `game_times_min`. A ledger with any field missing is
  `None`, never zero-filled.

  The values agree with the replay's postgame summary on all 9 local OpenDota
  fixtures: items + consumables equals `gold_spent` for 90 of 90 players, and the
  earned sources sum to total earned gold. DataFrames gain an opt-in
  `include="gold_ledger"` group (`player_gold_ledger`,
  `player_gold_ledger_minutes`).
- `ParsedPlayer.gold`: unspent gold at game end, OpenDota's `gold`. It comes from
  the postgame summary when present, else the last dense sample. `player_summary`
  gains a `gold` column.

### Changed

- **gem's own fight list is `fights`, not `teamfights`.** It holds every fight gem
  detects, and 70% of them (173 of 246 on the local fixtures) are single pickoffs,
  so "teamfight" promised something the list is not. What counts as a teamfight is
  the user's filter (deaths, active participants) or `find_fights` grouping.
  "Teamfight" names now mean OpenDota's definition only: `opendota_teamfights`,
  `OpenDotaTeamfight`, `detect_opendota_teamfights` and `teamfight_participation`
  are unchanged.

  | Old name | New name |
  | --- | --- |
  | `ParsedMatch.teamfights` | `ParsedMatch.fights` |
  | `Teamfight`, `TeamfightPlayer` | `Fight`, `FightPlayer` (now exported from `gem`) |
  | `detect_teamfights` | `detect_fights` |
  | `teamfight_at_tick` | `fight_at_tick` |
  | `is_active_teamfight_participant` | `is_active_fight_participant` |
  | `TeamfightPositioning`, `build_teamfight_positioning` | `FightPositioning`, `build_fight_positioning` |
  | `MatchAnalysis.teamfight_positioning` | `MatchAnalysis.fight_positioning` |
  | `SmokeAnalysis.first_teamfight` | `SmokeAnalysis.first_fight` |
  | `gem.extractors.teamfights` | `gem.extractors.fights` |
  | `gem.analysis.teamfight_positioning` | `gem.analysis.fight_positioning` |
  | DataFrame tables `teamfights`, `teamfight_players`, `teamfight_positioning` | `fights`, `fight_players`, `fight_positioning` |

  The old names still work and emit a `DeprecationWarning`; they will be removed in
  a future release. That covers the module attributes, both old modules, the
  `ParsedMatch` / `MatchAnalysis` / `SmokeAnalysis` attributes and constructor
  keywords (e.g. `ParsedMatch(teamfights=...)`), the DataFrame dict (indexing and
  `.get`) and `read_parquet_table`. Not covered: Parquet file names
  (`parse_many_to_parquet` now writes `fights.parquet`), the `analysis` section of
  `to_json` output
  (`fight_positioning`), and the internal report builder
  `gem.reports.sections.build_teamfights` (now `build_fights`).
  - The JSON `schema_version` is now 3 and the top-level key is `fights`.
    `load_json` / `from_dict` still read the `teamfights` key of older files.
  - The guide moved to `guides/06_fights` and the positioning page to
    `experimental/fight-positioning`.

- **Lanes are computed the way OpenDota computes them.** `lane_pos`, `lane_role`, and
  the new `lane` and `is_roaming` fields match OpenDota for 80 of 80 players on the local
  fixtures. Before, `lane_pos` never matched and `lane_role` matched for 71 of 80.
  - `ParsedPlayer.lane_pos` is now OpenDota's `{x: {y: count}}` map over map cells
    (world units / 128). It counts one position sample per second, read when OpenDota
    reads them, up to game time 600 s with the pre-game included. It used to be a flat
    `{"x_y": count}` map on a 64-unit grid. To get world coordinates, multiply a cell
    by 128.
  - `lane_role` no longer has a roaming value (5). Roaming is the new
    `ParsedPlayer.is_roaming` flag: the most common lane holds under 45% of the
    samples. `ParsedPlayer.lane` is OpenDota's lane: 1 bot, 2 mid, 3 top,
    4 Radiant jungle, 5 Dire jungle.
  - `classify_lane` is replaced by `gem.extractors.lane.assign_lane`, a port of
    OpenDota's lane grid.
  - `player_summary` gains `lane` and `is_roaming` columns.
  - Loading a JSON file from gem 0.10 or earlier (schema 1) leaves its `lane_pos`
    empty, because the old grid cannot be converted to cells.
- **Report maps line up with the 7.41 map image.** The HTML report placed positions up to
  about 290 world units (130 px) off, most visibly towards the Dire side. Its y scale was
  3% short, and the movement animation and the smoke and ward canvases stretched the
  image instead of cropping it like the other maps. The window is now calibrated against building positions read from a
  replay. Towers, outposts, ancients, fountains, lotus pools and the Tormentor land on
  their structures, within about 60 world units. The laning minimap marks roaming
  players with a dashed ring.

- **Buyback costs are exact.** The replay's team data counts each player's gold
  spent on buybacks. The counter rises on the BUYBACK entry's tick, by exactly the
  cost. `BuybackEvent.cost` now comes from that rise (`cost_exact=True`) on all 98
  buybacks across the local fixtures; the old estimate `200 + net_worth // 13` was
  off by up to ~8% and remains the fallback.
  - The new `BuybackEvent.reliable_gold` / `unreliable_gold` estimate how the
    buyback was paid. Dota spends unreliable gold first. The estimate is dropped
    (`None`) when a pool fell by more than it says was paid from that pool, e.g.
    after a purchase on the same update.
  - `player_buyback_log` gains `cost_exact`, `reliable_gold` and `unreliable_gold`
    columns. The HTML report marks estimated costs with `~` and shows the split
    as an estimate.
  - This corrects the documented claim that the cost and its split can't be
    recovered from a replay (issue #119).
- `ParsedPlayer.net_worth` comes from the postgame summary when present. It
  matches OpenDota exactly; the last dense sample was 1 gold off for one player
  on 8855188139. Without the summary, `gold_spent` falls back to the ledger's
  items + consumables instead of `0`.

- `ReplayParser` is smaller and simpler, with no behavior change:
  - It owns the `EntityTracker` from the start and hands it to the
    `EntityManager`, which gains an optional `tracker` argument. Before,
    registrations were forwarded through three layers, and the forwarding code
    existed twice.
  - The live game-clock and pause tracking moved to `GameClockTracker` in
    `gem.state.game_clock`, next to the `GameClock` it builds. The parser's clock
    attributes (`net_tick`, `game_time_s`, `game_clock`, `game_start_tick`,
    `combat_log_time_s`, `duration_s`) read from it.
- `CombatLogEntry.rune_type` holds the rune type of a `PICKUP_RUNE` entry (and the
  S2 combat log's own `rune_type` field when present). Rune pickups used to carry
  it only in `gold_reason`, which still holds it for compatibility. The
  `player_runes_log` DataFrame gains a `rune_type` column, and the HTML report
  reads it, falling back to `gold_reason` for matches loaded from older JSON.
- `GameEvent` has Pythonic field access: `event.get(name, default=None)`,
  `event[name]` (raises `KeyError`), `event.to_dict()`, and `event.name`. The
  `get_*` methods, which return a `(value, error)` pair, are unchanged.
  `get_int32` now also reads key types 8 and 9, the player identifiers
  (`userid`, `userid_pawn`) in events such as `player_team`, as Clarity does.
- New deep dive, "String Tables". It covers:
  - what the tables hold, and the three gem reads;
  - the create, update, and clear messages;
  - the bit-level entry format, and name compression, with a real example;
  - how `ActiveModifiers` entry names show which decoding rules are correct.

  The String Tables reference page lost its stray separators.
- New page, "Rust Kernel Plan". It collects the performance findings from the
  "How Entities Are Decoded" series:
  - where parse time goes, layer by layer;
  - what not to port;
  - a two-stage optional Rust kernel (`read_fields()`, then the per-entity packet
    loop), with illustrative upper bounds;
  - the exact-behaviour rules a kernel must keep;
  - packaging, adoption checks, and the Python-only wins available without Rust.

  It is a plan; nothing is implemented, and no speedup is promised.
- New deep dive, "How Entities Are Decoded, Part 5: Entity Lifecycle". It covers:
  - the entity packet: slot gaps and the 2-bit create/update/leave/delete command;
  - how an entity is created, from its class ID, serial, and class baseline;
  - `EntityOp` flags, and why full packets after the first are skipped;
  - slots, serials, and handles, including the invalid handle;
  - when handlers run within a packet, compared with Manta and Clarity;
  - the edge cases Clarity handles that never occurred in three full replays;
  - where the entity loop's time goes.
- Corrected the "Reading Entity State" guide. Most of its example field names
  don't exist in current replays (`m_iGold`, `m_iLastHitCount`, `m_bIsAlive`,
  `CDOTAGamerules.m_fGameTime`, the score fields), and its position formula
  disagreed with gem's (`cell × 128 + offset`). The tables now list names checked
  against a full replay, with team data, player resource, and game-rules paths.
- `Entity` no longer has the private `_state` dict. Only tests wrote to it, yet
  every field read checked it first. Entity values now live only in the
  `FieldState` tree. Tests build synthetic entities with `tests/_entities.py`
  (`set_fields`, `clear_fields`), so their reads go through the same schema
  resolution as a real replay. Parse output is byte-identical.
- New deep dive, "How Entities Are Decoded, Part 4: Field State". It covers:
  - how `read_fields()` decodes one update, including the class baseline applied
    on creation;
  - how a field path finds its decoder through the five field models, and the
    per-class decoder cache (99.76% hits on a 99-minute replay);
  - `FieldState` as a sparse tree of lists, and its growth rule;
  - how tables and arrays live in the tree, and how arrays shrink;
  - reading values back by name, and the "which fields changed" signal;
  - where the decode loop's time goes.

  A new Field State reference page covers `read_fields` and `FieldState`.
- Cleaned up the entity-decode layer. Parse output is byte-identical and speed is
  unchanged.
  - Inner-message unpacking moved from `gem.parser` into the new
    `gem.binary.packet` module. It is now public as
    `gem.binary.read_inner_messages()`.
  - `FieldState.get()` and `set()` now reuse the internal fast paths instead
    of duplicating them.
  - Removed dead and test-only helpers: the `FieldPath` decoder-resolver
    wrappers and their aliases, `FieldState._ensure()`, `_has_slot()` and
    `_is_child()`, and `state.entities._find_field_path()`.
  - `gem.schema.sendtable`, `gem.schema.field_path`, and
    `gem.schema.field_decoder` no longer re-export underscore-prefixed
    internals. Import those from their defining submodules. Public names
    (`__all__`) are unchanged.
- New deep dive, "How Entities Are Decoded, Part 3: Field Decoders": how each
  field's decoder is chosen, every decoder family with real fields (including how
  positions split into a cell and an offset), quantized-float flags and why their
  setup follows float32 while values stay float64, and the part-2 update's
  decoded values.
- New deep dive, "How Entities Are Decoded, Part 2: Field Paths": how an entity
  update says which fields changed, the 40 field-path operations, the Huffman
  code and gem's 17-bit lookup table, and a real update traced step by step
  from the committed TI14 fixture. Tests now pin all 40 Huffman codes to the
  ones Manta's `huffman.go` produces.
- New deep dive, "How Entities Are Decoded, Part 1: The Schema": what the
  send-table schema is, how the flattened symbols, fields, and serializers
  become gem's `Serializer`/`Field` tree, the five field models with real
  examples, nesting and naming, versions, and build patches. All figures and
  snippets use the committed TI14 fixture.
- Rewrote the Bits & Bytes Primer as a crash course for Python programmers:
  binary and hex, bit operations, byte order, LSB-first bitstreams, signed
  integers and zigzag, varints and `ubit_var`, quantized floats, prefix codes,
  and a decode-it-yourself exercise on real replay bytes, with "Try it"
  questions at the end of each section. Every snippet runs against the current
  code. The replay-layout material it duplicated now links to "How Proto Parsing
  Works". New `examples/bits_and_bytes_exercises.py`: 12 graded exercises that
  build a tiny bit reader, checked against real replay bytes and gem's
  `BitReader` (solutions in `examples/bits_and_bytes_solutions.py`).
- Removed the unused `BitReader.read_string_n`. It decoded Latin-1 while
  `read_string` decodes UTF-8.
- **DataFrame columns use pandas nullable dtypes** (`Int64`, `Float64`,
  `boolean`, `string`). Dtypes come from the source dataclass type hints
  (`CombatLogEntry`, `SmokeParticipant`, `VisionModifierEvent`, `ParsedPlayer`,
  ...) or from explicit per-table schemas for the hand-built tables. Missing
  values are `pd.NA` rather than `None`/`NaN`. Integer columns with gaps stay
  integers instead of becoming floats. `fight_positioning` (then `teamfight_positioning`) now joins
  `active_reveal_modifiers` and `evidence_gaps` with `";"` (they were tuples),
  and `opendota_teamfights.players` is a JSON string (it was a list of dicts
  keyed by hero, ability, and item names).
- Rewrote the Proto Cookbook docs for newcomers. "How Proto Parsing Works" now
  explains what protobuf is and walks through each layer of a replay with counts
  from a real match, ending with a traced first-blood packet. A new page, "The
  Proto Files gem Uses", explains where the 84 `.proto` files come from, maps all
  of them by family, and describes the 8 files gem reads, message by message.
- The Proto Field Atlas now marks every file as used by gem, loaded only as a
  dependency, or not used, and lists the used files first. The overlapping
  single-page "Full Proto Dota2 Catalog" and its generator were removed.

### Fixed

- **`kills_log` leaves out deaths the target came back from.** A hero with the
  Aegis or Wraith King's Reincarnation dies and comes straight back; the game flags
  that death `will_reincarnate` and leaves it off the scoreboard. gem listed it as
  a kill, so only 70 of 80 players' `kills_log` had as many hero kills as their
  scoreboard `kills`; now 80 of 80. `killed` already left these deaths out.
  - `kills_log` now matches OpenDota for 77 of 80 players, up from 73.
  - **Known difference from OpenDota.** OpenDota approximates this with an
    Aegis-holder rule (odota/parser `handleDeathCombat`) that loses track of the
    holder, so on 3 of the 80 players it counts one death the hero came back from
    as a kill (8855188139 Ember Spirit at 1865 s; Shadow Fiend at 3172 s on
    8855242704 and 4740 s on 8856501050). Its list is then one longer than the
    scoreboard; gem's matches the scoreboard. `killed` differs from OpenDota on the
    same 3 players for the same reason.

- **Ward kills and expiries are attributed correctly, and the ward-left logs match
  OpenDota.** `obs_left_log` and `sen_left_log` now match OpenDota for 80 of 80
  players on the local fixtures, up from 29 and 39; the audit is at 103 of 105
  fields.
  - **Killed vs expired.** A ward that expires logs a combat-log `DEATH` whose
    attacker is the ward itself. gem decided the ward's fate when its
    `m_lifeState` changed, which comes before that `DEATH` in the same tick, so
    the `DEATH` was left queued and the *next* ward of that class took it. On the
    8 audited fixtures this swapped killed and expired on 372 of 944 wards and gave
    99 more the wrong killer (e.g. 158 "killed" wards had lasted their full
    lifespan; now 1). As OpenDota does, a ward that leaves is now resolved once
    its tick is over, after that tick's combat log. Leave ticks are unchanged, so
    vision and map-context analysis are unaffected; the report's killed/expired
    labels and killer names change.
  - **`attackername`** is the `DEATH`'s damage source, as OpenDota logs it: the
    owner's hero for an expiry, the owning hero for a summon's kill. It is left
    out when no `DEATH` was paired. `WardEvent.left_attacker` holds it.
  - **Owner at leave time.** OpenDota reads the ward's owner when it leaves; when
    that owner entity is gone, the leave is logged for no player.
    `WardEvent.left_player_id` holds that slot (`-1` when unresolved), and the
    left logs use it.
  - The left logs are in the order wards left, not the order they were placed.

- **`life_state_dead`, `kda`, `teamfight_participation` and `max_hero_hit` match
  OpenDota** for 80 of 80 players on the local fixtures, up from 28, 78, 50 and 63.
  The audit is at 101 of 105 fields.
  - `life_state_dead` counts OpenDota's once-a-second interval reads (from game
    time 0 until post-game) where the hero is dying or dead. gem counted distinct
    dead seconds of its denser snapshots, which sample at different moments; that
    remains the fallback without interval reads. The interval reads now carry the
    hero's `m_lifeState`.
  - `kda` rounds an exact half up, as odota/core's JavaScript `toFixed(2)` does:
    (6 + 11) / 8 = 2.125 is now 2.13, not 2.12.
  - `teamfight_participation` is the game's float32 value as OpenDota's JSON holds
    it (0.65384614); gem had rounded it to 7 decimals (0.6538461).
  - `max_hero_hit` leaves out `inflictor` for an auto-attack, as OpenDota does,
    instead of the string `"null"`. The `player_summary` DataFrame's
    `max_hero_hit_inflictor` is now missing (NA) there.

- **`opendota_teamfights` matches OpenDota exactly.** It now equals OpenDota's
  `teamfights` on all 8 local fixtures, up from none. `match.fights` (previously
  `match.teamfights`), gem's own list of every fight, is unchanged. There were four differences:
  - **The game's final fight.** OpenDota closes a fight at its first once-a-second
    interval 15 s or more after the last death. The recording ends before that
    for the final fight, so OpenDota leaves it out. gem kept it, with its end clamped
    to the match duration (7 of 8 fixtures). It is now left out too.
  - **Deaths the hero comes back from.** gem skipped every reincarnation death.
    OpenDota only skips the Aegis holder's next death, and forgets the holder when
    `modifier_aegis_regen` appears. 8855188139 was missing OpenDota's fight at
    1847 s, whose three deaths include Ember Spirit's reincarnation.
  - **`deaths_pos`** is now in OpenDota's map cells (world units / 128), read
    from the victim's interval position in the death's second. It was in world
    coordinates. As in OpenDota, a death without an interval read in that second
    adds to neither `deaths` nor `deaths_pos`.
  - **`xp_start` / `xp_end`** are now the interval XP at exactly the fight's
    first and last second, not the nearest snapshot's.

  `PlayerExtractor` now reads OpenDota's once-a-second interval for the whole
  game, not just the first 600 s. `detect_opendota_teamfights` takes the new
  `interval_samples` and `aegis_events` arguments; without them it keeps the
  old approximation. `scripts/audit_opendota_parity.py` now compares
  `opendota_teamfights` with OpenDota's `teamfights` instead of comparing the
  number of gem's own fights.
- **`objectives` matches OpenDota.** `ParsedMatch.objectives` now equals OpenDota's
  on all 8 local fixtures, up from none. There were five causes:
  - **Tormentor kills credited the next kill's player.** The
    `CHAT_MESSAGE_MINIBOSS_KILL` chat event arrives just before its combat-log
    death, so it was pinned to the previous Tormentor kill, and the last kill had no
    player. `TormentorKill.killer_player_id` (and so `match.tormentors`) now pairs
    each chat event with its own death. The objective's `slot` and `team` come from
    the chat event, as OpenDota's do, so a kill by no player reads `slot` `-1`.
    On the 8 local fixtures, 11 of 13 Tormentor kills change player. Roshan
    conversions and farming context are unchanged, since they use the killer's
    team, which was already right. One smoke-fight follow-up changes its
    actor (8974053011).
  - **The Ancient was missing.** `building_kill` objectives now come from every
    combat-log building death OpenDota counts (towers, barracks, shrines and the
    Ancient). They are timed like the combat-log entry, which fixes two tower kills
    that were a second late. A kill with no killer name reads `unit`
    `"dota_unknown"`, as OpenDota prints it.
  - **Courier kills lacked `value`**, the bounty the chat event carries. `team` and
    `killer` also come from the chat event now.
  - **First blood could be the wrong death.** gem took the first hero death, but a
    hero killed by neutrals is not first blood. The objective now takes its killer
    and victim from the `CHAT_MESSAGE_FIRSTBLOOD` chat event, and adds OpenDota's
    `victim_player_slot`. Without the postgame summary, `first_blood_time` uses
    the death at that chat event too. On 8855188139 it was 240 s; it is now 344 s,
    as in OpenDota.
  - **Objectives in the same second follow replay order**, not building kills
    first.

  The `opendota_objectives` DataFrame gains `value` and `victim_player_slot`
  columns.
- **The fountain anchors are the fountains.** `map_constants.json` put the fountains
  at (9684, 9684) and (23120, 22350), fitted to the 7.40 report map image. The
  replay's fountain entities (`CDOTA_Unit_Fountain`) sit at (8928, 9446) and
  (23792, 23232) on every local fixture, 793 and 1,109 world units away. The anchors
  (and `catalog.load_map_constants()["fountains"]`) now use the entity positions.
  - `region_of` splits the halves at the perpendicular bisector of the two fountains.
    Their midpoint is 51 units from the map centre (16384, 16384); the old anchors'
    midpoint was 367 units off.
  - Territory depth now reaches 1.0 at the enemy fountain, as documented. It used
    to reach 1.0 at the old anchor, 800 to 1,100 units short of it.
  - On the 9 local fixtures, no Roshan conversion tag or status changes. Territory
    coverage and depth values shift, 9 of 31 conversion scores move (8 by 1 or 2
    points, one by 6), and one ward-count driver changes. `territorial_advance`
    changes on 94 of 8,391 farming segments (1,307 to 1,281 on the calibration
    corpus). `map_context` enemy presence by half changes in 326 of 1,952 buckets.
    No neutral camp changes map half.

- **Neutral camp zones sit on the camps.** The 28 zone centres in `camp_zones.json`
  were hand-placed 125–700 world units (mean 322) from where the camps are. Each is
  now the position of its camp's `CDOTA_NeutralSpawner` entity. That position is the
  same in all 9 local 7.41 fixtures, and the neutral creeps spawn within about 100
  units of it. Ids, types, topology and radii are unchanged, and every observed
  spawn falls well inside its zone. The legacy `neutral_camps.json` centres (used by
  `map_context`) move with them; no camp changes map half.
  - The catalog is now `version` 3 with `dota_patch` "7.41", so `FarmingRoute` /
    segment `camp_catalog_version` and `camp_map_patch` read `3` and `"7.41"`.
  - On the 9 fixtures, farming routes find 8,391 camp segments instead of 8,269,
    with 8,525 neutral kills inside them instead of 8,342. 2,901 segments have
    strong farm evidence, up from 2,706, and 3,622 are transit-like, down from
    3,775. About 6.5% of the neutral deaths the camp audit assigns change camp.
    The largest moves are at camps 4 (+241 segments), 6 (−153), 9 (+116) and
    19 (−96). The farming-context corpus is regenerated.
  - Camp 10 stays annotated `large`, but its spawner reports a medium camp; it is
    flagged for review.

- **Ward cells round the way OpenDota rounds them.** gem rounded ward positions with
  Python's `round()`, which rounds half to even, and skipped OpenDota's first rounding
  to one decimal. That put some wards one cell off, e.g. `[91,156]` for `[92,156]`.
  `obs` and `sen` now match OpenDota for 80 of 80 players, up from 64 and 56. The
  `obs_left_log` / `sen_left_log` keys use the same rounding.

- **The purchase timeline matches OpenDota.** `purchase_log`, `purchase_time`,
  `first_purchase_time`, `purchase` and the ward-purchase counts now match
  OpenDota for 80 of 80 players on the local fixtures. Before, `purchase_log` and
  `purchase_time` matched for 24, `purchase` for 76, and the observer and sentry
  counts for 46 of 49 and 39 of 43. There were three causes:
  - **When starting items are read.** OpenDota reads each player's starting
    inventory at the first once-a-second interval where the hero exists, at the
    start of a tick, and times it with the same clock as rune pickups. gem read it
    at its own first per-second snapshot, so starting items were a second early or
    late. Sometimes an observer and a sentry had also merged into a dispenser in
    between. Starting items now come from OpenDota's read and carry `game_time_s`.
    Like OpenDota, the read only waits for the player resource entity, not for
    all ten players, so starting items are still recorded in a truncated replay
    or a custom match with fewer players.
  - **Ward dispensers.** The combat log records a `ward_dispenser` purchase
    whenever an observer and a sentry ward merge. OpenDota leaves these out of
    `purchase_log`, `purchase_time` and `first_purchase_time`, as it does recipes,
    and still counts them in `purchase`. gem now does the same.
  - **Purchases at exactly 0:00.** OpenDota replaces a `first_purchase_time` of 0
    with the item's next purchase time, and gem now does the same.
- **Rune pickups and chat-based objectives are timed the way OpenDota times
  them.** OpenDota stamps chat events with its clock at the start of each tick,
  which reads the network tick the previous tick left behind. gem timed rune
  pickups from the replay tick, and rebuilt objectives such as courier kills from
  combat-log deaths, so about one in four players' rune times and some objectives
  were a second off.
  - `PICKUP_RUNE` entries now carry `game_time_s`, and `runes_log` matches
    OpenDota for 80 of 80 players (473 of 473 pickups).
  - Courier, Roshan, Aegis and first-blood objectives take their time from the
    matching chat event; the 10 that were a second off now match.
  - `ReplayParser.opendota_tick_start_raw_s` and `opendota_start_s` expose that
    clock.
- **Hero names come from the replay's own name table on current replays.**
  `PlayerExtractor` read the entity name index only from the older
  `m_nameStringableIndex` field, so on current replays (which carry
  `m_nameStringTableIndex`) every hero kept a name guessed from its entity class.
  That guess is wrong for compound names: Queen of Pain became
  `npc_dota_hero_queen_of_pain` instead of `npc_dota_hero_queenofpain`, so her
  `hero_id` was `0`. Because fight detection matches combat-log names to
  `hero_name`, none of her kills, damage or ability uses counted in any fight
  either. On replay 8855242704 `hero_id` now matches OpenDota (80 of 80 players
  across the fixtures), and her fight rows are filled in. The other fixtures
  are unchanged.
- **`first_blood_time`, `pre_game_duration`, `radiant_score` and `dire_score`
  come from the postgame summary.** The replay's embedded `CMsgDOTAMatch` carries
  all four, and they equal OpenDota's on every local fixture. gem had reconstructed
  first blood from the first hero death (1 s off on 5 of 8 fixtures), summed team
  scores from player kills (off on 2 of 8, e.g. 31 vs 33), and left
  `pre_game_duration` at `0` (it is 90). Without the summary, the reconstructions
  remain.
- **The daily protobuf watch can open its update PR again.** It had failed every
  run since the upstream Dota 2 protos last changed. The failure was in its own
  check, which imported every generated module into one process. Upstream's
  `steammessages.proto` and `steammessages_base.proto` declare the same custom
  options, so that check could never pass. The new
  `scripts/check_proto_imports.py` imports each module in its own interpreter;
  the one known conflict, `steammessages_base_pb2`, which nothing imports, must
  fail with exactly that error. No generated binding or runtime behavior changes.
- **Illusions of enemy heroes no longer steal combat-log credit.** gem mapped a
  combat-log hero name to whichever entity of that hero class had updated last.
  Dark Seer's Wall of Replica, Shadow Demon's Disruption and Morphling's Replicate
  create illusions of *enemy* heroes that carry the caster's player ID, so while
  one existed the real hero's entries went to the caster. When it disappeared,
  the name was dropped and the real hero's entries were lost until its next
  update. A name now maps only to the player's own hero (the controller's
  `m_hAssignedHero`, else PlayerResource's `m_hSelectedHero`), and the mapping is
  never removed, as OpenDota's `name_to_slot` works.
  - On replay 8974053011 (a Dark Seer game), `gold_reasons`, `xp_reasons`,
    `damage`, `damage_taken`, `damage_inflictor`, `damage_inflictor_received`,
    `damage_targets`, `healing`, `ability_uses` and `hero_hits` now match OpenDota
    for 10 of 10 players instead of 4. `killed`, `ability_targets`, lane and
    neutral kills, purchases, `kills_log` and the per-minute running totals are
    corrected too.
  - On 8868259993 (an Ember Spirit game), an Ember Spirit tower kill and a
    courier kill were credited to a Radiant player; they now match OpenDota.
    The other 7 local OpenDota fixtures parse byte-identically.
- **Per-player current gold and gold spent are correct.** `ParsedPlayer.gold_t`
  was all zeros on current replays. It read `CDOTAPlayerController.m_iGold`, a
  field those replays don't have.
  - `gold_t` is now current unspent gold from the team data entity
    (`m_iReliableGold + m_iUnreliableGold`). At game end it matches OpenDota's
    `gold` to within a gold or two. The DataFrame `gold` column, the CLI's final
    gold, and the HTML movement view read it and are fixed too.
  - `gold_spent` was total earned gold minus that zero, so it equalled total
    earned gold. It now comes from the replay's embedded postgame summary
    (`CMsgDOTAMatch`) and matches OpenDota exactly. It is `0` when the summary
    is missing, as `gold_per_min` is, because earned minus current gold is not
    gold spent.
  - On replays without complete interval data, `gold_t_min` fell back to current
    gold. It now uses cumulative earned gold, as OpenDota's `gold_t` and the
    interval path do.
- **Minute zero of the per-minute curves is sampled when OpenDota samples it.**
  OpenDota reads an interval every raw clock second from pregame and labels the
  one at the rounded game start as t=0. gem waited until the game start was
  visible, which can be up to a second later.
  - On replay 8855242704 the start appeared only after gem's rounded clock
    already read 1, so minute 0 was skipped. `gold_t_min`, `xp_t_min`,
    `lh_t_min`, `dn_t_min`, `net_worth_t_min`, `times_min`/`game_times_min`,
    `radiant_gold_adv` and `radiant_xp_adv` had 69 entries and were shifted one
    minute early. So were the laning stats (`lane_efficiency_pct`,
    `lane_total_gold`, …) that read minute 10. The per-minute running totals
    (`total_hero_damage_t_min`, …) still had 70, so indices disagreed between
    fields.
  - On 8974053011 a last hit landed in that gap and showed up in `lh_t_min[0]`.
  - All per-minute arrays now match OpenDota on every local fixture. On the
    other fixtures only the minute-0 tick stamp (`times_min[0]`) moves, to the
    tick OpenDota samples, which can precede `game_start_tick` by under a
    second. `ReplayParser.raw_game_time_s` exposes the raw clock this uses.
- **A bug in a callback no longer silently cuts a parse short, and partial
  parses are visible.** `ReplayParser.parse()` caught every exception, so any error
  in gem's extractors or in your own handlers became the warning "Replay stream
  ended early" and a partial result. That error was also never passed on to the
  result, so `gem.parse()` and `parse_many()` reported partial parses as success.
  - Only problems in the replay data end a parse early now: a
    `gem.ReplayDataError`. gem reports its own protobuf, Snappy, and bitstream
    decoding failures that way. Everything else propagates, including errors your
    callbacks raise.
  - The stream detects a truncated file itself and raises
    `gem.TruncatedReplayError`, a `ReplayDataError` that is also an `EOFError`.
  - `ParsedMatch.parse_error` and `truncated_at_tick` record why and where a
    partial parse stopped. `ParseResult.complete` is `False` for one.
  - Existing data errors now subclass `ReplayDataError` but keep their old types,
    so `except` clauses written for them still match: `BufferReadError` is an
    `EOFError`, an unknown string table a `KeyError`, LZSS tables
    `NotImplementedError`, entity-table inconsistencies a `RuntimeError`, and a
    varint overflow an `OverflowError`.
  - Behavior change: `gem.parse()` on a missing file now raises
    `FileNotFoundError` instead of returning an empty match.
- **Combat-log entries by non-hero units are credited like OpenDota.** When an
  entry's attacker wasn't a hero, gem searched for a unit with that name and
  credited its owner. That search never matched on current replays, because the
  name field was renamed. When it did match, it picked whichever unit came first,
  so all 10 couriers' ability uses would go to one player. gem now credits only
  heroes, as OpenDota's `CreateParsedDataBlob` does. Kills by summons still reach
  their owner: in the replays checked, every kill by a boar, hawk, Brewmaster
  spirit, or Warlock golem names the owning hero as its damage source. Output on
  current replays is unchanged, and `gem.parse()` no longer scans every entity
  slot about 2,500 times per match (about 5 s faster on a 99-minute replay).
- `EntityManager.find_by_npc_name()` works on current replays, which name the
  field `m_nameStringTableIndex`. It reads the old spelling as well.
- **String tables now decode index jumps, key history, and empty updates like
  Clarity.** gem followed Manta, which gets three rules wrong:
  - An entry that jumps ahead moves relative to the previous one
    (`index += varint + 2`); gem set it absolutely (`varint + 1`).
  - Names can reuse the start of one of the last 32 entries' names, counting
    every entry; gem counted only entries that sent a name.
  - An update without a value clears the old one; gem kept it.

  `ActiveModifiers` names each entry by its index, so a replay shows the correct
  rule. On a 99-minute replay, Clarity's rules put all 279 jumped-to entries at
  the index their name says, and gem's put none there. gem's copy of that table
  was wrong from about ten minutes in: at the end, 42 of 1,774 modifiers were in
  place. The tables gem reads (`CombatLogNames`, `instancebaseline`,
  `EntityNames`) never jump in the replays checked, so parse output is unchanged.
  gem now also handles `svc_ClearAllStringTables`, and string-table errors name
  the table.
- **`Entity.to_map()` now returns the entity's values.** It returned a copy of a
  dict that only tests wrote to, so on a real replay it was always empty. It now
  lists every stored value by the names `get()` accepts, like Manta's
  `Entity.Map()`. Array lengths and table presence flags are left out. When a
  class declares the same field name twice, as `DataTeamPlayer_t` does with
  `m_nPlayerID`, only the first field is listed, the one `get()` reads.
- **Variable-length entity arrays now shrink.** When a variable-length array or
  table got a new length after it had elements, gem ignored the length, as Manta
  does. Elements past the new length stayed readable, and the length itself
  could not be read: `entity.get("m_vecPlayerTeamData")` returned an internal
  `FieldState` object. gem now follows Clarity. A new length drops the elements
  past it, and reading the array's own name returns its length. Reading a fixed
  table's own name returns its presence flag, which is `True` once the table has
  fields.

  A 99-minute replay had 1,159 such shrinks, for example
  `m_vecKnownClearCamps` dropping to 0 while 28 old camps stayed, and
  `CDOTATeam.m_aPlayers` going from 14 to 13. Nothing in `ParsedMatch` reads
  these arrays, so parse output is unchanged. Raw entity access through
  `on_entity` sees the corrected values.
- **Quantized-float flags now match Manta and Clarity.** Whether a quantized
  float keeps its round-up/round-down/encode-zero flags, and so how many bits
  each value uses, depends on exact float comparisons that gem did in 64-bit
  arithmetic while the reference parsers use 32-bit. For `m_flSpriteFramerate`
  on `CSprite`/`CSpriteOriented`, gem dropped the round-up flag and would have
  read one bit too few per value, misreading the rest of the packet. No replay
  checked contains a sprite entity, so no output changes; decoded values keep
  their 64-bit precision.
- **Hero mana was 1/8 of its real value.** The send-table schema was parsed
  before the game build was known, so it was treated as build 0 and the
  pre-955 patch shrank `m_flMana` / `m_flMaxMana`'s range from the replay's own
  0–65,536 to 0–8,192. `ReplayParser` now records the build as soon as
  `svc_ServerInfo` arrives, as Manta does. This fixes `Entity.get_float32("m_flMana")`,
  `PlayerStateSnapshot.mana` / `max_mana`, and `PlayerTimeSeries.mana_t` (e.g.
  Queen of Pain's level-7 max mana: 91.5 → 732.3). `ParsedMatch` output is
  unchanged: it doesn't include mana.
- **32-bit varints wrap like Valve's reader.** `BitReader.read_varuint32`
  could return values up to 35 bits, and `read_varint32` values outside the
  int32 range, when a 5-byte varint's last byte was above `0x0F`. Both now keep
  the low 32 bits before zigzag decoding, as Valve's `bf_read::ReadVarInt32` and
  Manta do. Valve's writer never produces such bytes, so real replays parse the
  same; only malformed input is affected.
- **Chat channel labels match the documented contract.** `ChatEntry.channel`
  was `"team"` for every channel except all-chat, so guild, spectator, coach, and
  broadcast chat were reported as team chat. It is now `"all"` for all-chat,
  `"team"` for team chat (`DOTAChannelType_GameAllies`), and the raw channel number
  as a string for anything else (for example `"13"` for spectator chat), as
  OpenDota does. The HTML report shows those as `CH 13`.
- **Parquet schemas no longer depend on match content.** Before this fix, the
  same table could get a different Parquet schema in different replays, so
  `read_parquet_table` and other multi-file readers could not combine them.
  Every table in `CORE_TABLES` and `OPTIONAL_GROUPS` now has the same columns
  and types for every match, including an empty one. Examples of the old
  drift: all-`None` columns were written as the Arrow `null` type (for example
  `vision_modifiers.remove_modifier_duration_s`); `player_summary.lane_gold_adv`
  and `smoke_members.player_id` switched between `int64` and `double`;
  `player_buyback_log` had no columns when a match had no buybacks; and
  `objectives.x`/`y`/`killer_player_id` only existed when banner-plant or
  Tormentor rows did.
- Docs: `DEM_FileInfo` was described as arriving early; it is the last envelope
  in the file. Header bytes 8–15 are the `DEM_FileInfo` and `DEM_SpawnGroups`
  offsets, not unspecified metadata. S2 combat-log names are string-table
  indexes, not pre-resolved names (`CLAUDE.md`).
- The atlas generator missed `import public` lines (such as
  `dota_shared_enums.proto` → `events.proto`) and printed placeholder
  `Syntax`/`Package` values.

## [0.10.0] - 2026-09-24

Slims the tabular export to flat core tables. DataFrame and Parquet output no
longer repeats every per-player statistic on every sampled row, and the
post-parse analysis tables are now opt-in. On a 40-minute replay
(`8822520406`), peak memory while building DataFrames drops from 832 MB to
296 MB, total table size from 497 MB to 54 MB, and `build_dataframes` time from
11.0 s to 3.3 s. **Breaking for DataFrame/Parquet consumers:** the `players`
table is replaced, and the analysis and OpenDota tables need `include=`.

JSON becomes the full-fidelity format and can now be loaded back:
`gem.load_json()` rebuilds a `ParsedMatch` from `to_json` output in about 3 s,
instead of re-parsing the replay (about 60 s on the same fixture), and
`gem.analyze()` bundles every post-parse analysis so it can be embedded in the
JSON.

Upgrading from 0.9: read `frames["player_summary"]` and
`frames["player_timeseries"]` instead of `frames["players"]`; pass
`include=["analysis"]` (or `--include analysis`) for the farming, smoke-fight,
Roshan-conversion, and teamfight-positioning tables; and replace
`parse_many_to_dataframe` / `gem batch --format dataframe` with
`parse_many_to_parquet` plus `read_parquet_table`. `ParsedMatch`, the existing
JSON fields, and the other public APIs are unchanged, and Python 3.10+ support
is preserved.

### Added

- **`gem.load_json(path)` and `gem.from_dict(data)`.** Rebuild a `ParsedMatch`
  from `to_json` output, or from a bare `to_dict` payload written by older
  versions. Enums, tuples such as `position_log`, integer keys such as
  `final_items`, and `game_clock` come back with their original types, so the
  loaded match equals the parsed one and every analysis helper works on it.
  Unknown keys are ignored, missing keys use field defaults, and a newer
  `schema_version` raises `ValueError`. The `analysis` section is not decoded;
  call `gem.analyze()` on the loaded match.
- **`gem.analyze(match)` and `gem.MatchAnalysis`.** Run the smoke, smoke-fight,
  Roshan-conversion, farming-route, and teamfight-positioning analyses with
  their defaults in one call.
- **Analysis in JSON.** `to_json(match, analysis=...)`,
  `parse_to_json(path, analyze=True)`, and
  `gem parse --format json --analysis` embed the analysis results under a
  top-level `analysis` key.

- **`player_summary`, `player_timeseries`, and `player_breakdowns` tables.**
  `player_summary` has one row per player with every end-of-game scalar,
  including the damage-type split and the largest hero hit
  (`max_hero_hit_value`/`_inflictor`/`_target`/`_time`). `player_timeseries`
  holds the sampled `gold`, `total_earned_gold`, `total_earned_xp`,
  `net_worth`, `lh`, `dn`, and `xp` by tick. `player_breakdowns` exports the
  per-player dict statistics (`damage`, `damage_targets`, `ability_uses`,
  `purchase`, `gold_reasons`, `lane_pos`, `killed`, and more) in long form as
  `(player_id, stat, key, subkey, value)`.
- **`teamfight_players` table.** One row per fight and player, holding the
  scalar `TeamfightPlayer` stats and joined to `teamfights` by `fight_index`.
- **`include=` table groups.** `build_dataframes`, `parse_to_dataframe`,
  `to_parquet`, `parse_to_parquet`, and `parse_many_to_parquet` accept
  `include=["analysis"]` and/or `include=["opendota"]`. The CLI takes a
  repeatable `--include GROUP` flag on `gem parse --format parquet` and on
  `gem batch`. `gem.results.dataframes.CORE_TABLES` and `OPTIONAL_GROUPS` list
  the table names.
- **`gem.read_parquet_table(output_dir, table)`.** Loads one table across every
  replay directory written by `parse_many_to_parquet`, adding a `replay` column.
- `pyarrow` is now in the `dev` dependency group, so the Parquet tests run
  locally instead of being skipped.

### Changed

- **`to_json` output carries `schema_version` and `gem_version`.** Both keys
  sit at the top level beside the unchanged `ParsedMatch` fields, so existing
  readers keep working. `gem.SCHEMA_VERSION` is the current layout version.
  `to_dict(match)` still returns the bare match fields.
- **`to_json` writes strict JSON.** A `NaN` or infinite float now raises
  `ValueError` instead of producing a non-standard `NaN`/`Infinity` literal.
  None occur in current parser output.

- **`players` DataFrame removed.** It is replaced by `player_summary`,
  `player_timeseries`, and `player_breakdowns`. The old table repeated about 70
  constant columns, including 17 dict-valued columns, on every sampled row. Its
  `final_net_worth`/`final_last_hits`/`final_denies` columns are
  `net_worth`/`last_hits`/`denies` in `player_summary`.
- **Analysis and OpenDota tables are opt-in.** Pass `include=["analysis"]` for
  `teamfight_positioning`, `roshan_conversions`, `roshan_conversion_fights`,
  `smoke_fight_*`, and `farming_*`, which runs those analyses only when asked.
  Pass `include=["opendota"]` for `opendota_objectives` and
  `opendota_teamfights`.
- **Every DataFrame/Parquet table starts with a `match_id` column** (`0` when
  the replay carries no match ID).
- **Core tables hold only primitive cells.** `teamfights` drops its nested
  `players` column (see `teamfight_players`), and adds `fight_index`.
  `smoke_events` drops `participants` (already in `smoke_members`) and joins
  `smoked` with `";"`. `vision_modifiers.evidence_gaps` and
  `vision_modifier_pairing_issues.candidate_add_ticks` are joined with `";"`.

### Deprecated

- **`parse_many_to_dataframe`.** It emits a `DeprecationWarning`: it keeps
  every parsed match and every table in memory until the batch finishes, and
  it drops failed replays without a report. Use `parse_many_to_parquet` plus
  `read_parquet_table` instead.

### Removed

- **`gem batch --format dataframe`.** Use the default per-replay Parquet
  layout and `gem.read_parquet_table()`.

## [0.9.0] - 2026-09-24

Adds evidence-first match analysis built on authoritative replay visibility:
per-team hero and NPC visibility timelines, hardened smoke and vision-modifier
lifecycles, point-vision assessment with explicit evidence gaps, teamfight
positioning, smoke-to-fight insights, calibrated Roshan conversion evidence, and
farming routes with comparative context. It also adds a pause-aware in-game
clock (`ParsedMatch.game_clock`) and `ParsedMatch.post_game_tick`.

Some outputs change relative to 0.8.0. In matches with pauses,
OpenDota-compatible objective and ward-expiry times now follow the in-game
clock (building kills match OpenDota exactly). Roshan, smoke, and ward-impact
windows now end when the Ancient falls rather than at the end of the recording,
which changes some Roshan Aegis fates and tags. Reports show in-game times and
the real match duration. Roshan `conversion_score` / `conversion_label` are
deprecated and remain available through the 0.9 line. Existing constructor
positions, public APIs, and Python 3.10+ support are preserved.

### Added

- **Evidence-first farming routes.** Add deterministic camp-zone assignment,
  sample-gap and large-jump boundaries, same-camp micro-exit merging, neutral
  and fresh cumulative-resource support, explicit strength/gap records, public
  Python models, and flat route/segment/point DataFrame exports. Dense parsed
  players now preserve cumulative total-earned XP alongside level-local XP. The
  final context layer adds explicit camp topology, contiguous distance,
  comparative local presence, modeled observer coverage, lane-tower state,
  bounded objective/territory provenance, composable tags, a normalized tag
  export, and a calibrated real-replay corpus. The Farming report consumes the
  same public records, leads with evidence and tags, preserves discontinuities
  while downsampling long routes, and exposes missing context instead of
  inserting neutral values.

- **Calibrated Roshan conversion evidence.** Add a reproducible real-replay
  corpus (including denied, stolen, expired, inferred-consumed, preexisting-
  fight, late, partial, and no-tag cases), inspectable tag and territory
  configuration, engagement-aware fight evidence, lifecycle/team provenance,
  bidirectional report links, and flat conversion/fight DataFrame exports.

- **Vision-aware smoke and fight insights.** Add reusable, bounded smoke-to-fight
  observations with exact event evidence, sampled formation context,
  authoritative visibility, ambiguity-safe association, and objective or ward
  follow-up. Public records, flat DataFrame exports, and cross-linked report
  views preserve incomplete evidence without assigning a success score or
  claiming why smoke ended.
- **Evidence-first teamfight positioning.** Add deterministic pre-engagement,
  engagement-start, first-death, and fight-end snapshots with bounded sampled
  positions, derived team geometry, authoritative opposing-team visibility,
  smoke/reveal context, and explicit completeness. A flat DataFrame export and
  interactive report map preserve missing or stale evidence without assigning
  qualitative positioning grades.
- **Evidence-aware point-vision assessment.** Add
  `assess_point_vision(...)` with explicit supported, unsupported, and
  incomplete states; bounded sampled-position provenance; observer lifetime
  and missing-evidence details; optional authoritative canonical-hero
  visibility; and target-specific reveal evidence kept separate from map-point
  coverage.
- **Evidence-preserving vision modifier lifecycles.** Classify direct reveals,
  reveal auras, and Gem carriers; retain protocol/source/duration/purge evidence,
  non-hero applications, conservative lifecycle states, and public ambiguous or
  orphan removal issues. JSON and stable flat DataFrame exports include both
  applications and pairing issues.
- **Evidence-first Smoke of Deceit analysis.** Preserve exact activation and
  per-hero modifier ticks, duration evidence, sampled application/removal
  positions, and authoritative enemy visibility; expose
  `build_smoke_analysis(...)` plus a flat `smoke_members` DataFrame. The report's
  new Smoke Operations card separates early removal, visibility, sampled enemy
  proximity, and follow-up fights instead of assigning a success score or a
  guessed break cause.
- **Authoritative hero visibility timeline.** Parse the Radiant and Dire
  `m_bNPCVisibleState` entity bitsets into change-only
  `ParsedMatch.hero_visibility_events`, expose tri-state
  `gem.hero_visibility_at(...)` queries, and preserve the optional Radiant/Dire
  visibility flags carried by Source 2 combat-log entries. JSON, DataFrame, and
  Parquet exports include the new visibility data; unavailable replay state is
  reported as `unknown`, never inferred to mean hidden.
- **Authoritative all-NPC entity visibility.** Add identity-safe, change-only
  packet-boundary visibility and lifecycle events for active networked Dota NPC
  entities, plus `entity_visibility_at(...)` and JSON/DataFrame export. This
  does not reconstruct arbitrary-point fog of war, attribute visibility
  sources, model temporary viewers, or simulate terrain/navigation.
- **Final Python performance profile.** Add a reproducible full-replay profiling
  harness and v0.8.0 public/core CPU and memory measurements, with exact output
  checks and an entity-field decode/apply boundary selected for a future Rust
  prototype. The harness rejects dirty parser sources or fixture manifests and
  incompatible public output hashes before saving measurements. No parser
  behavior or runtime requirement changes.
- **Pause-aware game clock and match end.** Record in-game pauses from the
  game-rules entity (`m_bGamePaused`, `m_nPauseStartTick`,
  `m_nTotalPausedTicks`) and expose them as `ParsedMatch.game_clock`
  (`gem.GameClock` / `gem.GamePause`) with `game_time_at`, `game_seconds_at`,
  `tick_at`, and `format_tick`. Add `ParsedMatch.post_game_tick`, the tick the
  Ancient fell, since `game_end_tick` is the end of the recording and can run
  many minutes later. The match DataFrame gains a `post_game_tick` column.

### Changed

- **Roshan compatibility migration.** Formally deprecate the aggregate
  `conversion_score` and exclusive `conversion_label`, retain them through the
  0.9 line, remove them from reports, and prefer raw differential evidence,
  status, and non-exclusive tags. Unknown structure or Tormentor attribution is
  now counted and never silently credited.

- **Patch 7.41 report map.** Replace the default patch 7.40 report background
  with Liquipedia's patch 7.41 map, normalized to the existing 8,878 × 8,356
  canvas so report layout and coordinate projection dimensions stay stable.
- **Safer experimental vision interpretation.** `estimate_vision(...)` keeps
  its compatibility list result while using the hardened freshness and ward
  boundary rules, and direct-target modifiers no longer act as unlimited
  arbitrary-point sources. The kill feed now reports authoritative
  visible/hidden/unknown hero state instead of inferring a blind kill from an
  empty geometry result.
- **Evidence-first Roshan conversion.** Harden Aegis attribution and per-Roshan
  boundaries, add signed fight, tier-weighted structure, gold, XP, sustained
  territory, forward-ward, and Tormentor differentials, and replace the report's
  exclusive-label emphasis with non-exclusive tags, paired occupancy maps,
  resource slopes, and a two-sided event timeline. Existing public conversion
  fields and constructor behavior remain available for compatibility; missing
  telemetry is now reported as unavailable instead of a neutral zero.
- **README refresh.** Rework the project README into a concise landing page,
  update API and replay-scope guidance, remove stale release, roadmap, and sample
  claims, and replace the legacy screenshot gallery with current overview,
  vision, and teamfight views.

### Fixed

- **In-game times after pauses.** OpenDota-compatible objective times, ward
  expiry (`obs_left_log` / `sen_left_log`) times, the lane-position window, and
  OpenDota teamfight `xp_start` / `xp_end` sample points no longer count paused
  ticks as game time. On TI2026 match 8860187335 (one 22-second pause) objective
  times were up to 21 s late; building kills now match OpenDota exactly.
- **Match reports show the in-game clock.** The header shows the match duration
  instead of the recording length (65:52 → 50:05 on match 8860187335), every
  report time and the ward-map playback label are pause-aware, Roshan respawn
  windows account for pauses, and Movement tab frame labels are measured from
  the horn instead of from the first replay tick.
- **Analysis windows end when the Ancient falls.** Roshan conversion, smoke
  follow-up, smoke lifecycle, and ward vision-impact windows are bounded by
  `post_game_tick` instead of the end of the recording. An Aegis still held when
  the game ends now reports `aegis_fate="game_end"` instead of `expired`,
  `game_closing` can fire on real replays, and final windows no longer report
  territory or economy evidence as unavailable merely because they ran into the
  post-game recording. Roshan net-worth and XP differentials now map minute
  samples to ticks through the pause-aware clock. The calibration corpus and
  tag-frequency audit are updated accordingly (`game_closing` 0 → 5,
  `counter_conversion` 3 → 7 of 31 conversions).
- **Report map in source checkouts.** `ReportAssets.auto()` now falls back to
  the repository's `assets/maps/Game_map_7.41.jpg` when the user cache has no
  map and no `fallback_map` is given, matching the existing icon fallback.
  Reports built directly through the Python API in a checkout previously had no
  map, so map panels were blank and the Movement tab was omitted.
- **Pause-aware smoke lifecycle matching.** Associate modifier removals using
  reported elapsed duration or pause-aware game time before falling back to raw
  replay ticks, so a long pause cannot leave a legitimate removal unobserved.
- **Dota protobuf ping failure bitmasks.** Regenerate the public descriptors so
  `CMsgClientPingData.region_ping_failed_bitmask` and
  `CSODOTAPartyMember.region_ping_failed_bitmask` use the upstream `uint64` type
  instead of `uint32`.

## [0.8.0] - 2026-09-08

Reduces parser lookup, decoding, and sampling overhead and bounds outstanding
replay results during batch Parquet export. Public APIs, result models, and
Python 3.10+ support remain unchanged.

### Fixed

- Bound outstanding replay results during batch Parquet export and release each match after writing. Parquet export now documents a cooperative batch deadline, including writing, and preserves partial outputs on failure.

### Changed
- **Parser record compatibility study.** Evaluate slotted records and document
  their memory tradeoffs while retaining public dataclass dictionaries, dynamic
  attributes, and weak-reference support.
- **Python runtime guidance.** Document controlled CPython 3.10–3.13 parser
  benchmarks and a separate 3.14 dependency-environment comparison, with
  compatibility results and reproducible measurements for macOS arm64.
- **Lower field-decoding overhead.** Specialize shallow compact field-state paths
  and store Huffman operation/count lookups in compact byte tables.
- **Less interval-frame copying.** Read team values at sampling boundaries after
  the initial interval, preserving minute-zero history and terminal counters.
- **Less draft polling.** Stop scanning draft slots after the game-start tick,
  preserving start-tick assignments and late hero-name resolution.
- **Lower string-table payload overhead.** Use bulk byte reads for larger payloads,
  preserving partial-byte packing and truncated-input behavior.
- **Less repeated test setup.** Share read-only replay results across integration
  checks and separate fast, offline, and live-network test commands.
- **Lower player sampling overhead.** Reuse guarded player-ID resolutions and
  select hero candidates before constructing full snapshots, preserving attribution
  and sampling behavior.
- **Faster teamfight snapshot lookup.** Reuse binary-search tick indexes for
  chronological position and XP queries, preserving ties and unordered-input
  compatibility.
- **Fewer summon ownership scans.** Skip redundant entity lookups for damage
  events with a source name and no positive stun duration, preserving damage,
  stun, ability/item usage, and kill attribution.
- **Lower entity-operation check overhead.** `EntityOp.has()` checks flag values
  directly, avoiding `IntFlag` operation overhead in extractor callbacks while
  preserving overlap semantics and integer-mask compatibility.

### Compatibility and known limitations

- **Batch Parquet timeout.** `parse_many_to_parquet()` uses one cooperative
  deadline covering parsing and interleaved writing after path collection.
  Running parses and synchronous writes are not forcibly interrupted; cleanup
  can exceed the deadline and partial outputs remain on failure. Other batch
  APIs retain their existing timeout behavior.
- **Existing PyArrow limitation.** Full-replay export with PyArrow 21.0.0 can
  fail on an empty `ability_targets` struct. The batch-memory study used the
  supported Fastparquet engine for both revisions; this release does not change
  engine selection or resolve that serialization limitation.
- **Performance scope.** Improvements depend on workload and environment.
  Large-batch throughput measurements were inconclusive under host contention;
  bounded result retention does not imply constant total RSS or a guaranteed
  throughput improvement. See the [parser performance studies](docs/deep-dives/parser-performance.md)
  and [batch-export measurements](https://github.com/whanyu1212/gem-dota/pull/181#issuecomment-5572954464).

## [0.7.1] - 2026-09-04

Improves full-replay parsing speed without changing public APIs or normalized
parser output, and makes integration fixture selection reproducible across
development environments.

### Added
- **Curated TI2026 replay corpus.** The short, medium, and long TI2026 qualifier
  replays are now named canonical, extended, and stress fixture tiers in the
  committed OpenDota manifest. The new `scripts/sync_opendota_fixtures.py`
  command downloads ignored full replays atomically and verifies their recorded
  decompressed size and SHA-256 digest.

### Changed
- **Compact cached field decoding.** Entity deltas now retain compact immutable
  field paths and reuse parse-scoped serializer decoder resolutions, reducing
  path allocation and repeated schema traversal without changing decoded state.
- **Shared compiled entity field access.** Entity field-name resolutions now
  live on parse-scoped serializers, and built-in parser/extractor hot loops
  reuse compiled field plans instead of allocating per-entity lookup caches.
- **Faster entity field traversal.** Nested entity field reads and writes now
  inline their slot and child checks, reducing core decoder overhead without
  changing the stored state model or missing-value behavior.
- **Lower per-entity parser overhead.** Replay parsing now skips unused
  entity-operation result tuples, deduplicates player sampling checks per tick,
  and caches stable hero-name resolution without changing parsed output.
- **Class-aware entity callback dispatch.** Built-in entity handlers are now
  precompiled into ordered class-ID-specific dispatch tables, avoiding callbacks
  for entity classes they do not consume while preserving catch-all callbacks and
  handler ordering.
- **Deterministic integration fixture selection.** Generic full-replay tests and
  examples now use the explicit short TI2026 fixture instead of whichever local
  replay happens to be found first. The DreamLeague performance baseline and
  feature-specific regression fixtures remain available, while replaced medium
  and long DreamLeague entries are retained as deprecated manifest records.
- **Documented parser performance profile.** A new maintainer deep dive records
  the benchmark method, the effect of the five Python optimization passes, output
  parity checks, measurement limitations, and the remaining CPU and memory work.

## [0.7.0] - 2026-09-02

Completes exact offline OpenDota parity for current complete replays by using
their embedded Game Coordinator postgame summary, closes the remaining
minute-zero boundary residuals, and exposes consumed-upgrade flags on each
player.

### Added
- **Exact consumed-upgrade flags.** `ParsedPlayer.aghanims_scepter`,
  `aghanims_shard`, and `moonshard` now mirror OpenDota's `0`/`1` flags from
  the replay-embedded Game Coordinator `permanent_buffs` summary. They remain
  `None` when that summary is unavailable, preserving the distinction between
  unknown and a confirmed zero; explicit API enrichment can populate or
  override them from either OpenDota's top-level flags or `permanent_buffs[]`.

### Fixed
- **Exact minute-zero interval phase.** Minute zero is now sampled immediately
  from the preceding observed team-data frame, while later minute boundaries
  retain their one-tick deferral. This excludes transient initialization values
  and same-tick bounty payouts without zeroing or subtracting legitimate
  pre-horn earnings, closing the remaining TI2026 gold-curve residuals under the
  strict 0.25% gate.
- **Exact offline postgame scalars.** Complete replays now decode the embedded
  `DOTA_UM_MatchDetails` / `CMsgDOTAMatch` summary and use its exact duration,
  `hero_damage`, `tower_damage`, `hero_healing`, GPM, and XPM values. Derived
  `total_gold` / `total_xp` now match OpenDota exactly without a network call;
  combat-log reconstruction and explicit API enrichment remain fallbacks.

## [0.6.0] - 2026-09-02

Aligns Gem's minute-level gold, XP, last-hit, and deny curves exactly with
OpenDota's effective sampling boundaries on current replays, adds explicit
game-time axes to time-series output, and refreshes the bundled Dota 2 protobuf
definitions.

### Added
- **Explicit game-time axes for minute curves.** `ParsedPlayer.game_times_min`
  and `ParsedMatch.game_times_min` now carry the game-relative seconds
  (`0, 60, 120, ...`) parallel to their minute arrays. The `players_minute` and
  `radiant_advantage` DataFrames expose the same axis as `game_time_s` plus the
  derived integer `minute`, so callers no longer need to infer time from list
  position or absolute replay ticks.

### Fixed
- **OpenDota minute-curve boundary parity.** Minute-zero interval samples now
  retain live player counters instead of synthetic zeros, remove only the
  observed one-unit earned-gold initialization offset, and sample one decoded
  network tick after the first rounded-minute crossing to match Clarity's
  effective `@OnTickStart` phase. Terminal recovery no longer fabricates a
  future interval boundary when postGame arrives before the next minute.
- **OpenDota validation alignment.** Minute curves are now joined by explicit
  game-minute keys before comparison, so equal-length shifted curves fail the
  gate instead of being compared positionally. End-of-game net worth, last hits,
  and denies are compared terminal-to-terminal; the misleading last-minute vs
  final-scalar rows were removed. In-tolerance residuals above the review band
  are reported as warnings without changing the validator's exit code.
- **Stricter OpenDota minute-curve gates.** Match gold/XP curve limits are now
  0.25% (from 3.0%/2.5%), player gold/XP limits are both 0.25% (from 3.0%),
  and the review band begins at 0.05%. Last-hit curves now allow
  `max(2, 0.25%)` instead of `max(5, 2%)`, deny curves allow one unit, and any
  count mismatch enters review. The separate terminal net-worth limit is
  unchanged because it compares replay state with a Steam-sourced scalar.

### Changed
- **Dota 2 protobuf definitions refreshed.** Regenerated the bundled Python
  bindings from the latest `SteamTracking/Protobufs` Dota 2 definitions through
  commit `e52bafd` (80 → 84 source files), including the new event proto modules
  and recent match-metadata, modifier, user-message, and network-message fields.
  The proto downloader now completes full refreshes reliably, and the compiler
  rewrites protobuf public imports for use inside the `gem.proto` package.

## [0.5.1] - 2026-09-02

Restores replay downloads for current Valve CDN archives while preserving
support for older replays.

### Fixed
- **`fetch_replay` on Zstandard replays.** Valve switched replay compression from
  bzip2 to Zstandard around late July 2026 while keeping the `.dem.bz2` URL
  extension, so `download_and_decompress` raised
  `OSError: Invalid data stream` on newer matches. The archive format is now
  detected from the payload's magic bytes (`BZh` vs `28 b5 2f fd`) instead of the
  filename, and both formats decompress correctly. Adds a `zstandard` dependency.
  Thanks to @codeturtleam for the report ([#137](https://github.com/whanyu1212/gem-dota/issues/137)).

## [0.5.0] - 2026-06-28

Extends the Roshan conversion analysis beyond the Aegis. Non-Aegis Roshan drops
(Cheese, Refresher Shard, Roshan's Banner) are now surfaced from the entity
stream, and a new banner→rax conversion signal links a planted Roshan's Banner
to a barracks push. All additions are backward-compatible: new `ParsedMatch` /
`RoshConversion` fields carry safe defaults and the public `RoshConversion`
constructor is unchanged for existing callers. Parse/export output for prior
fields is unaffected (OpenDota parity validator unchanged).

### Added
- **Roshan non-Aegis drops** surfaced on the conversion analysis. `RoshConversion`
  now carries `drops` (mirrors `RoshanKill.drops` — Cheese, Refresher Shard,
  Roshan's Banner, captured from the entity stream) and a `had_high_value_drop`
  convenience flag. These are descriptive only and do **not** affect
  `conversion_score`/`conversion_label`. The objectives DataFrame gains a `drops`
  column and the HTML Roshan Conversion section shows the drops per card plus a
  Drops summary-table column with a high-value marker.
- **Roshan's Banner plant tracking + banner→rax conversion signal.**
  `ParsedMatch.banner_plants: list[BannerPlant]` records each planted banner's
  tick, team, planter slot, and world position, recovered from the
  `CDOTA_Unit_Roshans_Banner` unit in the entity stream (the position-less banner
  *item* drop is unchanged). `RoshConversion` gains `banner_planted`,
  `banner_rax_conversion`, and `banner_rax_lane`: an associative (lane + time)
  signal flagging when a banner planted inside the conversion window was followed
  by an enemy barracks falling. Like the drop flags it is descriptive and does
  not affect the score/label. Surfaced in the report (a "Banner planted → Rax"
  badge on the card and a ⚑ marker in the summary Rax cell) and the objectives
  DataFrame (a `banner_plant` row type with coordinates). Note: gem does not
  store barracks world positions, so this is a lane-associative signal, not a
  proven banner-to-rax *distance* link.

### Fixed
- Roshan drop tracking now removes an item entity on any delete (bitwise
  `EntityOp.DELETED` test) rather than only the exact `DELETED_LEFT` composite, so
  a delete arriving without the `LEFT` bit no longer leaves a stale item in the
  drop snapshot.

## [0.4.3] - 2026-06-26

Adds per-buyback gold cost to the model and bundles a set of code-quality
refactors (#106). The one user-visible addition is `ParsedPlayer.buybacks` /
`gem.BuybackEvent`; the rest are behaviour-preserving internal cleanups with no
change to parse/export output (OpenDota parity validator unchanged).

### Added

- `ParsedPlayer.buybacks` — a list of `BuybackEvent` (`tick`, `player_slot`,
  `net_worth`, estimated `cost`) alongside the raw `buyback_log`; also added to the
  `player_buyback_log` DataFrame (`cost`/`net_worth` columns) and exported as
  `gem.BuybackEvent`. The HTML report's buyback table reads this `cost` instead of
  recomputing it; the canonical formula lives in `gem.results.derived.buyback_cost`.

  **The `cost` is an estimate, not a measured value.** It uses Dota 2's published
  formula `200 + net_worth // 13` over net worth at the buyback tick, because the
  exact per-buyback cost is **not recoverable from the replay** — confirmed against
  all three major parsers: gem's entity gold-pool fields reflect gold *after* the
  deduction (before/after delta is zero) and the BUYBACK combat-log entry carries
  no gold amount; OpenDota records no per-buyback cost; and STRATZ's API `cost`
  field is `0` for every buyback (24 events across 3 matches). The
  reliable/unreliable split is likewise not provided.

  Buyback *detection* (event timing + hero) is **cross-validated against STRATZ** —
  times and hero IDs match exactly on every event in those matches. Only the cost
  *value* is an unverifiable formula estimate. (#119)

### Changed

- Refactored the HTML report's ward-map section (`reports/sections/vision.py`,
  `build_wards`) to inject its data through an inert
  `<script type="application/json">` tag — matching the cleaner pattern already
  used by the farming section in the same file — instead of interpolating it into
  the executable `<script>`. This removes ~240 lines of fragile doubled-brace
  (`{{ }}`) f-string escaping. No change to the rendered report. (#106 item #6)
- **Internal:** the inline Smoke-of-Deceit and vision-modifier collection logic
  (~100 lines of closures in `gem.api.parse`) is extracted into
  `gem.extractors.smoke_vision` (`SmokeExtractor`, `VisionModifierExtractor`),
  following the existing `attach()`/`finalize()` extractor contract. Both take the
  `PlayerExtractor` (same dependency pattern as `_CombatAggregator`) for live hero
  positions and the post-parse team back-fill. No output change — smoke groups,
  centroids, and vision-modifier windows are identical (verified end-to-end on a
  replay fixture); the extractors are internal and not part of the public API.
  (#106 item #2)
- **Internal:** the ~234-line per-player population loop in
  `results/assembly.build_parsed_match` is extracted into a dedicated
  `_populate_player_series(match, ...)` helper, shrinking the orchestrator from
  527 to ~310 lines. Each player slot is populated independently (no cross-player
  state), so the loop moved verbatim behind an explicit keyword-only signature.
  No output change — the OpenDota parity validator and the full suite are
  unchanged. (#106 item #3)

## [0.4.2] - 2026-06-25

Report asset-cache tooling and a documentation overhaul. No change to the
parsing pipeline or the supported parse/export API; the additions are the
report asset CLI and the `ReportAssets` cache surface.

### Added
- Report asset cache (`gem.reports.asset_cache`, exposed as `ReportAssets`):
  HTML reports can inline hero icons, item icons, and map images from a local
  user cache instead of bundling them in the wheel. New CLI subcommands under
  `python -m gem reports assets`:
  - `path` — show the cache directories
  - `status [--strict] [--include-recipes]` — report which assets are present
    or missing (`--strict` exits non-zero when any kind is incomplete)
  - `download [--icons|--hero-icons|--item-icons] [--force] [--include-recipes]`
    — fetch icon assets into the cache (skips unchanged files)
  - `add-map <path> [--name NAME]` — copy a local map image into the cache
  All subcommands accept `--asset-dir`, and the cache root can also be set via
  the `GEM_REPORT_ASSET_DIR` environment variable.

### Changed
- HTML reports now degrade gracefully when no icon cache is present. Item rows
  (purchases, kill-feed inflictors, ward/rune legends) drop the icon and keep
  their existing text label rather than rendering an empty cell, and missing
  hero portraits fall back to the hero's name (in icon+name cells) or a sized
  placeholder that preserves the card footprint and team-color cue (draft cards,
  teamfight participant cards) instead of a grey 1×1 placeholder image. Reports
  generated without running `gem reports assets download` are now fully readable.
- Documentation site polished for production: code-first landing page with a
  replay-decoding hero, consolidated parser-internals deep dive, corrected API
  references in guides (`EntityManager.find_by_handle`, combat-log snippet
  imports), and fixed heading hierarchy across the experimental pages.

## [0.4.1] - 2026-06-24

Follow-up to the 0.4.0 OpenDota-parity release: brings the purchase aggregates
to exact parity, surfaces partial-parse state, and an internal extractor
consolidation. The supported top-level API is unchanged; the one behaviour
change is corrected purchase output (now exact vs OpenDota).

### Changed
- `ReplayParser.parse()` now logs a swallowed stream-end exception at `WARNING`
  instead of `DEBUG`, and records it on the parser as `ReplayParser.parse_error`
  (the exception) and `ReplayParser.truncated_at_tick` (the last tick reached);
  both stay `None` on a clean parse. The broad catch is intentional
  (truncated/partial replays legitimately raise on the final corrupt block, and
  parsing continues with whatever was read), but a genuine mid-stream
  decoder/extractor bug is indistinguishable from an expected truncated tail — at
  `DEBUG` it was invisible at the default log level, so silent partial output
  could look complete. Consumers can now inspect these attributes to detect a
  partial parse programmatically. No behavior change beyond log visibility and
  the new attributes.
- **Internal:** the duplicated `CDOTA_PlayerResource` scan and team-data field
  paths shared by `PlayerExtractor` and `IntervalExtractor` are consolidated into
  `gem.extractors._snapshots` (`scan_player_resource`, `team_data_prefix`,
  `team_data_field`, and the `TEAM_RADIANT`/`TEAM_DIRE`/`PLAYER_RESOURCE_SCAN_LIMIT`
  constants). No output change — the OpenDota parity validator and full suite are
  unchanged — but the two extractors no longer keep divergent copies of the scan
  loop and field strings. The intentionally-different `m_vecDataTeam` *reading*
  logic (the interval extractor's two-frame history) is left separate.

### Fixed
- OpenDota purchase parity (issue #95): per-player `purchase`, `purchase_time`,
  and `first_purchase_time` now match the OpenDota match API exactly (verified
  10/10 players on fixture 8855188139). Four corrections: (1) `purchase_time` now
  **sums** every buy time for an item — OpenDota's behaviour — instead of keeping
  only the last buy; (2) starting-inventory synthesis scans only slots 0-7 (main
  inventory + backpack 6-7, mirroring OpenDota's `getHeroInventory`) instead of
  0-16, so stash items are no longer miscounted as starting purchases; (3) removed
  the gem-original starting-window purchase dedup that under-counted multi-copy
  starting consumables (e.g. 2× `faerie_fire` counted as 1); (4) `purchase_log`
  now excludes recipes (matching OpenDota — recipes remain in the `purchase`
  count map). The earlier "needs a synthetic-inventory subsystem rewrite" note on
  this issue was based on a misreading of the OpenDota reference (it emits
  assembled items, not component+recipe — same as gem). Backed by a new
  fixture-backed integration test (`tests/test_purchase_parity_integration.py`).

### Note
- OpenDota's per-player `purchase` / `purchase_time` / `first_purchase_time`
  maps now match the OpenDota match API exactly (see Fixed; verified 10/10
  players on a validation fixture). The only residual is that pre-horn (negative)
  buy timestamps for starting items can differ from OpenDota by ±1s — boundary
  quantization on negative times only; counts and positive-time buys are exact.

## [0.4.0] - 2026-06-23

OpenDota match-API parity release. `gem.parse()` now reproduces most of
OpenDota's per-match and per-player schema directly from the `.dem` stream —
final inventories, OpenDota-style kill breakdowns, building-status bitmasks, the
unified objectives timeline, per-inflictor/per-target combat dicts, the purchase
timeline, and ward departure logs — plus a runnable `examples/opendota_parity.py`
that cross-checks the output against the real OpenDota match API. The supported
top-level API (`gem.parse`, `gem.ParsedMatch`, …) is unchanged; everything here
is additive.

### Added
- Report asset setup tooling: `python -m gem reports assets path/status/download/add-map`,
  `ReportAssets.auto()`, and importable cache helpers so HTML report users can
  populate local hero/item icon and map assets without shipping those assets in
  the wheel. The downloader validates cached PNGs and falls back across current
  and legacy Dota CDN icon paths.
- `ParsedPlayer.final_items` — end-of-game inventory by slot index (0-5 main,
  6-8 backpack, 9-16 stash), keyed item name with the `item_` prefix. Read from
  the hero entity at the game-end tick; verified to match OpenDota's
  `item_0`–`item_5` for every player on the validation fixtures. (Tier-1 coverage
  gap vs the OpenDota match API.)
- `ParsedPlayer.killed` and the derived kill scalars `ancient_kills`,
  `neutral_kills`, `lane_kills`, `courier_kills`, `observer_kills`,
  `sentry_kills`, `roshan_kills` — per-unit kill counts and OpenDota-style
  category totals, reshaped from `kills_log`. Verified to match OpenDota for
  every player without a transient summon army (8/10 on the validation fixture;
  see the multi-summon note below). Backed by a new bundled `ancients.json`
  data file and `gem.catalog.units` NPC classifiers.
- **OpenDota-shaped teamfights.** `ParsedMatch.opendota_teamfights` — a
  compatibility projection of teamfights matching OpenDota's
  `teamfights[].players[]` schema (temporal death-windows, 3-death minimum),
  alongside gem's native spatial `teamfights`. A game-ending throne fight whose
  window extends past the match duration is kept with its `end` clamped to the
  duration, rather than dropped.
- **Per-inflictor / per-target combat attribution** on `ParsedPlayer`:
  `damage_inflictor`, `damage_inflictor_received`, `damage_targets`,
  `ability_targets`, `hero_hits`, and `max_hero_hit` — spell/item-level damage
  breakdowns matching OpenDota's gating (enemy-hero, non-illusion targets;
  self-damage excluded; auto-attacks keyed `null`). `hero_hits`/`max_hero_hit`
  verified exact vs OpenDota.
- **Derived per-player scalars** on `ParsedPlayer`: `hero_id` (numeric),
  `level` (terminal), `gold_spent`, `life_state_dead`, `firstblood_claimed`,
  and `teamfight_participation` — the last two read from the authoritative
  `CDOTA_PlayerResource` fields OpenDota itself uses (10/10 exact). New
  `gem.catalog.hero_id()` helper.
- **Match-level scalars** on `ParsedMatch`: `radiant_score`, `dire_score`, and
  `first_blood_time` (game-clock, illusion deaths excluded).
- **Purchase timeline** on `ParsedPlayer`: `purchase` (item→count),
  `purchase_time`/`first_purchase_time` (game-seconds), `purchase_tpscroll`,
  `purchase_ward_observer`/`purchase_ward_sentry`, `observer_uses`/`sentry_uses`,
  and `observers_placed` — derived from `purchase_log`/`item_uses`, recipe
  handling matching OpenDota's `handlePurchase`.
- **Ward expiry logs + coordinate maps** on `ParsedPlayer`: `obs_left_log`/
  `sen_left_log` (OpenDota-shaped departure events with killer attribution) and
  the nested `obs`/`sen` `{x:{y:count}}` placement histograms. Ward coordinates
  in the OpenDota-shaped outputs are converted from world units to cell units
  (`world / 128`, per `Parse.java`) to match OpenDota; native `WardEvent` keeps
  world coords. `player_slot` uses OpenDota's 0-4/128-132 encoding.
- **Unified objectives timeline** `ParsedMatch.objectives` — one chronological
  OpenDota-shaped list merging `building_kill` and the `CHAT_MESSAGE_*` events
  (Roshan, Aegis, Tormentor, first blood, courier lost), alongside gem's native
  typed objective fields. Killers resolve source-first (summon/projectile kills
  credit the owning hero).
- **Building-status bitmasks** on `ParsedMatch`: `tower_status_radiant`/`_dire`
  and `barracks_status_radiant`/`_dire` — reconstructed offline from building
  kills using the Steam GC bit layout (the replay carries no such entity field).
  Verified **exact** vs OpenDota across validation matches.
- `ParsedMatch.courier_deaths` (and `gem.extractors.objectives.CourierDeath`) —
  courier deaths captured from the combat log, feeding the objectives timeline's
  `CHAT_MESSAGE_COURIER_LOST`.
- **Examples:** `examples/opendota_parity.py` — a runnable showcase of the
  OpenDota-parity outputs above (final inventory, kill breakdown, building-status
  bitmasks, objectives timeline, per-inflictor/per-target combat dicts, purchase
  timeline, ward departure logs, and the `gem.catalog.hero_id` / `gem.catalog.units`
  helpers). When a sibling `<match_id>.opendota.json` is present it cross-checks
  gem's output against the real OpenDota match API field by field. `examples/quickstart.py`
  gains a short teaser of these fields and a pointer to the full showcase.

### Fixed
- `PlayerExtractor._read_inventory` read only the legacy
  `m_pEntity.m_nameStringableIndex`; modern replays expose item names via
  `m_pEntity.m_nameStringTableIndex`, so inventory reads silently returned empty
  on those replays. Now tries both (mirroring `_read_abilities`), which also
  restores the starting-item synthetic `PURCHASE` entries emitted by
  `_diff_inventory`.
- Summon kills are now credited to the owning hero in `kills_log` (the combat
  aggregator's summon→owner fallback previously covered DAMAGE/ABILITY/ITEM but
  not DEATH), matching CLAUDE.md's stated rule and OpenDota's kill attribution
  for single-summon heroes (Warlock Golem, Lone Druid bear, etc.).
- `killed`-derived counts skip reincarnation/aegis *trigger* deaths
  (`will_reincarnate`), consistent with teamfight attribution — fixes a
  double-counted hero kill on heroes that reincarnate.

### Note
- Permanent buffs and the derived `aghanims_scepter` / `aghanims_shard` /
  `moonshard` flags remain **out of scope** for the parser: the relevant entity
  fields (`m_vecPermanentBuffs`, `m_nScepterUpgradeID`, `m_nShardUpgradeID`,
  `m_iAghanimsAbilityPoints`) stay zero across all validation replays — OpenDota
  sources these from Game Coordinator match data, not the `.dem` stream.
- Kill counts for heroes that field many transient, identically-named summons
  (Beastmaster boars/hawk, Brewmaster split units) under-count: gem resolves a
  summon to its owner by a single live name→entity lookup, which can't attribute
  each kill from an army of same-named units. Tracked as a follow-up.
- `ParsedMatch.pre_game_duration` is declared but currently always `0`: deriving
  it needs the `GAME_IN_PROGRESS` state-transition timestamp the parser does not
  yet expose (`m_flGameStartTime` is the clock anchor, not the pre-game span).
  Tracked as a follow-up.
- `ParsedMatch.objectives` `building_kill` count can trail OpenDota by one when a
  building is finished by a siege creep / neutral (no player attribution) — the
  building-status bitmasks, which depend only on *which* buildings fell, remain
  exact.

## [0.3.0] - 2026-06-20

A structural + correctness release. The package was reorganized into focused
subpackages (each with its own README), the combat-stat reconstruction was
realigned to OpenDota's source-based attribution, and a multi-pass adversarial
bug hunt fixed a series of correctness issues across the analysis, extractor, and
combat-log layers. The supported top-level API (`gem.parse`, `gem.ParsedMatch`,
`gem.find_player`, …) is unchanged.

### Added
- `CombatLogEntry.damage_source_name` — the unit credited as the *source* of a
  damage/heal (proto `damage_source_name`; S1 `sourcename`). For spell/projectile
  damage this is the casting hero even when `attacker_name` is the projectile.
- `CombatLogEntry.will_reincarnate` — marks a DEATH that is a reincarnation/aegis
  *trigger* (the hero returns), not a final death (S2 proto field 78).
- `CombatLogType` — a `(str, Enum)` for combat-log entry types, backward
  compatible with the historical string labels (`log_type == "DAMAGE"`).
- Per-package `README.md` files for `binary/`, `schema/`, `state/`, `combat/`,
  `extractors/`, `analysis/`, `reports/`, and `replays/` documenting each
  subsystem's mental model, mechanics, and pitfalls.

### Changed
- **Package reorganization.** Internal modules are grouped into subpackages —
  `binary/`, `schema/`, `state/`, `combat/`, `extractors/`, `analysis/`,
  `catalog/`, `results/`, `reports/`, `replays/`. The supported public API
  (everything in `gem.__all__`) is unchanged; `gem.api`, `gem.parser`,
  `gem.constants`, `gem.reports`, `gem.catalog`, and `gem.extractors` still
  import as before.
- **Source-based combat attribution.** Per-player combat scalars and per-target
  dicts now attribute damage/healing to the damage **source**
  (`damage_source_name`), matching OpenDota (`CreateParsedDataBlob`,
  `unit = e.sourcename`):
  - `ParsedPlayer.damage` / `damage_taken` / `healing` mirror OpenDota's
    source-attributed per-target dicts; target keys are illusion-prefixed
    (`illusion_npc_dota_hero_*`); spurious ability/modifier-name keys are excluded.
  - `tower_damage` is now essentially exact offline (~97.9–100% vs OpenDota,
    up from ~87%).
  - `hero_damage` attribution improved (summon/projectile damage credited to the
    owning hero; redundant `others`-type heuristic dropped).
- Unmapped combat-log proto types now resolve to `CombatLogType.UNKNOWN` instead
  of silently falling back to `DAMAGE` (which previously let `CRITICAL_DAMAGE`
  and `MODIFIER_STACK_EVENT` inflate damage aggregates).
- Map-geometry constants are now sourced from `map_constants.json` (single source
  of truth) rather than duplicated in `analysis/_shared.py`.

### Fixed
- **Day/night cycle** — corrected to a 10-minute cycle with night beginning at
  5:00 (was a wrong 15-minute / late-night assumption), fixing vision-window math.
- **Ward lifespans** — observer 360 s (10800 ticks) and sentry 420 s (12600
  ticks); previous values were off by ~15–35×.
- **Teamfight attribution** — gold credited to the recipient (not the killed
  unit), XP deltas read from monotonic `m_iTotalEarnedXP` (not `m_iCurrentXP`,
  which resets on level-up), spatial guards added to DEATH/BUYBACK/GOLD, and the
  centroid divisor counts only positioned deaths.
- **Roshan conversion windows** — clamped to the next Roshan boundary so
  towers/fights/buybacks are no longer double-counted across back-to-back Roshans.
- **Reincarnation deaths** — WK/Aegis trigger deaths are excluded from the death
  curve and teamfight death counts (the headline K/D/A was already correct).
- **Coach-index remap** — scoreboard K/D/A and team-slot reads now use OpenDota's
  `validIndices` mapping, fixing attribution in coached/HLTV replays.
- **S1 combat log** — PURCHASE events resolve item `value_name`, and
  attacker/target hero flags default to `True` when a legacy descriptor omits
  them (matching Clarity).
- **Fallback advantage curve** — buckets each player's samples by their actual
  game minute (no longer truncated to the shortest player's array or shifted by a
  leading gap).
- **Entity invariants** — a missing baseline at CREATE and a LEAVE for an
  already-inactive entity now raise instead of being silently swallowed
  (robustness; never fires on well-formed replays).
- Narrowed broad `except Exception` blocks across fetch/parser/report paths to
  specific exception types.

### Removed
- Root-level compatibility shims from earlier releases (`gem.reader`,
  `gem.models`, `gem.combatlog`, `gem.entities`, `gem.map_context`,
  `gem.replay_fetch`, …) have been removed. Use the supported top-level `gem.*`
  API or the grouped subpackages (`gem.binary.reader`, `gem.results.models`,
  `gem.combat.log`, `gem.state.entities`, …). The public `gem.__all__` surface is
  unaffected.

## [0.2.8] - 2026-05-24

### Added
- OpenDota fixture refresh tooling via `scripts/fetch_opendota_fixture.py`, plus DreamLeague Season 29 fixture metadata for patch 7.41 validation.
- Neutral item found event parsing, including model/dataframe outputs and constants-audit coverage for newly observed item IDs.
- Neutral camp annotation audit tooling via `scripts/audit_camp_annotations.py`, which groups neutral deaths by camp zones and reports replay-derived evidence.
- A regenerated 7.40 map fixture with 7.41 camp annotations, larger camp icons, type-colored rings, and a legend for camp tiers.
- Pull request template checks for release hygiene and parser safety.

### Changed
- Updated bundled constants from current OpenDota/dotaconstants references for 7.41-era items and abilities.
- Refreshed camp-zone annotations for confirmed 7.41 camp type swaps.
- Hero and item icon fetch scripts now support cache checks so unchanged icon assets are not rewritten unnecessarily.
- Source 2 combat log parsing now preserves neutral camp stack metadata and event locations when available.

### Fixed
- Nearby-gold attribution in the camp audit now ignores unscoped `GOLD` events whose attacker and target names are both absent, preventing inflated camp summaries.

## [0.2.7] - 2026-03-24

### Added
- Objective-aware farming context helpers for experimental farming-pattern analysis. These bucket tower state, Roshan/Aegis timing, ward counts, net-worth/XP advantage, and enemy presence into replay-time context that can be joined to camp visits.
- `ParsedPlayer.total_earned_gold_t` — cumulative earned gold at regular sample cadence, exposed alongside the existing per-minute `total_earned_gold_t_min`.
- Roshan conversion analysis (`gem.build_rosh_conversions`) plus a dedicated `Roshan Conversion` tab in the HTML report.

### Changed
- `ParsedPlayer.gold_t` / `gold_t_min` now represent current unspent gold only (`m_iGold`). They no longer fall back to cumulative earned-gold fields.
- DataFrame export now includes both current unspent gold and cumulative earned gold at regular sample cadence.
- OpenDota validator now supports random replay sampling/fetching and treats minute-snapshot fields (`[min]`) as informational only instead of pass/fail parity checks against final Steam scalars, since the last minute boundary can legitimately precede game end by up to 59 seconds.

### Fixed
- Player time-series sampling now stops immediately after the forced game-end snapshot. This removes postgame drift from sampled player stats, including inflated late `net_worth_t` values after `DOTA_COMBATLOG_GAME_STATE == 6`.
- OpenDota scalar validation for `net_worth` now reflects the small residual divergence between replay-exposed net-worth fields and Steam's final server scalar.
- Experimental farming-context labels and thresholds were refined to be easier to read in reports, and the old border/river special case was removed as a standalone category.
- Player movement sampling now resolves each player through the canonical selected/assigned hero handle, preventing illusion/duplicate-hero entities from polluting position trails.

## [0.2.6] - 2026-03-21

### Added
- `ParsedMatch.radiant_team_id`, `radiant_team_name`, `radiant_team_tag` — team identity for the Radiant side, extracted from `CDOTATeam` entities (field `m_unTournamentTeamID`, `m_szTeamname`, `m_szTag`). Defaults to `0`/`""` for pub games.
- `ParsedMatch.dire_team_id`, `dire_team_name`, `dire_team_tag` — same for the Dire side.
- `ParsedPlayer.steam_id` — 64-bit Steam ID from `CDOTA_PlayerResource.m_vecPlayerData.{slot}.m_iPlayerSteamID`. Defaults to `0`.
- `ParsedPlayer.account_id` — 32-bit Steam account ID (the ID in OpenDota/Dotabuff URLs), derived as `steam_id - 76561197960265728`. Defaults to `0`.
- Scoreboard in HTML match report now displays each player's account ID below their hero name.

## [0.2.5] - 2026-03-20

### Added
- `gem.fetch_replay(match_id, out_dir)` — download and decompress a replay from OpenDota in one call. Importable from notebooks and scripts without any extra dependencies.
- `gem.fetch_replay_url(match_id)` and `gem.download_and_decompress(match_id, url, out_dir)` — lower-level replay fetch helpers, now part of the public API via `src/gem/replay_fetch.py`.
- `gem.resolve_pick_team(event, players)` — resolves the team (Radiant/Dire) for a draft pick/ban event. Uses the post-game player roster as the authoritative source rather than `m_pGameRules.m_iActiveTeam`, which is unreliable for picks in HLTV and coach-slot replays.
- `gem.net_worth_at(player, tick)` — nearest-sample net worth lookup for a player at any tick.
- `gem.ward_vision_impact(ward, match)` — heuristic count of distinct enemy heroes spotted by an observer ward during its lifetime.
- `gem.is_active_teamfight_participant(player_stats)` — returns `True` if a player actively participated in a teamfight (deaths, damage dealt/taken, or healing).
- `gem.format_npc_name(name)` — strips `npc_dota_`, `goodguys_`, `badguys_` prefixes for human-readable display.
- Integration test `tests/test_draft_integration.py` — downloads 5 captains-mode pro replays, parses them, and verifies draft picks/bans against the OpenDota API. Run with `pytest -m integration`.

### Fixed
- `DraftExtractor._resolve_name()` now always tries `hero_id // 2` before falling back to a direct lookup. Modern replays store `api_id * 2` in `m_BannedHeroes`/`m_SelectedHeroes` entity fields; the previous guard (`if hero_id not in _HERO_ID_TO_NPC`) was always `False`, making halving unreachable and causing bans to resolve to wrong heroes (e.g. hero_id=158 → Bloodseeker instead of Shadow Demon).

## [0.2.4] - 2026-03-17

### Added
- `gem.teamfight_at_tick(match, tick)` — O(log N) binary-search lookup returning the `Teamfight` whose window contains a given tick, or `None`. Lets agents locate fight context from any combat log event tick.
- `gem.heroes_near(match, tick, x, y, radius)` — spatial query returning all `ParsedPlayer` objects within `radius` world units of a map coordinate at a given tick, sorted by distance. Uses `position_at_tick` internally.
- `gem.ability_level_at_tick(player, ability, tick)` — returns the level (1–4) of an ability at any tick using per-minute snapshot data. Returns 0 if the ability was not yet learned.
- `Teamfight.radiant_kills`, `Teamfight.dire_kills`, `Teamfight.winner` — fight outcome fields. `winner` is `"radiant"`, `"dire"`, `"draw"`, or `"unknown"`. Populated automatically from `slot_to_team` in `match_builder`.
- `group_ability_hits` now used in the HTML match report fight combat log — AoE spells (Ravage, Black Hole, RP, etc.) are collapsed into a single grouped cast row showing all targets and total damage, instead of one row per target.
- Sample report gallery page added to docs (`docs/reports/`) with a live TI14 Grand Finals G1 (XG vs Falcons) report hosted on GitHub Pages.

### Fixed
- HTML match report file size reduced from ~459 MB to ~58 MB. The 9 MB map image was being base64-encoded 22 times (once per teamfight minimap SVG + ward canvas + laning minimap). It is now emitted once as `window._GEM_MAP_SRC` and patched into SVG elements on `DOMContentLoaded`. Repeated hero icon PNGs are similarly hoisted into JS globals.
- Plotly Movement tab frame count reduced by subsampling position log to one frame per 150 ticks (~5 seconds). Previously one frame per raw tick sample caused ~50k Plotly traces and ~180 MB of embedded figure JSON.
- Plotly Movement tab map image resized to 1024px before embedding (down from 8878×8356 source).
- Ward map heatmap overlay was rendered upside-down — grid row 0 (world `YMIN`, south) was drawn at the top of the canvas. Fixed by flipping the row index when reading the heatmap grid.


## [0.2.3] - 2026-03-17

### Added
- Per-minute combat running totals on `PlayerStateSnapshot` and `PlayerTimeSeries`: `total_hero_damage`, `total_hero_healing`, `total_deaths`, `total_stuns` — accumulated from the combat log as monotonically increasing counters and exposed as `*_t_min` lists on `ParsedPlayer`. Ready for ML feature extraction (diff any window for per-minute rates).
- Combat time-series charts added to the match report HTML (Combat tab) — 2×2 grid showing per-minute hero damage, healing, deaths, and stun duration per player.
- `gem.find_player(match, hero)` — look up a player by hero name without iterating `match.players`. Accepts display names (`"Axe"`, `"Anti-Mage"`), NPC names (`"npc_dota_hero_axe"`), or bare suffixes.
- `gem.constants.hero_npc_name(name)` — reverse lookup from display name to `npc_dota_hero_*` NPC name. Normalises hyphens, underscores, and casing. All 127 heroes in the bundled data are resolvable.
- `ParsedMatch.duration_seconds` and `ParsedMatch.duration_minutes` — convenience properties derived from `game_start_tick` and `game_end_tick`.
- `examples/quickstart.py` — executable version of the quickstart guide, verified against a real replay.

### Fixed
- `docs/guides/01_quickstart.md`, `docs/guides/04_match_data.md`, and `README.md` had numerous references to nonexistent fields (`player.net_worth`, `player.last_hits`, `player.hero_damage`, `player.gold_per_min`, `player.item_builds`, `match.radiant_score`, `ward.placed_by`, etc.) — all corrected to the real API.

## [0.2.2] - 2026-03-16

### Added
- Batch processing API — `gem.parse_many()`, `gem.parse_many_to_dataframe()`, `gem.parse_many_to_parquet()` for parallel multi-replay parsing using `ProcessPoolExecutor`.
- CLI `batch` subcommand — `python -m gem batch replays/ --format parquet --output ./out`; legacy bare-path invocation (`python -m gem match.dem`) preserved.
- Docs home page redesigned — hero section with feature cards; Material theme navigation improvements (breadcrumbs, TOC follow, tooltips, social footer links).
- CLI reference guide and batch API reference page added to docs.
- Annotated JSON output guide — real TI14 G1 (XG vs Falcons) replay output explained field by field.
- `examples/ti14_sample.json` — real JSON output from TI14 Grand Finals G1 used as docs reference.

## [0.2.1] - 2026-03-16

### Added
- JSON export API — `gem.to_json()`, `gem.to_dict()`, `gem.parse_to_json()`.
- Parquet export API — `gem.to_parquet()`, `gem.parse_to_parquet()` (requires `pyarrow` or `fastparquet`).
- Rich CLI overhaul — live progress bar (`--progress`), timing summary table (`--timings`), pixel-art banner in a `HEAVY` box, Radiant/Dire colour-coded summary table.
- Docs architecture page redesigned — single pipeline diagram, layer badge rows, output model table; custom stylesheet added.
- Diamond icon added to MkDocs nav bar and favicon.
- Laning guide and Lane Classifier reference added to docs nav (were previously orphaned pages).
- Export formats (JSON, Parquet) documented across home page, quickstart guide, and API reference index.

### Fixed
- `mypy` error in `__main__.py` — `_task_ids` typed as `dict[str, TaskID]` (was `dict[str, object]`), fixing `Progress.update()` argument type error.
- `mypy` error in `dataframes.py` — tormentor loop variable renamed from `t` to `tm` to avoid type collision with the towers loop.

## [0.2.0] - 2026-03-15

### Added
- Buyback table in HTML report now shows gold spent per buyback using the exact formula `floor(200 + net_worth / 13)`.
- Extended test coverage for teamfight internals (`_update_centroid`, `_nearest_pos`, `_nearest_xp`, `_near_fight`, HEAL attribution, self-heal exclusion, gold/XP delta, item use).
- Extended test coverage for `_dedup_purchase_log` edge cases.
- Known limitations documented in README: healing lotus pickups (not in `.dem` combat log), reliable vs unreliable gold distinction.
- Releases section in README with per-version high-level summaries.

### Changed
- `CHANGELOG.md` and all repo URLs corrected from `whanyu1212/gem` to `whanyu1212/gem-dota`.
- README screenshots updated and resized to uniform dimensions.

### Removed
- `ParsedMatch.lotus_pickups` — healing lotus pickups are not recorded in the `.dem` combat log under any event type across all tested patches. This field always returned an empty list and has been removed from the public API.

## [0.1.1] - 2026-03-14

### Added
- Laning extraction and decomposition via `gem.extractors.lane`.
- Lane-related outputs in parsed match models and dataframe export.
- Damage-type breakdown in combat aggregation outputs.
- Extended ability metadata and parsing support for Aghanim's Scepter/Shard interactions.

### Changed
- Teamfight detection uses temporal windowing only (spatial split behavior removed).

## [0.1.0] - 2026-03-14

### Added
- Initial public release of `gem-dota`.
- Core Source 2 replay parser pipeline (stream/reader/sendtables/field decoding/entities/string tables/parser).
- Game events and combat log normalization (Source 1 + Source 2 paths).
- Extractors for players, objectives, wards, courier, draft, and teamfights.
- Match assembly and dataframe export APIs.
- CLI and example scripts, including HTML match report.
- Validation, fuzzing, and parser robustness foundations.

[Unreleased]: https://github.com/whanyu1212/gem-dota/compare/v0.18.2...HEAD
[0.18.2]: https://github.com/whanyu1212/gem-dota/compare/v0.18.1...v0.18.2
[0.18.1]: https://github.com/whanyu1212/gem-dota/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/whanyu1212/gem-dota/compare/v0.17.1...v0.18.0
[0.17.1]: https://github.com/whanyu1212/gem-dota/compare/v0.17.0...v0.17.1
[0.17.0]: https://github.com/whanyu1212/gem-dota/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/whanyu1212/gem-dota/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/whanyu1212/gem-dota/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/whanyu1212/gem-dota/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/whanyu1212/gem-dota/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/whanyu1212/gem-dota/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/whanyu1212/gem-dota/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/whanyu1212/gem-dota/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/whanyu1212/gem-dota/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/whanyu1212/gem-dota/compare/v0.7.1...v0.8.0
[0.7.1]: https://github.com/whanyu1212/gem-dota/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/whanyu1212/gem-dota/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/whanyu1212/gem-dota/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/whanyu1212/gem-dota/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/whanyu1212/gem-dota/compare/v0.4.3...v0.5.0
[0.4.3]: https://github.com/whanyu1212/gem-dota/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/whanyu1212/gem-dota/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/whanyu1212/gem-dota/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/whanyu1212/gem-dota/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/whanyu1212/gem-dota/compare/v0.2.8...v0.3.0
[0.2.8]: https://github.com/whanyu1212/gem-dota/compare/v0.2.7...v0.2.8
[0.2.7]: https://github.com/whanyu1212/gem-dota/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/whanyu1212/gem-dota/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/whanyu1212/gem-dota/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/whanyu1212/gem-dota/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/whanyu1212/gem-dota/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/whanyu1212/gem-dota/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/whanyu1212/gem-dota/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/whanyu1212/gem-dota/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/whanyu1212/gem-dota/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/whanyu1212/gem-dota/releases/tag/v0.1.0
