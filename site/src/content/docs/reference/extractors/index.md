# Extractors

Extractors accumulate structured match data during parsing. When you call
`gem.parse()`, the Rust engine (`crates/gem-core/src/collectors/`) runs the
native equivalents of these collectors automatically; the Python extractors
documented here attach to `ReplayParser` for custom callbacks and protocol
reference tests.

| Extractor / helpers | Module | What it collects |
|---|---|---|
| [`PlayerExtractor`](players.md) | `gem.extractors.players` | Hero/player state snapshots, time series, inventories, and gold ledger |
| [`ObjectivesExtractor`](objectives.md) | `gem.extractors.objectives` | Tower kills, barracks, Roshan kills, Tormentor kills, shrines, Aegis, and banners |
| [`WardsExtractor`](wards.md) | `gem.extractors.wards` | Observer and sentry ward placements, coordinates, expiry, and dewards |
| [`RuneExtractor`](runes.md) | `gem.extractors.runes` | Every rune: spawn, type, position, pickup, bottle, and denial |
| [`NeutralCampExtractor`](neutral_camps.md) | `gem.extractors.neutral_camps` | Neutral spawners, creep lifetimes, and stack credits |
| [`CourierExtractor`](courier.md) | `gem.extractors.courier` | Courier state snapshots per tick |
| [`DraftExtractor`](draft.md) | `gem.extractors.draft` | Captains Mode team-attributed picks/bans and All Pick global bans/picks |
| [`detect_fights()` / `detect_opendota_teamfights()`](fights.md) | `gem.extractors.fights` | Spatial fight windows and OpenDota-exact teamfight windows |
| [`classify_lane()` / `lane_for_world()`](lane.md) | `gem.extractors.lane` | Lane role from 10-minute position heatmaps and world-coordinate lane lookup |

`detect_fights()`, `detect_opendota_teamfights()`, `classify_lane()`, and
`lane_for_world()` are pure post-parse functions — they can be called directly
without attaching to `ReplayParser`.
