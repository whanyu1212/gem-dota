# Parser Internals

A maintainer-oriented map of how gem turns Source 2 `.dem` bytes into
`ParsedMatch`, covering entity decoding, protobuf wire formats, replay edge
cases, and performance benchmarks.

## How entities are decoded

Follow one entity update from raw bits to typed values, plus the string tables
they depend on:

<div class="guide-grid">
  <a class="guide-card" href="/deep-dives/entity-schema">
    <span class="guide-card-kicker">Part 1</span>
    <span class="guide-card-title">The Schema</span>
    <span class="guide-card-desc">How <code>DEM_SendTables</code> builds the serializer and field tree for every networked class.</span>
  </a>
  <a class="guide-card" href="/deep-dives/entity-field-paths">
    <span class="guide-card-kicker">Part 2</span>
    <span class="guide-card-title">Field Paths</span>
    <span class="guide-card-desc">Huffman-coded path operations that name which fields changed in a delta update.</span>
  </a>
  <a class="guide-card" href="/deep-dives/entity-field-decoders">
    <span class="guide-card-kicker">Part 3</span>
    <span class="guide-card-title">Field Decoders</span>
    <span class="guide-card-desc">Type-dispatched decoders for varints, quantized floats, coordinates, and handles.</span>
  </a>
  <a class="guide-card" href="/deep-dives/entity-field-state">
    <span class="guide-card-kicker">Part 4</span>
    <span class="guide-card-title">Field State</span>
    <span class="guide-card-desc">How <code>read_fields()</code> writes decoded values into the nested <code>FieldState</code> tree.</span>
  </a>
  <a class="guide-card" href="/deep-dives/entity-lifecycle">
    <span class="guide-card-kicker">Part 5</span>
    <span class="guide-card-title">Entity Lifecycle</span>
    <span class="guide-card-desc">Create, update, PVS enter/leave, and delete transitions in <code>EntityManager</code>.</span>
  </a>
  <a class="guide-card" href="/deep-dives/string-tables">
    <span class="guide-card-kicker">Shared state</span>
    <span class="guide-card-title">String Tables</span>
    <span class="guide-card-desc">Key-history compression, <code>instancebaseline</code> defaults, and <code>CombatLogNames</code>.</span>
  </a>
</div>

## Protobuf & wire format

<div class="guide-grid">
  <a class="guide-card" href="/cookbook/bits-and-bytes-primer">
    <span class="guide-card-title">Bits &amp; Bytes Primer</span>
    <span class="guide-card-desc">LSB-first bits, varints, masks, and quantized floats explained from real replay bytes.</span>
  </a>
  <a class="guide-card" href="/cookbook/proto-parsing-pipeline">
    <span class="guide-card-title">How Proto Parsing Works</span>
    <span class="guide-card-desc">Outer <code>CDemo*</code> envelopes, inner packet framing, and where entity bitstreams begin.</span>
  </a>
  <a class="guide-card" href="/cookbook/proto-files">
    <span class="guide-card-title">The Proto Files gem Uses</span>
    <span class="guide-card-desc">All 84 Valve <code>.proto</code> files mapped, with details on the 9 files gem decodes.</span>
  </a>
  <a class="guide-card" href="/cookbook/proto-fields/">
    <span class="guide-card-title">Proto Field Atlas</span>
    <span class="guide-card-desc">Generated field-by-field reference of every message and enum in Valve's snapshot.</span>
  </a>
</div>

## Edge cases, performance & Rust engine

