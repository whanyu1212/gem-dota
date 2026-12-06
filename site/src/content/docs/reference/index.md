# API Reference

Auto-generated from source docstrings. All public classes and functions follow
[Google-style docstrings](https://google.github.io/styleguide/pyguide.html#38-comments-and-docstrings).

## Public API and output

| Module | Contents |
|---|---|
| [Public API](api.md) | `parse()`, `find_player()`, JSON, DataFrame, and Parquet helpers |
| [Models](models.md) | `ParsedMatch`, `ParsedPlayer`, output dataclasses |
| [DataFrames](dataframes.md) | `parse_to_dataframe()`, `to_parquet()`, `to_json()`, `to_dict()` — export to pandas, Parquet, or JSON |
| [Batch](batch.md) | `parse_many()`, `parse_many_to_parquet()`, `read_parquet_table()` — parallel multi-replay processing (`parse_many_to_dataframe()` is deprecated) |
| [Analysis Helpers](analysis.md) | Spatial, combat, vision, regions, farming, smoke, and Roshan helpers |
| [Catalog](catalog.md) | Grouped hero, item, ability, league, XP, and map-data lookups |
| [Constants](constants.md) | Compatibility facade for `hero_display()`, `item_display()`, name lookups |
| [Reference Values (Enums)](enums.md) | Team, game-mode, lobby-type, and other integer-code tables |
| [Results Assembly](assembly.md) | Assembles extractor output into `ParsedMatch` |
| [Combat Aggregator](combat_aggregator.md) | Per-player combat stat aggregation |

## Extractors

| Module | Contents |
|---|---|
| [Overview](extractors/index.md) | How extractors attach to the parser |
| [Players](extractors/players.md) | Hero/player snapshots, time series, runes |
| [Objectives](extractors/objectives.md) | Towers, barracks, Roshan, Tormentors |
| [Wards](extractors/wards.md) | Ward placements with coordinates |
| [Courier](extractors/courier.md) | Courier state per tick |
| [Draft](extractors/draft.md) | Pick and ban events |
| [Lane](extractors/lane.md) | Lane role from the 10-minute position heatmap |
| [Fights](extractors/fights.md) | Fight window detection |
| [Runes](extractors/runes.md) | Rune spawns, pickups, bottles, and denials |
| [Neutral Camps](extractors/neutral_camps.md) | Neutral spawners, creep lifetimes, and stack credits |

## Core parsing modules

| Module | Contents |
|---|---|
| [ReplayParser](parser.md) | Top-level parse driver — wires all subsystems |
| [DemoStream](stream.md) | Outer message stream iterator |
| [BitReader](reader.md) | Low-level bit/byte/varint reader |
| [Send Tables](sendtable.md) | Serializer tree — `parse_send_tables`, `Serializer`, `Field` |
| [Field Decoders](field_decoder.md) | Type → decoder dispatch, `QuantizedFloatDecoder` |
| [Field Paths](field_path.md) | Huffman field path decoder, `FieldPath` |
| [Field State](field_state.md) | `read_fields` and the `FieldState` value tree |
| [String Tables](string_table.md) | Table creation, updates, key-history decoder |
| [Entities](entities.md) | Entity lifecycle, `EntityOp`, typed field accessors |
| [Game Events](game_events.md) | Game event schema registration and typed dispatch |
| [Combat Log](combatlog.md) | Combat log entry decoding and dispatch |

## Removed compatibility modules

Root-level compatibility modules from earlier releases, such as `gem.reader`,
`gem.models`, `gem.map_context`, and `gem.replay_fetch`, have been removed.
Use the canonical grouped modules documented above.
