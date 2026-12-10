# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

This project is managed with **`uv`**. Prefer `uv run` — it uses the project's
`.venv` without a manual `source .venv/bin/activate`. (`CONTRIBUTING.md` has the
fuller contributor workflow; the list below is the day-to-day short version.)

```bash
# Install project + dev dependencies
uv sync --group dev

# Run default test suite (skips slow/integration/network markers via pyproject.toml)
uv run pytest

# Run all tests, including slow/integration/network markers
uv run pytest -m ""

# Run a single test file
uv run pytest tests/binary/test_reader.py

# Run a single test by name
uv run pytest tests/binary/test_reader.py::TestReadBits::test_read_8_bits

# Run with coverage
uv run pytest --cov=gem --cov-report=term-missing

# Explicit fast loop — equivalent to the default marker filter
uv run pytest -m "not slow and not integration and not network"

# Offline integration suite (requires local replay fixtures); 4 workers, one per
# shared parsed replay (tests/conftest.py groups them)
uv run pytest -m "integration and not network" -n 4 --dist loadgroup

# OpenDota parity checks the parity audit repeats; run with the audit
uv run pytest -m corpus -n 4 --dist loadgroup

# All offline tests
uv run pytest -m "not network"

# Live network smoke
uv run pytest -m network

# Broader remote draft integration sample (downloads/parses 5 pro replays)
GEM_DRAFT_INTEGRATION_FULL=1 uv run pytest tests/test_draft_integration.py -m integration

# Lint, format, type-check (run before committing)
uv run ruff check src/ tests/
uv run ruff format src/ tests/
uv run mypy src/gem/

# Regenerate protobuf modules after updating proto_definitions/
uv run python scripts/compile_protos.py

# Docs — the Astro site lives in site/ (Node 22+, see "Docs" below)
cd site && npm install && npm run dev
```

## Architecture

> **Note:** `STRATEGY.md` (the original implementation plan referenced in older
> versions of this file) has been removed. The living architecture references are
> now `site/src/content/docs/architecture.md` and the `site/src/content/docs/deep-dives/`
> pages. `CHANGELOG.md` is the authoritative record of what shipped in each release.

**gem** parses Dota 2 Source 2 `.dem` replay files for DS/ML use. It is published
to PyPI as **`gem-dota`** (import name `gem`). The binary format is a stream of
outer messages (varuint command + tick + size + payload), where payloads are
protobuf messages. Entity state is reconstructed from an incremental delta system
driven by a schema (send tables) decoded at replay start.

### Module dependency order (read in this order)

Standard replay parsing runs through `crates/gem-core/src/replay.rs`, the
collectors under `crates/gem-core/src/collectors/`, and the Rust post-parse
pipeline under `crates/gem-core/src/post_parse/`. The PyO3 bindings in
`crates/gem-py` materialize records (`assembled_bridge.rs`) and pass them to
`results/_native_parse.py` to build `ParsedMatch`. The Python low-level modules
below also support custom callbacks, format inspection, and differential tests.

```
binary/reader.py          ← BitReader, all bit/byte/varint primitives
binary/stream.py          ← outer message loop, Snappy decompress, magic check
binary/packet.py          ← inner net-message framing inside CDemoPacket.data
schema/sendtable/         ← serializer + field tree package (requires reader)
schema/field_decoder/     ← type-dispatch decoders + QuantizedFloatDecoder
schema/field_path/        ← Huffman-coded field path package (requires reader)
schema/field_state.py     ← nested mutable field-value tree (mirrors manta/field_state.go)
schema/field_reader.py    ← field decoder dispatch + entity field reading (mirrors manta/field_reader.go)
state/string_table.py           ← incremental key-history string tables
state/entities.py               ← entity create/update/delete lifecycle + state
state/game_events.py            ← game event schema + typed dispatch
state/game_clock.py             ← pause-aware GameClock + live GameClockTracker (fed by the parser)
combat/log.py              ← S1 (game event) + S2 (user message) combat log
combat/aggregator.py      ← per-player combat log accumulation → damage/heal/kill/purchase tallies
parser.py                 ← low-level Python parser for custom callbacks and reference tests
extractors/               ← per-tick polling of entity state for output (see below)
catalog/                  ← hero/item/ability/league/XP/map lookups over bundled src/gem/data/ JSON
constants.py              ← backwards-compatible facade over catalog lookups
api.py                    ← high-level parse/export helpers exposed by the public package API
results/models.py         ← ParsedMatch, ParsedPlayer, ChatEntry, NeutralItemFoundEvent dataclasses
results/assembly.py       ← wires extractor outputs into ParsedMatch
results/dataframes.py     ← flat DataFrame projections (core tables + opt-in include= groups)
analysis/spatial.py       ← position, nearby-hero, and net-worth lookup helpers
analysis/regions.py       ← map regions: region_of / MAP_REGIONS (river, halves, lotus areas)
analysis/combat.py        ← ability-hit grouping, fight lookup and regrouping (find_fights)
analysis/abilities.py     ← ability-level lookup helpers
analysis/vision.py        ← geometry-based vision approximation helpers
analysis/farming.py       ← evidence-first camp-route reconstruction (segments, camp facts)
analysis/roshan.py        ← post-parse Roshan records: the kill, Aegis lifecycle and window facts
analysis/smoke.py         ← evidence-first Smoke of Deceit lifecycle analysis
replays/batch.py          ← bulk replay parsing (parse_many, parallel workers)
replays/fetch.py          ← download + decompress replays from OpenDota/Valve CDN
cli.py                    ← CLI implementation
__init__.py               ← public API re-export surface
__main__.py               ← python -m gem adapter
```