<div class="guide-grid">
  <a class="guide-card" href="/deep-dives/replay-edge-cases">
    <span class="guide-card-title">Replay Edge Cases</span>
    <span class="guide-card-desc">Duplicate hero entities, truncation, build drift, and inference limits.</span>
  </a>
  <a class="guide-card" href="/deep-dives/parser-performance">
    <span class="guide-card-title">Parser Performance</span>
    <span class="guide-card-desc">Cross-parser GCE corpus benchmarks, throughput progression, and memory measurements.</span>
  </a>
  <a class="guide-card" href="/benchmarks/2026-12-06-rust-cutover/">
    <span class="guide-card-title">Rust Cutover Benchmark</span>
    <span class="guide-card-desc">Before-and-after measurements from moving decoding and assembly into <code>gem-core</code>.</span>
  </a>
  <a class="guide-card" href="/deep-dives/rust-kernel-plan">
    <span class="guide-card-title">Rust Kernel Plan</span>
    <span class="guide-card-desc">Design record of the native engine architecture and how the original proposal evolved.</span>
  </a>
</div>

## Pipeline

`gem.parse()` runs binary decoding, collectors, and post-parse assembly in
Rust (`crates/gem-core/`) before PyO3 materializes `ParsedMatch`. The pure-Python
modules below implement the same pipeline for custom `ReplayParser` callbacks
and protocol reference tests:

```text
.dem bytes
  -> binary/stream.py
  -> parser.py
  -> schema/sendtable/
  -> state/string_table.py + state/entities.py
  -> state/game_events.py + combat/log.py
  -> extractors/
  -> combat/aggregator.py + results/assembly.py
  -> ParsedMatch / DataFrames / JSON / Parquet
```

## Layer Responsibilities

| Layer | What it owns | Source |
|---|---|---|
| Stream | Validates `PBDEMS2`, reads outer records, strips compression flags, decompresses payloads | [DemoStream](../reference/stream.md) |
| Parser | Decodes `CDemo*` envelopes, unpacks inner messages, orders state updates, routes callbacks | [ReplayParser](../reference/parser.md) |
| Send tables | Builds serializer schemas and field models used for entity delta decoding | [The Schema](entity-schema.md), [Send Tables](../reference/sendtable.md) |
| State | Maintains string tables, instance baselines, entity lifecycle, handles, and field access | [Entities](../reference/entities.md) |
| Events | Normalizes Source 1 events, Source 2 combat entries, chat, match metadata, and neutral item messages | [Combat Log](../reference/combatlog.md) |
| Extractors | Converts entity/event streams into players, objectives, wards, couriers, draft, intervals, and derived fight/lane records | [Extractors](../reference/extractors/) |
| Assembly | Merges extractor state into `ParsedMatch`, OpenDota-shaped outputs, and DataFrame projections | [Models](../reference/models.md) |

## Parser Flow

`ReplayParser` is the low-level driver. Most users should call `gem.parse()`, but the
parser is still the extension point for custom extractors.

The parser reads outer messages in stream order, then decodes packet payloads into inner
messages. It applies string-table and server-info messages before packet-entity deltas so
entity updates can resolve baselines, names, and class metadata correctly. Combat log,
chat, match metadata, and neutral-item messages are dispatched through typed callbacks.

Important parser state includes:

- `match_id`, `game_mode`, `leagueid`, `radiant_win`, and `match_metadata`
- `game_start_tick`, `game_time_s`, `combat_log_time_s`, and `duration_s`
- `parse_error` and `truncated_at_tick` for partial parses
- callback hooks such as `on_entity`, `on_tick_start`, `on_combat_log_entry`,
  `on_chat_message`, `on_chat_event`, `on_neutral_item_found`, `on_game_start`,
  and `on_game_end`

For custom callback usage, see [Writing Custom Extractors](../guides/07_custom_extractors.md).

## Stability Notes

Replay internals are intentionally not treated as a stable public API. Private constants,
message IDs, fixture row counts, and helper methods can change when Valve changes replay
schemas or when gem improves OpenDota parity.

Stable documentation should live in:

- [Architecture](../architecture.md) for module boundaries
- [Guides](../guides/) for consumer workflows
- [API Reference](../reference/) for generated source-linked signatures
- [Replay Edge Cases](replay-edge-cases.md) for ambiguity, truncation, and inference limits