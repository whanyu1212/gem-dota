# API Reference

Auto-generated from source docstrings. Every public function, dataclass, and
module links straight to its implementation on GitHub.

## Public API and output

<div class="guide-grid">
  <a class="guide-card" href="/reference/api">
    <span class="guide-card-title">Public API</span>
    <span class="guide-card-desc"><code>parse()</code>, <code>find_player()</code>, JSON, DataFrame, and Parquet helpers from <code>import gem</code>.</span>
  </a>
  <a class="guide-card" href="/reference/models">
    <span class="guide-card-title">Models</span>
    <span class="guide-card-desc"><code>ParsedMatch</code>, <code>ParsedPlayer</code>, <code>GameClock</code>, and output dataclasses.</span>
  </a>
  <a class="guide-card" href="/reference/dataframes">
    <span class="guide-card-title">DataFrames</span>
    <span class="guide-card-desc">Flat nullable pandas tables, selective <code>tables=</code> export, Parquet, and JSON.</span>
  </a>
  <a class="guide-card" href="/reference/batch">
    <span class="guide-card-title">Batch Processing</span>
    <span class="guide-card-desc"><code>parse_many()</code>, <code>parse_many_to_parquet()</code>, and <code>read_parquet_table()</code>.</span>
  </a>
  <a class="guide-card" href="/reference/analysis">
    <span class="guide-card-title">Analysis Helpers</span>
    <span class="guide-card-desc">Spatial, combat, vision, map regions, farming, smoke, Roshan, and replay fetch helpers.</span>
  </a>
  <a class="guide-card" href="/reference/catalog">
    <span class="guide-card-title">Catalog</span>
    <span class="guide-card-desc">Grouped hero, item, ability, league, XP, and map-data lookups.</span>
  </a>
  <a class="guide-card" href="/reference/constants">
    <span class="guide-card-title">Constants</span>
    <span class="guide-card-desc">Compatibility facade for <code>hero_display()</code>, <code>item_display()</code>, and name lookups.</span>
  </a>
  <a class="guide-card" href="/reference/enums">
    <span class="guide-card-title">Reference Values (Enums)</span>
    <span class="guide-card-desc">Team, game-mode, lobby-type, and <code>EntityOp</code> integer code tables.</span>
  </a>
  <a class="guide-card" href="/reference/assembly">
    <span class="guide-card-title">Results Assembly</span>
    <span class="guide-card-desc"><code>build_parsed_match()</code> — assembles extractor outputs into <code>ParsedMatch</code>.</span>
  </a>
  <a class="guide-card" href="/reference/combat_aggregator">
    <span class="guide-card-title">Combat Aggregator</span>
    <span class="guide-card-desc">Per-player combat-log damage, healing, kill, and purchase aggregation.</span>
  </a>
</div>

## Extractors

<div class="guide-grid">
  <a class="guide-card" href="/reference/extractors/">
    <span class="guide-card-title">Extractors Overview</span>
    <span class="guide-card-desc">How Rust collectors and Python <code>ReplayParser</code> extractors map to each data domain.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/players">
    <span class="guide-card-title">Players</span>
    <span class="guide-card-desc">Hero/player snapshots, time series, inventories, and gold ledger.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/objectives">
    <span class="guide-card-title">Objectives</span>
    <span class="guide-card-desc">Towers, barracks, Roshan, Tormentors, shrines, Aegis, and banners.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/wards">
    <span class="guide-card-title">Wards</span>
    <span class="guide-card-desc">Observer and sentry placements with coordinates, expiry, and dewards.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/draft">
    <span class="guide-card-title">Draft</span>
    <span class="guide-card-desc">Captains Mode team-attributed picks/bans and All Pick global bans/picks.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/fights">
    <span class="guide-card-title">Fights</span>
    <span class="guide-card-desc"><code>detect_fights()</code> spatial windows and OpenDota-exact teamfight windows.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/lane">
    <span class="guide-card-title">Lane Classifier</span>
    <span class="guide-card-desc"><code>classify_lane()</code> from 10-minute heatmaps and <code>lane_for_world()</code> lookup.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/runes">
    <span class="guide-card-title">Runes</span>
    <span class="guide-card-desc">Rune spawns, pickups, bottle fills, and denials.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/neutral_camps">
    <span class="guide-card-title">Neutral Camps</span>
    <span class="guide-card-desc">Neutral spawners, creep lifetimes, pulls, and stack credits.</span>
  </a>
  <a class="guide-card" href="/reference/extractors/courier">
    <span class="guide-card-title">Courier</span>
    <span class="guide-card-desc">Per-tick courier position, flying state, and item state snapshots.</span>
  </a>
</div>

## Core parsing modules

| Module | Contents |
|---|---|
| [ReplayParser](parser.md) | Top-level Python parse driver — wires all subsystems for custom callbacks |
| [DemoStream](stream.md) | Outer `.dem` container iterator and Snappy decompression |
| [BitReader](reader.md) | Low-level LSB-first bit, byte, and varint reader |
| [Send Tables](sendtable.md) | Serializer tree — `parse_send_tables`, `Serializer`, `Field` |
| [Field Decoders](field_decoder.md) | Type → decoder dispatch, `QuantizedFloatDecoder` |
| [Field Paths](field_path.md) | Huffman field path decoder, `FieldPath` |
| [Field State](field_state.md) | `read_fields` and the `FieldState` value tree |
| [String Tables](string_table.md) | Table creation, updates, key-history decoder |
| [Entities](entities.md) | Entity lifecycle, `EntityOp`, typed field accessors |
| [Game Events](game_events.md) | Game event schema registration and typed dispatch |
| [Combat Log](combatlog.md) | Source 1 and Source 2 combat log entry decoding and dispatch |

## Removed compatibility modules

Root-level compatibility modules from earlier releases, such as `gem.reader`,
`gem.models`, `gem.map_context`, `gem.reports`, and `gem.replay_fetch`, have
been removed. Use the canonical grouped modules documented above.