The **`extractors/`** package polls entity/combat-log state during parse:

```
extractors/players.py       ← per-player snapshots/time-series (gold, XP, net worth, pos)
extractors/objectives.py    ← tower/barracks/Roshan kills, aegis events
extractors/wards.py         ← ward placements + entity-stream coordinate matching
extractors/lane.py          ← lane-position heatmaps
extractors/courier.py       ← courier state
extractors/draft.py         ← pick/ban resolution (three-tier hero-ID resolution)
extractors/fights.py      ← gem's fights (all sizes) + OpenDota-exact teamfights
extractors/smoke_vision.py  ← Smoke of Deceit + vision-granting modifier events
extractors/visibility.py    ← authoritative per-team visibility transitions for player heroes
extractors/runes.py         ← every rune entity (spawn, type, place) + how it ended (rune chat events)
extractors/_snapshots.py    ← shared snapshot dataclasses/sampling helpers
```

### Reference implementations (upstream)

The former local `refs/` clones are no longer part of the workspace. Consult
the pinned upstream sources directly so reviews use stable reference revisions:

| Repository | Revision | Language | Role |
|---|---|---|---|
| [dotabuff/manta](https://github.com/dotabuff/manta/tree/d4e46471014a651801c045c001816168a93e4e5e) | `d4e46471` | Go | Primary reference for binary parsing logic |
| [skadistats/clarity](https://github.com/skadistats/clarity/tree/53e60b12fccf509d40b8acec89e6c06cea3e527b) | `53e60b12` | Java | Correctness authority for edge cases and combat-log ingestion |
| [odota/parser](https://github.com/odota/parser/tree/3ed840663c4d9b6bd713ae49f2086849263a8a0c) | `3ed84066` | Java | Output-schema authority (`Entry.java`, `CreateParsedDataBlob.java`) |

The pins live in `upstream-refs.lock.json`, the source of truth; a test keeps
this table in step with it, so bump both together. Each repository's paths that
gem follows are listed there too. The daily `.github/workflows/upstream-watch.yml`
(`scripts/check_upstream_refs.py`) keeps one issue labelled `upstream` per
repository listing the commits since the pin that touch those paths; it closes
once a pin bump covers them. Review those commits before relying on a pin.

When translating from Manta, the Go file maps closely to the Python module:
`manta/reader.go` → `binary/reader.py`, `manta/field_reader.go` →
`schema/field_reader.py`, `manta/entity.go` → `state/entities.py`, etc.

### MANDATORY: Check upstream references before implementing

**Do not write parser, extractor, or protocol implementation code before reading
the relevant pinned upstream sources.** This is a hard rule, not a suggestion.

Before implementing a parser/extractor feature or fixing protocol behavior:
1. Read the relevant file(s) in pinned Manta (Go — primary)
2. Cross-check with pinned Clarity (Java — edge cases) and OpenDota parser
   (Java — output schema)
3. Verify field names, enum values, message types, and data flow against those
   revisions
4. Only then write code

Purely post-parse analysis, reporting, or documentation changes do not require
unrelated binary-parser inspection. They still require checking the pinned
upstream source that defines any event or output semantics they consume.

Rushing to implement without checking references leads to wrong enum mappings,
wrong message types, wrong field attributions, and hours of debugging. When in
doubt, search all three pinned upstream repositories before touching source.

### Public API — how the library is used

`src/gem/api.py` implements the high-level helpers and `src/gem/__init__.py`
defines the supported surface (`__all__`) by re-exporting them. Most users never
touch the parser directly; they call `gem.parse()` and work with `ParsedMatch`:

```python
import gem

match = gem.parse("replay.dem")          # -> ParsedMatch
dfs = gem.parse_to_dataframe("replay.dem") # -> dict[str, DataFrame]
gem.parse_to_json("replay.dem", "out.json")
gem.parse_to_parquet("replay.dem", "out.parquet")
matches = gem.parse_many([...])           # bulk, parallel workers
```

Headline exports (see `__all__` for the full list):
- **Parse:** `parse`, `parse_to_dataframe`, `parse_to_json`, `parse_to_parquet`,
  `parse_many`, `parse_many_to_parquet`, `read_parquet_table`,
  `to_dict`/`to_json`/`to_parquet`, `ParseResult` (`parse_many_to_dataframe`
  is deprecated)
- **Load:** `load_json` / `from_dict` rebuild a `ParsedMatch` from `to_json`
  output (versioned by `SCHEMA_VERSION`; the `analysis` section is not decoded)
- **Models:** `ParsedMatch`, `ParsedPlayer`, `ChatEntry`, `NeutralItemFoundEvent`
- **Analysis helpers (post-parse):** `find_player`, `position_at_tick`,
  `net_worth_at`, `fight_at_tick`, `find_fights`, `heroes_near`,
  `ability_level_at_tick`, `is_active_fight_participant`, `ward_vision_impact`,
  `region_of` / `MAP_REGIONS` (map regions), `assess_point_vision`
- **Fights vs teamfights:** `ParsedMatch.fights` is gem's own list of every
  fight (users filter or regroup it); "teamfight" names are reserved for
  OpenDota's definition (`opendota_teamfights`, `teamfight_participation`).
  The gem 0.10 `teamfights` names were removed in 0.13; JSON files with the old
  `teamfights` key still load (`results/serialization.py`).
- **Experimental:** `build_farming_routes`, `FarmingRoute`, `build_rosh_conversions`,
  `RoshConversion`, `build_smoke_analysis`, `SmokeAnalysis`,
  `build_fight_positioning`, `FightPositioning`; `analyze` runs them all and
  returns a `MatchAnalysis`
- **Facts, not interpretation (HY-96):** gem presents facts. 0.12 deprecated the
  interpretation layer and 0.13 removed it: the `map_context` API,
  `estimate_vision`, the farming segment context, the smoke-fight insights
  (use `SmokeAnalysis.first_fight`), and the Roshan tags, verdicts and territory.
  Don't add new tags, scores or verdicts; answer questions in the cookbook
  recipes (`examples/cookbook/`) instead. `gem/_deprecation.py` keeps the helpers
  for future deprecations: `deprecated` for functions, `deprecated_module_attrs`
  for module names, `deprecated_field` for dataclass fields (warns on read; keep
  it out of `repr`/`==`; gem's own code reads it with `read_quietly`), and
  `warn_deprecated`.
- **Replay fetch:** `fetch_replay`, `fetch_replay_url`, `download_and_decompress`
- **Catalog/constants:** `catalog` (grouped lookup modules) and `constants`
  (compatibility namespace of hero/item/ability lookups)

The CLI is `python -m gem`; `__main__.py` is a small adapter over `gem.cli`.

### ReplayParser for custom callbacks

`parser.py` wires the Python reference components together for direct
`ReplayParser` use. `gem.parse()` uses the native replay reader.

- **Outer vs inner messages**: `DemoStream` yields outer `EDemoCommands` frames. `DEM_Packet`/`DEM_SignonPacket`/`DEM_FullPacket` contain a `CDemoPacket` whose `.data` is a packed stream of `{ubit_var type_id, varuint32 size, bytes}` inner net messages — `binary/packet.py` (`read_inner_messages`) unpacks them.
- **`svc_ServerInfo` arrives before `DEM_SendTables`**: the `_pending_server_info` pattern caches it and applies it immediately after the entity manager is created in `_on_send_tables`.
- **Inner message priority**: string table messages (priority -10) are sorted before `svc_PacketEntities` (+5) within the same packet to ensure baselines are ready before entity deltas are applied.
- **Outer IDs**: `DEM_SendTables=4`, `DEM_ClassInfo=5`, `DEM_Packet=7`, `DEM_SignonPacket=8`, `DEM_FullPacket=13`
- **Inner IDs**: `net_Tick=4`, `svc_ServerInfo=40`, `svc_CreateStringTable=44`, `svc_UpdateStringTable=45`, `svc_PacketEntities=55`
- **Combat log S2** is inner message type **554** (`DOTA_UM_CombatLogDataHLTV`) — a *direct* `CMsgDOTACombatLogEntry`, NOT wrapped in `svc_UserMessage` and NOT `CDOTAUserMsg_CombatLogBulkData`. The class lives in `dota_shared_enums_pb2`, not `dota_commonmessages_pb2`.

### The entity system (most complex part)

Entities are game objects (heroes, towers, items, game rules). Their schema is defined in `CDemoSendTables` → `CSVCMsg_FlattenedSerializer`, parsed into a tree of `Serializer` → `Field` objects. Each field has a decoder function resolved once at schema-parse time.

Entity state arrives as `CSVCMsg_PacketEntities`. Each packet carries a list of (index, 2-bit command, field deltas). Field deltas use Huffman-coded field paths (40 ops, `schema/field_path/`) to address into the serializer tree, then the field's decoder reads the value from the bit stream.

The `instancebaseline` string table holds default field values per class — applied first when an entity is created, before the packet's own deltas.

### Combat log — two ingestion paths

- **S1 (older replays)**: arrives as `dota_combatlog` game event via `CMsgSource1LegacyGameEvent`. Names are integer indices resolved via the `CombatLogNames` string table.
- **S2 (newer replays)**: arrives as `CMsgDOTACombatLogEntry`, one entry per direct inner message `DOTA_UM_CombatLogDataHLTV` (554). Names are also integer indices into the `CombatLogNames` string table (the mapping differs per replay), resolved in `CombatLogProcessor.process_s2_entry`.

Both paths must produce the same `CombatLogEntry` output. See pinned
`skadistats/clarity`
`src/main/java/skadistats/clarity/processor/gameevents/CombatLog.java`.

### Ward coordinates — how to get 100% coverage

The combat log `ITEM` event (`item_ward_observer`, `item_ward_dispenser`, `item_ward_sentry`) records who placed a ward and when, but not where. Coordinates come from the entity stream.

**Do not** filter to `EntityOp.CREATED` only — recycled entity slots emit `UPDATED` (not `CREATED`) but still carry the full position. Record every entity event on live ward entities (excluding `DELETED`).

**Do not** globally consume entity records in the matcher — the same slot is reused across the game, so it must be matchable to multiple placements at different ticks.

Correct approach: for each combat log placement event, find the entity event with the smallest tick delta within ±60 ticks, allowing reuse. This gives 100% exact coordinates.

Reference: pinned `odota/parser` `src/main/java/opendota/processors/warding/Wards.java` — uses `m_lifeState==0` transitions instead of op type. Either works; what matters is accepting all non-DELETED events and not consuming entity records globally in the matcher.

### Smoke of Deceit lifecycle extraction

Smoke and vision-granting modifier collection lives in
`extractors/smoke_vision.py` (`SmokeExtractor`, `VisionModifierExtractor`),
attached by `api.parse()` like the other extractors (`attach()`/`finalize()`;
`finalize()` back-fills teams/centroids from `PlayerExtractor` snapshots). These
are internal extractors, not part of the public `extractors` `__all__`.

Tracking smoke:
1. `ITEM` event (`inflictor_name = "item_smoke_of_deceit"`) — item consumed
2. `MODIFIER_ADD` events (`inflictor_name = "modifier_smoke_of_deceit"`, `target_is_hero = True`) — one per hero that receives the buff
3. `MODIFIER_REMOVE` events close each hero's lifecycle independently and carry
   S2 duration/elapsed-duration evidence used to distinguish observed expiry
   from observed early removal

Filter `MODIFIER_ADD` by `target_is_hero = True` to exclude summoned units (e.g. Beastmaster boars) from the group.

**Empty group edge case**: the `ITEM` event can be recorded with zero resolved
`MODIFIER_ADD` events. One possible real-game cause is an immediate break, but
the extractor must preserve the activation without assuming a cause.

The public analysis nevertheless labels this state **`no_members_observed`**, not
“wasted”: the combat log proves the item use and absence of resolved member adds,
but does not by itself prove the cause. Modifier-name resolution can also lag in
some replays. Preserve the empty activation and keep causal interpretation out of
the extractor.

`SmokeEvent.tick` and each participant's `applied_tick` / `removed_tick` are the
canonical exact replay ticks. Positions are sampled from `PlayerExtractor` at
roughly one-second intervals and must be described as sampled evidence.
Removal association uses modifier elapsed time or the pause-aware game clock;
raw replay ticks continue during pauses and are only a fallback when neither
pause-aware source is available.

Alternative approach (refs): read the `ActiveModifiers` string table directly — each entry is a `CDOTAModifierBuffTableEntry` protobuf with a `player_ids` field (comma-separated player slots). Would give the same result for empty-group cases. Not currently implemented; requires parsing an additional string table of protobufs.

### Point-vision evidence boundaries

Canonical hero visibility and arbitrary map-point coverage are different APIs.
Use `hero_visibility_at(...)` for replay-authoritative visible/hidden/unknown
state on a canonical player hero. Use `assess_point_vision(...)` for bounded
hero/observer geometry with explicit supported/unsupported/incomplete status,
sample provenance, and evidence gaps; its `.sources` list is the modelled
geometry alone (gem 0.13 removed the old `estimate_vision` list view).

Never present absent modelled point sources as proof of fog. Direct-target
modifiers such as Track and Corrosive Haze apply to their target only; they are
reported separately when `target_player_id` is supplied and must not become
unlimited arbitrary-point sources. Hero positions older than the documented
freshness bound are unavailable, not silently carried forward. Observer ward
lifetimes are half-open at the observed kill/expiry tick; sentries remain
distinct because true sight does not grant standard map vision.

### Replay ticks vs the in-game clock

Ticks are the canonical join key, but they keep running during pauses, and
`game_end_tick` is the end of the recording (often minutes after the Ancient
falls). For displayed or OpenDota-compatible seconds use `match.game_clock`
(`state/game_clock.py`: `game_seconds_at`, `tick_at`, `format_tick`); for "end of
the match" use `match.post_game_tick` (or `analysis._shared.infer_match_end_tick`).
Never compute seconds as `(tick - game_start_tick) // 30`.

OpenDota stamps *chat events* (rune pickups, and the `CHAT_MESSAGE_*` objectives:
first blood, courier and Roshan kills, Aegis, Tormentor) with its running clock
from `@OnTickStart`. Clarity fires that before a tick's messages, so the clock
reads the network tick the previous tick left behind. It also defers combat-log
entries to `@OnTickEnd`. `GameClockTracker.snapshot_tick_start()` reproduces this
once per outer tick (`parser.opendota_tick_start_raw_s`, anchored by
`parser.opendota_start_s`), which matches every OpenDota rune time on the
fixtures (473/473). `api.parse()` records chat events with that raw clock. Assembly
normalizes them, sets `game_time_s` on `PICKUP_RUNE` entries, and times chat-type
objectives by pairing each with its chat event (`assembly._align_ticks`).

### Gold / XP field sources — critical distinction

Several gold/XP fields exist; using the wrong one silently produces wrong curves.
The team-data fields live at `m_vecDataTeam.NNNN.*` (`team_data_field(slot, ...)`).

| Field | Entity | Behaviour | Use for |
|---|---|---|---|
| `m_iReliableGold` + `m_iUnreliableGold` | `CDOTA_DataRadiant/Dire` | Spendable cash — goes up *and down* | `gold_t` (current cash) |
| `m_iTotalEarnedGold` | `CDOTA_DataRadiant/Dire` | Monotonically increasing | `radiant_gold_adv`, `total_earned_gold_t`, `gold_t_min` |
| `m_iCurrentXP` | hero entity (`CDOTA_Unit_Hero_*`) | Resets to 0 on each level-up | per-level XP display |
| `m_iTotalEarnedXP` | `CDOTA_DataRadiant/Dire` | Monotonically increasing | `radiant_xp_adv` |
| `m_iGoldSpentOn*`, `m_iGoldLostToDeath`, `m_i*Gold` sources | `CDOTA_DataRadiant/Dire` | Monotonic running totals | `gold_ledger`, exact buyback cost (see below) |

Using current gold for advantage curves is wrong because spendable gold drops on
every purchase. OpenDota's per-minute `gold_t` is *earned* gold, so gem's
`gold_t_min` is too, while gem's dense `gold_t` is cash on hand.
`CDOTAPlayerController` has no `m_iGold`/`m_iNetWorth` in current replays. Earned −
current ≠ spent. Terminal `gold_spent` (and `gold`, `net_worth`) come from the
embedded `CMsgDOTAMatch` postgame summary, which matches OpenDota exactly. Without
the summary, `gold_spent` is the ledger's `m_iGoldSpentOnItems + m_iGoldSpentOnConsumables`,
which equals it on every fixture. Client replays name the data class `CDOTA_DataRadiant`/`CDOTA_DataDire`
(with underscore); HLTV uses `CDOTADataRadiant`/`CDOTADataDire` — both are handled.
Reference: pinned `odota/parser` `Parse.java` (`m_vecDataTeam.%i.m_iTotalEarnedGold/XP`).

### Neutral item found events

`DOTA_UM_FoundNeutralItem` user messages are parsed into `NeutralItemFoundEvent`
(see `results/models.py`): `player_id`, `item_ability_id` → `item_key`, `item_tier`,
plus enhancement/trinket fields. Item ability IDs are resolved against the bundled
constants; new tiers/IDs are covered by `test_audit_opendota_fixture_constants.py`.

### Camp zones & nearby-gold attribution

Neutral-camp analysis lives in `analysis/farming.py` plus
the bundled data assets `src/gem/data/camp_zones.json` and `map_constants.json`.
`camp_zones.json` is the one camp catalog (`load_neutral_camps()` is a flat view of
it): each camp's centre (its `CDOTA_NeutralSpawner`), type, owner team and ellipse
geometry; neutral deaths are grouped into camp zones by world position. It spans
patches: a camp on some patches only lists them in `patches` (7.42 moved camps
5, 8, 21 and 26, which became 29–32), and `camps_on_patch(patch)` gives one
patch's 28. Code that needs a replay's camps uses those its spawners produced
creeps at (`match.neutral_creeps`), never a guessed patch.

Camp types and owners are checked against the replays, not a wiki:

- **Type:** the spawner's `m_Type` at creation (0 small … 3 ancient; flooded camps
  report their base tier and change it as they evolve), and the creeps that spawn
  there. Liquipedia's Neutral Creeps page still lists the pre-7.40 counts; its
  changelog has the 7.40/7.41 demotions the catalog follows.
- **Owner:** the combat log's `neutral_camp_team` on the camp's deaths, and the
  terrain half. Camp 22 is the one disagreement: the game tags it Radiant though it
  sits in Dire jungle; the catalog follows the terrain (14 camps a side).

**Nearby-gold attribution fix (0.2.8):** when attributing `GOLD` combat-log events
to a camp, ignore unscoped `GOLD` events whose attacker *and* target names are both
absent — these are not camp-specific and otherwise inflate camp summaries.
Audit tooling: `scripts/audit_camp_annotations.py`.

### Roshan conversion analysis

`analysis/roshan.py` (`build_rosh_conversions(match)`) is a **post-parse** helper
that turns existing facts (Roshan kills, aegis events, fights, wards,
objectives, buybacks) into per-Roshan `RoshConversion` records: the Aegis
lifecycle and what happened in the window that followed. Its tags, verdicts and
territory fields were removed in 0.13 (HY-99, HY-103). Key time windows (all in
ticks at 30/sec): aegis duration 5 min,
immediate-outcome window 180 s, event-association window 30 s. It reads only
`ParsedMatch`, so it needs no parser changes to extend.

## Workflow preferences

- **Never run Bash commands in the background.** Always run foreground (blocking) so output is visible immediately. Efficiency is less important than observability.
- When writing temporary investigation scripts to `/tmp/`, delete them after use (`rm /tmp/script.py`).
- Kills by summoned units (Warlock Golem, Undying zombie, Pugna Nether Ward, etc.) should be credited to the owning hero's kill count.
- Deaths count all causes (hero, tower, creep, neutral, summon) — not just hero-dealt deaths.

## Buyback cost and the gold ledger (issue #119)

Each player exposes `ParsedPlayer.buybacks: list[BuybackEvent]` (one per raw
`buyback_log` entry) and `ParsedPlayer.gold_ledger: GoldLedger | None`.

**The team data entity carries a per-player gold ledger.** Each
`m_vecDataTeam.NNNN` row of `CDOTA_DataRadiant`/`CDOTA_DataDire` holds running
totals:

- earned by source (`m_iHeroKillGold`, `m_iCreepKillGold`, `m_iNeutralKillGold`,
  `m_iIncomeGold`, `m_iBuildingGold`, `m_iRoshanGold`, `m_iBountyGold`, …, plus
  `m_iSharedGold`). Later schemas add `m_iSummonKillGold`, `m_iMidasGold` (7.42)
  and two `m_iExperimental*Gold` fields; gem reads these as optional sources,
  `None` where a replay lacks the field;
- spent (`m_iGoldSpentOnItems`, `…OnConsumables`, `…OnSupport`, `…OnBuybacks`);
- lost (`m_iGoldLostToDeath`).

None of the pinned parsers reads these fields, so their meaning comes from the
embedded `CMsgDOTAMatch` postgame summary, checked on all 9 local fixtures (90
players):

- items + consumables == summary `gold_spent`, 90/90;
- the earned sources minus shared gold == `m_iTotalEarnedGold`, once
  `m_iSummonKillGold` and `m_iMidasGold` are counted: 80/80 players on the 7.41
  and 7.42 fixtures (HY-575), plus verified exact on Hand of Midas games in the
  GCS corpus (`9104678779` Ogre Magi: 4,640 `midas_gold`, diff 0; `9104685856`
  Tinker: 3,840 `midas_gold`, diff 0). In abandon matches (`9104685856`
  Radiant), Valve adds redistributed abandon gold directly to
  `m_iTotalEarnedGold` without recording it in any per-source counter. The two
  experimental fields were 0 on every checked replay, so their place in the sum
  remains unverified. (Before HY-575 this failed on 8974053011, blamed on
  combat-log gold reason 22; the gap was summon-kill gold.);
- support spend is a subset of items + consumables.

**Exact buyback cost.** `m_iGoldSpentOnBuybacks` rises on the same tick as the
BUYBACK combat-log entry, by exactly the cost:

- `extractors/gold_ledger.py::BuybackSpendTracker` records each rise with a
  field-gated handler;
- assembly matches rises to BUYBACK entries (same tick, ±2);
- all 98 buybacks on the fixtures are exact (`cost_exact=True`);
- the formula `results/derived.py::buyback_cost` (**`200 + net_worth // 13`**)
  remains the fallback, and was off by up to ~8%.

**Reliable/unreliable split** (`reliable_gold` / `unreliable_gold`). It is an
*estimate*: Dota spends unreliable gold first, so
`unreliable = min(cost, unreliable pool before the update)`.

- It is kept only if neither pool fell by more than the estimate says was paid
  from it (a purchase on the same update does that); otherwise both are `None`.
- Income arriving on the same update can shift the true split by that income.
- On the fixtures the unreliable part matched the observed pool drop exactly on
  every buyback. The reliable part was off by 1 gold of same-update passive
  income on 8 of 50 checked.

An older note in this file claimed the pool delta at the BUYBACK tick was zero.
That was wrong: the pools do drop, on the BUYBACK tick itself.

`ParsedPlayer.gold` / `net_worth` / `gold_spent` come from the postgame summary
when present, matching OpenDota exactly. Without the summary, `gold_spent` falls
back to the ledger's items + consumables. `BuybackEvent.cost_exact` marks the
estimated costs, and the reliable/unreliable split is always an estimate. DataFrames have an opt-in
`include="gold_ledger"` group (`player_gold_ledger`,
`player_gold_ledger_minutes`).

Buyback *detection* (timing + hero) was cross-validated against STRATZ on
8855188139, 8855242704 and 8822593932. STRATZ's own buyback `cost` is 0 for
every event there, and OpenDota stores no cost.

## Code Style

- **Not a direct translation** — code must be idiomatic Python, not Go/Java transliterated
- Python 3.10+, 4-space indentation, type hints on public APIs
- `snake_case` for functions/variables/modules; `PascalCase` for classes/dataclasses
- Keep parser changes surgical — avoid unrelated refactors in the same change
- `@dataclass` for value types; `enum.IntFlag` for bitmasks like `EntityOp`
- `__slots__` on hot-path objects (`BitReader`, `FieldPath`)
- `struct.unpack` fast paths for byte-aligned reads in `BitReader`
- `match` statements (Python 3.10+) for multi-branch dispatch
- All public functions and classes must have **Google-style docstrings** (autoDocstring format):
  ```python
  def example(x: int) -> str:
      """One-line summary.

      Args:
          x: Description of x.

      Returns:
          Description of return value.

      Raises:
          ValueError: When x is negative.
      """
  ```
- Module-level docstrings must cite the upstream repository and file, e.g.
  `Reference: dotabuff/manta reader.go (pinned revision in CLAUDE.md)`.
- Private methods (`_foo`) and test helpers do not require docstrings

## Commit & PR guidelines

- Short, imperative commit messages (e.g. `fix draft hero id normalization`).
- Keep each commit scoped to one concern.
- Add focused regression tests with parser changes — especially for string-table /
  entity ordering, combat-log normalization, and extractor output shape. Run the
  touched modules' tests before opening a PR.
- **Update `CHANGELOG.md` (`[Unreleased]`) in the same PR as the change.** Any
  user-visible addition, fix, or behavior change (new `ParsedMatch`/`ParsedPlayer`
  field, new output, corrected attribution, etc.) gets an entry under
  `[Unreleased] > Added`/`Fixed`/`Changed` as part of the feature PR — not as a
  later sweep. `CHANGELOG.md` is the authoritative per-release record, so a stale
  or missing entry is a real defect (e.g. a "not reproduced" note left in after
  the feature shipped is worse than no note). When a change supersedes an existing
  `[Unreleased]` note, correct that note rather than appending a contradicting one.
- PRs should include: summary, rationale, test commands run, and results. Link
  issues when relevant; include screenshots for docs/UI changes. The repo ships a
  PR template with release-hygiene and parser-safety checks.

## Security & configuration

- Keep secrets out of the repo — `STEAM_API_KEY` via environment variables only.
- Do not commit large replay artifacts unless explicitly required for a test fixture.
- For parser-logic changes, verify against pinned Manta first, then cross-check
  pinned Clarity and OpenDota parser (see "Check upstream references before
  implementing" above).

## Protobuf

Generated protobuf classes live in `src/gem/proto/`. Do not hand-edit them.
`.proto` sources are downloaded into `proto_definitions/`, which is gitignored
(`scripts/download_protos.sh`; pass the lock file's commit as `PROTO_UPSTREAM_REF`
for the pinned snapshot). To regenerate:

```bash
uv run python scripts/compile_protos.py
```

`proto-upstream.lock.json` records the exact `SteamTracking/Protobufs` commit
and `dota2` tree used for the generated snapshot. The daily
`.github/workflows/proto-watch.yml` check compares that tree, then regenerates,
tests, and opens or updates one draft PR only when it changes. For a manual
pinned refresh, run:

```bash
PROTO_UPSTREAM_REF=<40-character-SHA> FORCE=1 bash scripts/download_protos.sh
uv run python scripts/compile_protos.py --force
uv run python scripts/check_proto_imports.py
```

Advance the lock only after the generated bindings pass validation.
`compile_protos.py` compiles copies of the files without the three options only
Valve's own `descriptor.proto` defines (`additional_includes`, `boxed_type`,
`synthetic_default`; C++ hints that `protoc` rejects), keeping every other option
including `default`. A new `Option "..." unknown` error prints a hint naming it.
proto-watch failures open or update one `proto-watch` issue
(`.github/actions/workflow-alert`), closed by the next green run.
`check_proto_imports.py` imports each module in its own interpreter. Upstream's
`steammessages.proto` and `steammessages_base.proto` declare the same custom
options (`msgpool_soft_limit`, …), so importing every module into one process
always fails with `duplicate symbol`. Nothing imports `steammessages_base_pb2`, and
it can't load once `gem` is imported; it is the check's one known conflict.

Key message classes used throughout the parser:
- `demo_pb2` — `CDemoSendTables`, `CDemoClassInfo`, `CDemoFullPacket`
- `netmessages_pb2` — `CSVCMsg_PacketEntities`, `CSVCMsg_CreateStringTable`, `CSVCMsg_FlattenedSerializer`
- `dota_shared_enums_pb2` — `CMsgDOTACombatLogEntry` (S2 combat log; *not* in `dota_commonmessages_pb2`)
- `dota_gcmessages_common_pb2` — `CMsgDOTAMatch` (embedded postgame match summary)
- `dota_usermessages_pb2` — `CDOTAUserMsg_*` (chat, rune, found-neutral-item, etc.)

## Status

Current version: **0.17.1** (see `pyproject.toml` and `CHANGELOG.md`).

The full parsing pipeline and all extractors are complete and stable: binary
reader, entity system, combat log (S1+S2), string tables, every extractor, the
`ParsedMatch` output model, DataFrame/JSON/Parquet export, bulk parsing, and
replay fetch. Recent work has been **OpenDota match-API parity** (0.4.x) — final
inventories, kill breakdowns, per-inflictor/per-target combat dicts, purchase
timeline, building bitmasks, interval/advantage curves — plus small additive
refinements (e.g. `ParsedPlayer.buybacks` in 0.4.3) and code-quality refactors,
rather than new core subsystems. 0.5.0 extends the Roshan conversion analysis:
non-Aegis drops (Cheese, Refresher Shard, Roshan's Banner) surfaced from the
entity stream, plus `ParsedMatch.banner_plants` / `gem.BannerPlant` and a
banner→rax conversion signal on `RoshConversion`. Complete current replays also
expose OpenDota-compatible consumed Aghanim's Scepter, Aghanim's Shard, and Moon
Shard flags from the embedded Game Coordinator postgame summary. `gem-dota` is
published to PyPI.

The standard parse helpers and batch CLI use the bundled Rust engine (with
post-parse assembly in `gem-core::post_parse`, subprocess Parquet worker pools,
and columnar DataFrame builders). See
[Parser Performance](site/src/content/docs/deep-dives/parser-performance.md) for
GCE cross-parser throughput numbers and the
[cutover benchmark](site/src/content/docs/deep-dives/parser-performance.md#rust-cutover).
Use `ReplayParser` directly for custom callback work.

`CHANGELOG.md` is the per-release record; consult it before assuming a feature's
state rather than trusting a static table here.

## Tests

~50 test files in `tests/`, conventionally one `test_<module>.py` per source
module or subsystem. Low-level binary tests are grouped under `tests/binary/`
(e.g. `tests/binary/test_reader.py` → `binary/reader.py`), while broader
subsystems stay flat when that is the established pattern (e.g.
`test_wards_extractor.py` → `extractors/wards.py`). Newer additions cover
`analysis/roshan.py`, neutral-item parsing, camp zones, and the audit/fetch
scripts (`test_audit_camp_annotations.py`, `test_audit_opendota_fixture_constants.py`,
`test_fetch_opendota_fixture.py`, `test_fetch_icons.py`, `test_render_camp_zones_overlay.py`).

- Fixtures live in `tests/fixtures/`; shared config in `tests/conftest.py`.
  Keep committed replay fixtures truncated. Full replay fixtures should be
  local/ignored OpenDota downloads under `tests/fixtures/opendota/`. Synchronize
  the canonical fixture with
  `uv run python scripts/sync_opendota_fixtures.py`; select broader tiers or exact
  match IDs when required. The committed `manifest.json` is the source of truth
  for fixture lifecycle, capabilities, integrity metadata, and replacements.
  Map/reference images for examples, the docs site and camp-zone tooling live under
  `assets/maps/`, not `tests/fixtures/`.
- `uv run pytest` skips `slow`, `integration`, and `network` markers by default so local
  checks do not fetch or parse large replay files accidentally. Use `-m ""` to
  include every marker category in a full local run.
- Full `.dem` files belong in tests marked `integration` and `slow`. A test that
  checks OpenDota parity the audit already compares is marked `corpus` and `slow`
  instead. A test that needs a whole parse should use a shared session fixture
  (`canonical_parsed_match`, `canonical_replay_pass`, `feature_parity_match`,
  `fixed8_encoder_match`; `SHARED_PARSE_FIXTURES` in `tests/conftest.py`), so each
  replay is parsed once per run. Small
  committed truncated replays remain permissible in the fast suite. Live external
  services require the `network` marker; mocked network unit tests do not.
- `tests/test_draft_integration.py` is intentionally a one-replay remote smoke
  test by default; set `GEM_DRAFT_INTEGRATION_FULL=1` when you need the broader
  five-replay OpenDota sample.
- Run touched tests during iteration and the fast suite plus lint/type checks for
  every PR. Run relevant offline integration for parser changes, and the `corpus`
  tier with the parity audit for changes to OpenDota-compatible output. Use broader
  parity matrices and performance benchmarks for releases or changes that warrant
  them; they are not required for every small edit.
- For changes to OpenDota-compatible output, run
  `scripts/audit_opendota_parity.py` before and after (`--json-out`, then
  `--compare`). It normalizes gem's format onto OpenDota's and reports every
  shared field's match rate on the local fixtures; Linear HY-72 tracks the
  remaining gaps. `--save-gem-json` / `--gem-json-dir` cache parses.
- Shared parsed-match fixtures in `tests/conftest.py` are lazy and read-only by
  convention. Tests that mutate output or configure different extractors must use
  isolated setup. Reference JSON is a separate dependency from replay parsing.
- Markers are declared in `pyproject.toml` under `[tool.pytest.ini_options]`.

## Examples

| Script | Description |
|---|---|
| `examples/quickstart.py` | Minimal: parse a replay, print per-minute gold/XP |
| `examples/extraction_demo.py` | Developer guide for combat-log extraction and entity polling |
| `examples/steam_match_info.py` | Fetch match info from the Steam API, display with Rich tables |
| `examples/cookbook/*.py` | Recipes answering one question each from facts (docs: `site/src/content/docs/cookbook/questions.md`); tested in `tests/test_cookbook.py` |

gem has no renderer. The HTML report (`gem.reports`, `python -m gem reports`,
`examples/match_report.py`) was removed in 0.14 (HY-137); its views are docs-site
recipes (HY-124), and `/reports/` lists where each went. The map calibration lives
in `gem.catalog.map`, the icon download for the site export in `scripts/_icons.py`.

Hero and item icons for the docs site are downloaded separately — not committed or
shipped in the package (the fetch scripts skip unchanged assets):

```bash
uv run python scripts/fetch_hero_icons.py   # -> src/gem/data/hero_icons/
uv run python scripts/fetch_item_icons.py   # -> src/gem/data/item_icons/
```


## Docs

Documentation is a pure **Astro** site (no Starlight) in `site/`, with the
Editorial design and a "Night paper" dark theme. CI builds, checks and deploys it
via `.github/workflows/docs.yml` (pull requests build and check only). The
Markdown pages live in `site/src/content/docs/`, public assets (logo, favicon, README banner,
map figure) in `site/public/`. The API reference is generated from docstrings.

```bash
cd site
npm install
npm run dev           # local dev server (regenerates the API reference first)
npm run build         # API reference, site -> site/dist, Pagefind search index
npm run check-urls && npm run check-links && npm test && npm run check
```

Key pages (under `site/src/content/docs/`): `architecture.md`, `guides/`, `deep-dives/`,
`cookbook/`, `experimental/`, `reference/`; the home page is `site/src/pages/index.astro`.

**Site rules (HY-110):** every URL in
`site/url-manifest.txt` must keep building, and every internal link must resolve
(`cd site && npm run build && npm run check-urls && npm run check-links`). The
Markdown extras the pages use (`:::` callouts, GitHub `> [!NOTE]` alerts, code
groups, `<<< @/examples/...` imports from the repository root, VitePress-style
heading IDs, `.md` links, and `::: figure name` recipe figures) are handled by
the plugins in `site/src/markdown/`. A recipe figure is drawn at build time by
`site/src/figures/<name>.ts` around the block's Markdown (its caption), from a
committed data file the export writes (e.g. `site/src/data/wards.json`), with
its images in `site/public/figures/`; `DocLayout` loads its interactive part
only on pages that have one, and figure styles shared with the home page live in
`site/src/styles/figures.css`. Astro caches a page's rendered Markdown by the
page's own text, so `npm run build` passes `--force`; `npm run dev` can show a
stale figure until the `.md` changes. The fights figure loads one file per fight
(`site/src/data/fights/<n>.json`, indexed by `fights/index.json`; Figure 3's fight
is `fight.json`) into Figure 3's player (`site/src/lib/fight-player.ts`, markup in
`fight-markup.ts`, styles in `fight-player.css`). Fights with 3+ deaths carry
per-packet hero states and a map crop (`site/public/figures/fights/`); the rest
carry an empty `heroes[].runs` and play as a breakdown without the map. The objectives
figure reads `site/src/data/objectives.json`; the export places its buildings,
Roshan, Tormentors and the two wisdom-rune shrines (`CDOTA_BaseNPC_XP_Fountain`)
from the replay's own entities (`load_map_places`, a pass of its own), since gem
has no building-position catalog. The wisdom runes themselves are no entity:
pickups are `PICKUP_RUNE` entries of type 8 (`value` is the player slot). The fights page opens the
fight a link names (`/cookbook/fights#fight-6`) from its script, so other
figures add those links in the browser, not in the built HTML (the link check
would find no `#fight-6` there). The lead figure reads `site/src/data/lead.json`:
running totals by source at every minute and the end of the game, from the lead
recipe. The lanes figure reads `site/src/data/lanes.json` (each lane at 6:00
and 10:00); the recipe's lanes come from 0:00–6:00 positions, not
`ParsedPlayer.lane`, which keeps OpenDota parity. The runes figure reads
`site/src/data/runes.json` (every rune, the 0:00 bounties and each power rune's
window, from the runes recipe); its stage chips and its timeline set one
range. Navigation
lives in `site/src/nav.ts`; every colour is a token in `site/src/styles/tokens.css`
(`npm test` checks WCAG AA contrast for both themes). The home page
(`site/src/pages/index.astro`) reads a committed snapshot written by
`scripts/export_site_home_data.py`; every number on it comes from that snapshot
or is quoted from a recipe page. Search is Pagefind, built after Astro by
`npm run build`; it indexes the article body only.

## Related docs in repo root

This file (`CLAUDE.md`) is the single source of truth for working in this repo;
`AGENTS.md` is a thin pointer back to it for tools that look for that filename.

- `CONTRIBUTING.md` — dev setup, lint/format/type-check/test workflow, PR checklist.
- `CHANGELOG.md` — authoritative per-release feature/fix record.
- `README.md` — user-facing overview and install instructions.
