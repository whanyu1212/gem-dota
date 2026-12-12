# Guides

Practical guides for parsing Dota 2 Source 2 `.dem` replays with gem's Python API, CLI,
and lower-level parser hooks.

If you do not have a replay file yet, fetch one by match ID with
`gem.fetch_replay(match_id, "replays/")`, download one from
[OpenDota](https://www.opendota.com), or use replays saved by the Dota 2 client under
**Watch → Recent Games**.

## Getting started

<div class="guide-grid">
  <a class="guide-card" href="/guides/01_quickstart">
    <span class="guide-card-title">Quickstart</span>
    <span class="guide-card-desc">Install gem, fetch and parse a replay, and export to DataFrames, JSON, or Parquet.</span>
  </a>
  <a class="guide-card" href="/guides/04_match_data">
    <span class="guide-card-title">Full Match Data</span>
    <span class="guide-card-desc">Walk through <code>ParsedMatch</code>, <code>ParsedPlayer</code>, objectives, wards, runes, and visibility.</span>
  </a>
  <a class="guide-card" href="/guides/05_timeseries">
    <span class="guide-card-title">Time Series and DataFrames</span>
    <span class="guide-card-desc">Work with flat pandas tables, advantage curves, hero vitals, and multi-replay Parquet.</span>
  </a>
</div>

## Analyzing matches

<div class="guide-grid">
  <a class="guide-card" href="/guides/03_combat_log">
    <span class="guide-card-title">Combat Log</span>
    <span class="guide-card-desc">Filter damage, kills, summon attribution, healing, abilities, wards, and buybacks.</span>
  </a>
  <a class="guide-card" href="/guides/06_fights">
    <span class="guide-card-title">Fight Detection</span>
    <span class="guide-card-desc">Use gem's spatial fight windows, regroup with <code>find_fights()</code>, or read OpenDota teamfights.</span>
  </a>
  <a class="guide-card" href="/guides/08_laning">
    <span class="guide-card-title">Laning Analysis</span>
    <span class="guide-card-desc">Read lane assignments, roaming flags, 10-minute efficiency, and lane gold/XP advantages.</span>
  </a>
  <a class="guide-card" href="/experimental/map-annotations">
    <span class="guide-card-title">Map Regions and Camps</span>
    <span class="guide-card-desc">Map coordinates to regions with <code>gem.region_of()</code> and inspect the neutral camp catalog.</span>
  </a>
</div>

## CLI and export

<div class="guide-grid">
  <a class="guide-card" href="/guides/09_cli">
    <span class="guide-card-title">CLI Reference</span>
    <span class="guide-card-desc">Run <code>parse</code> and parallel <code>batch</code> commands for summaries, JSON, and Parquet.</span>
  </a>
  <a class="guide-card" href="/guides/10_json_output">
    <span class="guide-card-title">JSON Output Shape</span>
    <span class="guide-card-desc">Inspect the versioned write-only JSON layout, slim stream flags, and embedded analysis.</span>
  </a>
</div>

## Extending the parser

<div class="guide-grid">
  <a class="guide-card" href="/architecture">
    <span class="guide-card-title">Architecture</span>
    <span class="guide-card-desc">See how the Rust decoding core, PyO3 bridge, and Python export layers fit together.</span>
  </a>
  <a class="guide-card" href="/guides/02_entity_state">
    <span class="guide-card-title">Entity State</span>
    <span class="guide-card-desc">Subscribe to raw entity lifecycle events and read typed schema fields via <code>ReplayParser</code>.</span>
  </a>
  <a class="guide-card" href="/guides/07_custom_extractors">
    <span class="guide-card-title">Custom Extractors</span>
    <span class="guide-card-desc">Attach custom Python callbacks when you need entity fields or events beyond <code>ParsedMatch</code>.</span>
  </a>
</div>

## Experimental analyses

Post-parse analyses that join multiple replay facts — farming routes, Roshan
conversions, smoke operations, fight positioning and timelines, and vision evidence —
live in [Experimental Features](../experimental/index.md).

## Going further

- **Interactive examples:** [Recipes](../cookbook/questions.md) answer concrete match questions with interactive figures and tested pandas scripts.
- **API signatures:** [Reference](../reference/index.md) documents every public function, dataclass, and module.
- **How decoding works:** [Parser Internals](../deep-dives/index.md) and the [Bits & Bytes Primer](../cookbook/bits-and-bytes-primer.md) cover Source 2 binary formats and protobufs.