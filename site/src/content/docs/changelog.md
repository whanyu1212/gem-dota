---
pageClass: changelog-minimal
---

# Changelog

This page is a curated narrative summary of the parser, validation, and site changes that materially affect how `gem` behaves today.

It is intentionally short-range. The full per-release SemVer history lives in the canonical [CHANGELOG.md](https://github.com/whanyu1212/gem-dota/blob/main/CHANGELOG.md).

## December 2026 — Fight lookup, match duration and ward vision (v0.19.1)

When two fights overlap and the later one ends first, `gem.fight_at_tick()`
now finds the fight still in progress. The CLI summary and `repr(match)`
show the reported match duration or `?` if it is unknown. An enemy first
seen in range on an observer ward's kill or expiry tick no longer counts
toward `gem.ward_vision_impact()`.

Two new Hero Lab recipes let you [compare heroes with their units](cookbook/unit-contributions.md)
and [replay pushes while the hero is away](cookbook/unit-pushes.md).

## December 2026 — Historical state and team perspective (v0.19.0)

[Did they see the gank coming?](cookbook/gank-warning.md) checks what the
victim's team could see **one tick before the first hit**. Pass
`perspective="radiant"` or `perspective="dire"` to `match.at()` to separate
current sightings from last-seen positions. The [team view](reference/models.md#team-perspective)
also supports visible entities, combat counts, item-use history and optional
enemy HP and mana observations.

From the spectator view, inspect [fight readiness](cookbook/fight-readiness.md),
[spell cooldowns](cookbook/fight-cooldowns.md), [BKB availability](cookbook/bkb-deaths.md)
or [courier cargo](cookbook/courier-deaths.md). Use PyArrow to
[export state histories](reference/api.md#exporting-historical-state)
for analysis across many ticks. Tracking estimates remain separately opt-in.

**Upgrading from 0.18.2** — Ordinary parsing still leaves indexing off.
`state=True` now adds buildings and units. Keep the previous layer selection
with the configuration below. The richer hero and courier histories can
still increase memory use.

```python
import gem

layers = gem.StateConfig.from_layers("heroes", "wards", "runes", "couriers")
match = gem.parse("match.dem", state=layers)
```

Partial replays now preserve 64-bit match IDs from GameRules. Recheck joins
that used those IDs. Historical ward queries also leave the placer unknown
until the replay supplies it. Match JSON stays at schema version 4.

## December 2026 — Patch 7.42a hero support (Bex), updated protos, and `match.at()` foundation (v0.18.2)

A non-breaking additive release (#402, #416–#417) adding Patch 7.42a hero
support, refreshed Dota 2 protobufs, and the opt-in foundation for
point-in-time world-state reconstruction:

- **Patch 7.42a hero & ability constants** (#417): adds **Bex**
  (`npc_dota_hero_bex`, hero ID `150`, 128 heroes total) and Bex's abilities
  and 7.42a talent updates to the bundled catalogs so hero lookups,
  `ParsedPlayer.hero_id`, draft extraction, and `match.at().hero("Bex")` work
  out of the box.
- **Opt-in `StateIndex` & `match.at()` foundation** (#416): passing
  `state=True` or `StateConfig(...)` to `gem.parse()` builds a compact
  Rust-owned index supporting strictly causal (`<= tick`) queries via
  `ParsedMatch.at("24:35")` / `ParsedMatch.at(seconds)` / `ParsedMatch.at(tick=...)`
  across `heroes`, `wards`, `runes`, and `couriers`, plus signed `MM:SS`
  parsing via `gem.parse_timestamp()` and `GameClock.tick_at_timestamp()`.
  Default `gem.parse()` (`state=False`) keeps zero extra overhead.
- **Dota 2 protobufs refresh** (#402): updates generated Python/Rust protobuf
  bindings and proto field reference docs to `SteamTracking/Protobufs`
  `3fd287819317` (Bex MVP accolades and Dark Carnival rewards).

## December 2026 — Draft fixes, All Pick drafts, and docs & recipe polish (v0.18.1)

A targeted correctness and documentation release (#407–#413) covering draft
extraction, a public lane-lookup helper, new cookbook recipes, and a full
editorial polish pass across the docs site:

- **Captains Mode team attribution & All Pick draft support** (#410): fixes
  `DraftEvent.team` in Captains Mode / Captains Draft across both Rust
  (`DraftCollector`) and Python (`DraftExtractor`) by deriving team from
  team-partitioned `CDOTAGamerulesProxy` slots rather than `m_iActiveTeam`,
  adds All Pick / Ranked All Draft support (global bans with `team=0` and
  revealed picks from `CDOTA_PlayerResource`), and returns `0` from
  `resolve_pick_team()` for unattributed global bans.
- **Public `lane_for_world()` helper** (#408): exposes
  `gem.extractors.lane.lane_for_world(x, y)` so callers can map world
  coordinates directly to OpenDota lane IDs without importing private
  `gem.extractors._cells`.
- **New cookbook recipes & docs site polish** (#407–#409, #411–#413): adds
  [Buybacks and Diebacks](./cookbook/buybacks.md),
  [Draft Order & Lane Conversion](./cookbook/draft.md), and
  [Power-Spike Items & Neutrals](./cookbook/power-spikes.md); updates map
  annotations to patch 7.42; and standardizes the Editorial hub layouts and
  stale API/proto references across Home, Guide, Recipes, Reference, Internals,
  and Experimental.

See [Draft Reference](./reference/extractors/draft.md), [Recipes](./cookbook/questions.md),
and [Lanes Reference](./reference/extractors/lane.md).

## December 2026 — Selective export, faster JSON, and API cleanup (v0.18.0)

Three focused export and serialization passes (#403–#405) trim DataFrame,
Parquet, and JSON overhead and retire deprecated or redundant APIs:

- **Selective DataFrame & Parquet export** (#404): pass `tables=` to
  `build_dataframes()`, `parse_to_dataframe()`, `to_parquet()`,
  `parse_to_parquet()`, or `parse_many_to_parquet()` (or `--tables` on the CLI)
  to skip unselected raw streams (`combat_log`, `entity_visibility`) and
  analysis builders before extraction, cutting Parquet export time by ~60–87%.
- **Faster, smaller write-only JSON** (#403, #405): direct dict builders and
  cached field specs speed up `to_dict()` (~10×) and `to_json()` (~4.8×);
  `include_combat_log=False` and `include_entity_visibility=False` (CLI
  `--no-combat-log` / `--no-entity-visibility`) cut JSON payloads by ~90–95%;
  internal `ParsedPlayer._ability_snapshots` is no longer serialized; and
  `python -m gem parse --format json` now defaults to compact JSON (`--indent N`
  to pretty-print).
- **Removed APIs** (#403, #405): `gem.parse_many_to_dataframe()` (deprecated
  since v0.10.0) and `gem.load_json()` / `gem.from_dict()` have been removed.
  Use `gem.parse_many_to_parquet()` + `gem.read_parquet_table()` for batch
  tabular output and `gem.parse()` directly on `.dem` files for `ParsedMatch`
  objects.

See [JSON Output](./guides/10_json_output.md), [CLI Reference](./guides/09_cli.md),
and [DataFrames Reference](./reference/dataframes.md).

## December 2026 — Core decode & FieldState optimizations (v0.17.1)

Four `gem-core` Rust engine optimization passes (#396–#399) tighten the inner
bit-reader, field-path, wire-slicing, `FieldState`, and collector hot paths
with `#![forbid(unsafe_code)]` and exact byte-identical output parity:

- **Entity-collector hot paths** (#396): serializer-indexed dispatch tables,
  64-bit `FieldPath` update signature prefilters, deduplicated canonical-hero
  state, direct `EntityNames` table caching, and lazy post-horn team
  materialization.
- **Core decode hot loop** (#397): single-load 57–64-bit `BitReader` refill,
  10-bit `FieldPath` Huffman prefix table, compact 8-byte `HotField` schema
  tables with inline `HotCodec` decoding, and reusable `InnerMessageBuffer`
  slab unpacking.
- **Register-local field-path loop and zero-copy wire slicing** (#398): lazy
  `BitReader` refills, 16 inlined real-world `FieldPath` opcodes, zero-copy
  `CDemoPacket`/`CDemoFullPacket`/`CsvcMsgPacketEntities`/`CnetMsgTick` wire
  slicers with `prost` fallback, and batched `AnglePitchYaw` decoding.
- **`FieldState` layout and update signatures** (#399): depth-1–3 specialized
  `FieldState::set`/`set_hot` with compact 16-byte `HotValue` writes, O(1)
  `updated_paths` swaps without baseline copies, and single-register `path_sig`
  prefiltering.

Across the 63-match (`5.86 GiB`) GCE `c3-standard-8` corpus, `gem-core-minimal`
improved **1.47×** (`78.39 s → 53.46 s`, `112.2 MiB/s` — ahead of `manta` at
`59.12 s`), `gem-core-full` improved **1.77×** (`118.14 s → 66.82 s`,
`89.7 MiB/s`), single-worker `gem.parse()` improved **1.64×**
(`139.53 s → 85.22 s`, `70.4 MiB/s`, `1.33 s` median — ahead of warm
`odota/parser` single-worker CLI/HTTP), 8-worker `gem.parse_many()` reached
`183.2 MiB/s` (`32.73 s`, **1.35×**), and 8-worker
`gem.parse_many_to_parquet()` reached **234.3 MiB/s** (`147.7 matches/min`,
`25.59 s` total, **1.52×**).

See [Parser Performance](./deep-dives/parser-performance.md).

## December 2026 — Rust post-parse, columnar Parquet, and assists log (v0.17.0)

Four optimization passes cut both parse and export overhead across the full
stack while keeping identical `ParsedMatch`, DataFrame, Parquet, and JSON
output:

- **Faster native collector dispatch** (`gem-core`) with precomputed serializer
  masks, cached `FieldPath` lookups, stack visibility bitsets, and guarded
  `m_vecDataTeam` updates.
- **Rust post-parse pipeline (`gem-core::post_parse`) and direct PyO3 record
  materialization**: moves combat aggregation, kill/assist pairing, smoke/vision
  modifiers, player series, advantage curves, buybacks, gold ledgers, ward maps,
  objectives, and fight detection into Rust under `py.detach()`.
- **Subprocess worker pools for `parse_many_to_parquet()`**: runs parse and
  Parquet export in dedicated worker processes when `workers > 1` so batches
  scale across cores without GIL contention.
- **Columnar DataFrame builders and streaming PyArrow Parquet export**: replaces
  per-row `asdict()`/`deepcopy()` materialization with single-pass columnar
  extractors and table-by-table `pyarrow.parquet.write_table()`.

Across a 63-match (`5.86 GiB`) corpus on GCE `c3-standard-8`, single-worker
`gem.parse()` improved **2.13×** (`297.66 s → 139.53 s`, `43.0 MiB/s`, peak
RSS `-53.9%`), 8-worker `gem.parse_many()` reached `135.5 MiB/s` (`44.27 s`,
`2.44×`), and 4-worker `gem.parse_many_to_parquet()` improved **5.09×**
(`228.80 s → 44.95 s`, `133.4 MiB/s`), reaching **154.4 MiB/s**
(`97.3 matches/min`, `38.83 s` total) with 8 Parquet workers.

On the schema side, `0.17.0` adds `ParsedPlayer.assists_log` (`AssistLogEntry`,
`player_assists_log` DataFrame table), per-minute `tower_damage_t_min` and
`camps_stacked_t_min` series plus counter-backed `total_hero_damage_t_min`, and
non-finite float guards at entity and combat-log ingestion.

See [Parser Performance](./deep-dives/parser-performance.md) and
[Full Match Data](./guides/04_match_data.md).

## December 2026 — Bundled Rust engine (v0.16.0)

`gem.parse()`, `parse_to_*()`, `parse_many()`, and the CLI now ingest replays
through a bundled Rust engine (`gem-core` + PyO3 `gem-py`) instead of the
pure-Python decode loop. End-to-end wall time dropped by **16.6×–20.4×**
(3.5–3.8 s on typical 38-minute replays, down from 62–77 s) and peak RSS fell
**11–17%** below Python while keeping byte-identical `ParsedMatch`, DataFrame,
Parquet, and JSON output.

`parse_many()` and `parse_many_to_parquet()` now release the GIL across worker
threads and work from stdin or notebooks without a `__main__` guard. Prebuilt
`cp310-abi3` wheels ship for Linux (x86-64/ARM64), macOS (Intel/ARM64), and
Windows (x86-64); the low-level Python `ReplayParser` stays available for custom
callbacks.

See the [cutover benchmark](./deep-dives/parser-performance.md#rust-cutover) and
[Rust kernel notes](./deep-dives/rust-kernel-plan.md).

## November 2026 — Patch 7.42 and 57-match hardening (v0.15.0)

Constants, neutral camps, fountain anchors, Tormentor drops (`TormentorKill.drops`),
and `summon_kill_gold` / `midas_gold` ledger fields were updated for Dota 2 patch
7.42 while keeping 7.41 compatibility, and checked against a 57-match / 127-hero
tournament and ranked-pub corpus.

See [Full Match Data](./guides/04_match_data.md) and
[Map Regions and Camps](./experimental/map-annotations.md).

## September 2026 — In-game clock and match end

Replay ticks keep running while a match is paused, and many replays keep
recording for minutes after the Ancient falls. `ParsedMatch.game_clock` now
records observed pauses and converts ticks to the in-game clock exactly as
OpenDota reports it, and `ParsedMatch.post_game_tick` marks when the match ended.
OpenDota-compatible objective, ward-expiry, lane-window, and teamfight-XP times
are pause-aware; reports show the in-game clock and the real match duration; and
Roshan, smoke, and ward-impact windows end with the match. This let
`game_closing` fire on real replays for the first time, so the Roshan
calibration corpus and tag frequencies were re-audited.

See [Match data](./guides/04_match_data.md) and the Roshan
[calibration record](./experimental/rosh-conversion-calibration.md).

## September 2026 — Farming route evidence

Farming Patterns now reconstructs camp-local routes with explicit zone,
sample-gap, movement-discontinuity, and micro-exit rules. Public route, segment,
and point records preserve neutral interaction, fresh cumulative XP/gold deltas,
sampled coverage, strength, and missing-evidence reasons; four flat DataFrames
expose the same route facts. Dense player records retain total-earned XP
separately from level-local XP, and report downsampling preserves route
discontinuities. A comparative context layer adds explicit camp topology,
bounded local presence, modeled observer coverage, lane towers, objective and
territory provenance, composable tags, and a fourth normalized tag table. The
report exposes why each tag appeared; the older safety/pressure scorer remains
available only as a compatibility API and collapsed formula reference.

See [Farming Patterns](./experimental/farming-patterns.md) and the
[calibration record](./experimental/farming-patterns-calibration.md).

## September 2026 — Roshan evidence calibration

Roshan conversion now records protocol/fallback team provenance, explicit Aegis
fate sources, and engagement-aware fight associations. Unknown structures and
Tormentors remain visible and uncredited. The report cross-links Roshan windows
with fight positioning and no longer renders the deprecated aggregate score or
exclusive label. Flat DataFrame exports and a reproducible real-replay corpus
support downstream analysis; the tag ruleset remains explicitly provisional.

See [Roshan Conversion](./experimental/rosh-conversion.md) and the
[calibration record](./experimental/rosh-conversion-calibration.md).

## June 2026 — v0.4.x

The 0.4 line is an **OpenDota match-API parity** effort plus report asset-cache
tooling. The supported top-level API (`gem.parse`, `gem.ParsedMatch`, `gem.find_player`, …)
is unchanged — everything here is additive.

::: tip OpenDota match-API parity

`gem.parse()` now reproduces most of OpenDota's per-match and per-player schema directly from the `.dem` stream, so a parsed match lines up field-for-field with the OpenDota match API:

- `ParsedPlayer.final_items` — end-of-game inventory by slot (exact vs OpenDota `item_0`–`item_5` on the validation fixtures)
- `ParsedPlayer.killed` + derived kill scalars (`ancient_kills`, `neutral_kills`, `lane_kills`, `courier_kills`, `observer_kills`, `sentry_kills`, `roshan_kills`)
- per-inflictor / per-target combat dicts (`damage_inflictor`, `damage_targets`, `ability_targets`, `hero_hits`, `max_hero_hit`) with OpenDota's enemy-hero, non-illusion gating
- derived scalars `hero_id`, `level`, `gold_spent`, `firstblood_claimed`, `teamfight_participation`, and match-level `radiant_score` / `dire_score` / `first_blood_time`
- `ParsedMatch.objectives` — one chronological OpenDota-shaped timeline merging building kills and `CHAT_MESSAGE_*` events; killers resolve source-first
- `tower_status_*` / `barracks_status_*` building-status bitmasks, reconstructed offline and verified **exact** vs OpenDota
- `ParsedMatch.opendota_teamfights` — a death-window, 3-death-minimum projection alongside gem's native spatial `teamfights`

A runnable `examples/opendota_parity.py` cross-checks the output against the real OpenDota match API when a sibling `<match_id>.opendota.json` is present.

:::

::: info Purchase parity (0.4.1)

Per-player `purchase`, `purchase_time`, and `first_purchase_time` now match the OpenDota match API exactly (verified 10/10 players on a validation fixture). `purchase_time` sums every buy of an item, starting-inventory synthesis reads only the main inventory + backpack (not the stash), and `purchase_log` excludes recipes — matching OpenDota's `handlePurchase`. The only residual is a ±1s difference on pre-horn (negative) starting-buy timestamps; counts and positive-time buys are exact.

:::

::: info Partial-parse visibility (0.4.1)

`ReplayParser.parse()` now records a swallowed stream-end exception on the parser as `parse_error` and `truncated_at_tick` (both `None` on a clean parse), and logs it at `WARNING`. Truncated or partial replays legitimately raise on the final corrupt block, but at `DEBUG` that was invisible — consumers can now detect a partial parse programmatically instead of trusting silently-incomplete output.

:::

::: tip Report asset cache

HTML reports can inline hero icons, item icons, and map images from a local user cache instead of bundling them in the wheel. Manage the cache from the CLI:

- `python -m gem reports assets path` — show the cache directories
- `python -m gem reports assets status [--strict]` — report which assets are present or missing
- `python -m gem reports assets download [--icons|--hero-icons|--item-icons] [--force]` — fetch icons (skips unchanged files, falls back across current and legacy Dota CDN paths)
- `python -m gem reports assets add-map <path>` — copy a local map image into the cache

All subcommands accept `--asset-dir`, and the cache root can be set via `GEM_REPORT_ASSET_DIR`. The same surface is importable as `gem.reports.ReportAssets`.

:::

## June 2026 — v0.3.0

A structural + correctness release. The supported top-level API (`gem.parse`, `gem.ParsedMatch`, `gem.find_player`, …) is unchanged.

::: warning Breaking: root-level compatibility shims removed

The root-level import shims from earlier releases have been removed:
`gem.reader`, `gem.models`, `gem.combatlog`, `gem.entities`, `gem.map_context`, `gem.replay_fetch`, and similar.

Use the supported top-level `gem.*` API or the grouped subpackages instead — `gem.binary.reader`, `gem.results.models`, `gem.combat.log`, `gem.state.entities`, … The public `gem.__all__` surface is unaffected, so `gem.parse`, `gem.ParsedMatch`, `gem.find_player`, etc. still work exactly as before.

:::

::: info Package reorganization

Internal modules are grouped into focused subpackages — `binary/`, `schema/`, `state/`, `combat/`, `extractors/`, `analysis/`, `catalog/`, `results/`, `reports/`, `replays/` — each with its own README. The supported public API is unchanged; `gem.api`, `gem.parser`, `gem.constants`, `gem.reports`, `gem.catalog`, and `gem.extractors` still import as before.

:::

::: tip Source-based combat attribution

Per-player combat scalars and per-target dicts now attribute damage/healing to the damage **source** (`damage_source_name`), matching OpenDota:

- `ParsedPlayer.damage` / `damage_taken` / `healing` mirror OpenDota's source-attributed per-target dicts (illusion-prefixed keys; spurious ability/modifier-name keys excluded)
- `tower_damage` is now essentially exact offline (~97.9–100% vs OpenDota, up from ~87%)
- `hero_damage` improved — summon/projectile damage is credited to the owning hero
- new `CombatLogEntry.damage_source_name` and `CombatLogEntry.will_reincarnate` fields
- new `CombatLogType` `(str, Enum)`, backward compatible with string labels (`log_type == "DAMAGE"`)
- unmapped combat-log proto types now resolve to `CombatLogType.UNKNOWN` instead of inflating damage via a `DAMAGE` fallback

:::

::: warning Correctness fixes

- **Day/night cycle** corrected to a 10-minute cycle with night beginning at 5:00 (was a wrong 15-minute assumption), fixing vision-window math
- **Ward lifespans** corrected — observer 360 s (10800 ticks), sentry 420 s (12600 ticks); previous values were off by ~15–35×
- **Teamfight attribution** — gold credited to the recipient, XP deltas read from monotonic `m_iTotalEarnedXP`, spatial guards added, centroid divisor counts only positioned deaths
- **Roshan conversion windows** clamped to the next Roshan boundary (no more double-counting across back-to-back Roshans)
- **Reincarnation deaths** (WK / Aegis trigger deaths) excluded from death curves and teamfight death counts
- **Coach-index remap** fixes scoreboard K/D/A attribution in coached/HLTV replays
- **S1 combat log** PURCHASE item resolution and default attacker/target hero flags
- **Fallback advantage curve** buckets each player by their actual game minute

:::

## May 2026

::: tip Dota 7.41 Fixture Refresh

`gem` now has a stronger replay-backed fixture path for modern Dota patches.

**Recent additions**

- OpenDota fixture download tooling for saving parsed replay data under `tests/fixtures/opendota`
- DreamLeague Season 29 fixture metadata for 7.41 validation work
- neutral item found event parsing across the parser, output models, and dataframes
- constants-audit coverage for newly observed item IDs

:::

::: info Camp Annotation Refresh

The neutral camp annotations were refreshed using replay evidence rather than manual map guesses alone.

**What changed**

- a new camp-audit script groups neutral deaths by `camp_zones.json`
- Source 2 combat logs now preserve neutral camp stack metadata and event locations where present
- confirmed 7.41 camp type swaps were applied to `camp_zones.json`
- the annotated map fixture now uses larger camp icons, type-colored rings, and a top-right legend

:::

## March 2026

::: tip Roshan Conversion Report

There is now a dedicated `Roshan Conversion` report tab and a matching Experimental Features page.

The new report separates:

- the **conversion label**
  `Low Conversion`, `Fight Conversion`, `Objective Conversion`, `Map Squeeze`, `Game-Closing Rosh`
- the **Aegis outcome**
  `Consumed In Fight`, `Expired After Use`, `Expired Unused`, `Denied`, `Window Lost`, `Game Ended`, `Unknown`

**Recent refinements**

- labels and Aegis outcomes are documented directly in the report
- the old single score was removed from the UI
- the report now explains how `Presence Delta` is calculated
- Roshan-fight timing now uses `first_death_tick` instead of the padded teamfight window start

This remains experimental because it is a replay-derived interpretation layer, not a native replay fact.

:::

::: warning Game-End Sampling Fix

`PlayerExtractor` now forces one final snapshot at the exact game-end tick and stops sampling after that point.

**Why this mattered**

- some player time series were drifting into the postgame scoreboard window
- this could inflate late sampled values such as `net_worth_t`
- it created false mismatches when validating against OpenDota

**Concrete impact**

- the sampled end state now reflects the actual replay game-end boundary
- the Tusk mismatch discovered during OpenDota validation was resolved by this fix

:::

::: info Gold Series Split

`gold_t` and `gold_t_min` now mean **current unspent gold only**.

`total_earned_gold_t` and `total_earned_gold_t_min` now mean **cumulative earned gold**.

**Why this mattered**

- the older fallback path could mix current gold and cumulative gold into the same field
- that made economy analysis harder to reason about
- buyback, purchase timing, and “cash on hand” questions need current unspent gold
- advantage curves and lane-economy summaries need cumulative earned gold

**Current state**

- current unspent gold is exposed
- cumulative earned gold is exposed
- reliable and unreliable gold are **not** exposed separately yet

:::

::: tip OpenDota Validation Harness

The OpenDota validator now supports more than a few pinned fixtures.

**It can now**

- randomly sample candidate matches from OpenDota feeds
- download missing replays automatically
- validate in `scalar`, `parsed`, or `full` mode
- request OpenDota replay parsing when richer fields are missing
- write manifests and JSON result files for repeatable checks

**Important validator clarification**

- final scalar checks use end-of-game values
- `[min]` fields are now treated as informational only
- the last whole-minute sample can legitimately precede game end by up to 59 seconds

:::

::: tip Farming Patterns Context

The experimental Farming Patterns work now has an explicit map-context layer.

**That layer uses**

- tower state
- Roshan and Aegis timing
- ward counts
- net-worth and XP advantage
- recent enemy presence by region

**Recent refinements**

- labels were made easier to read
- the old border/river special case was removed as a standalone category
- formulas, thresholds, drivers, and caveats are documented explicitly
- the report now treats route segments as useful farming-pattern evidence even when the support signals are noisy

This feature is still experimental by design.

:::

::: info Replay Edge Cases

There is now a dedicated internals page for replay-specific pitfalls, including:

- duplicate hero entities vs the canonical hero handle
- within-tick sampling caveats
- truncated or incomplete replays
- schema drift across builds
- inference limits for higher-level analytics

If you are debugging parser behavior, read this together with Parser Internals and Experimental Features.

:::

## Recommended follow-up pages

1. [Replay Edge Cases](./deep-dives/replay-edge-cases.md)
2. [Farming Patterns](./experimental/farming-patterns.md)
3. [Roshan Conversion](./experimental/rosh-conversion.md)
4. [Estimate Vision](./experimental/estimate-vision.md)
5. [Vision Modifiers](./experimental/vision-modifiers.md)
