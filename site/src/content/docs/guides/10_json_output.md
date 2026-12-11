# JSON Output Shape

`gem.to_json()` and `gem.parse_to_json()` serialize the `ParsedMatch` object returned by
`gem.parse()` as strict, versioned JSON. Use JSON for API responses, web tools, archived
snapshots, and downstream systems that do not use pandas.

::: code-group
```python [Python]
import gem

json_str = gem.parse_to_json("my_replay.dem")

match = gem.parse("my_replay.dem")
json_str = gem.to_json(match, indent=2)
data = gem.to_dict(match)  # the same match fields as a plain dict, without metadata
```

```bash [CLI]
# Compact by default; pass --indent N to pretty-print
python -m gem my_replay.dem --format json > match.json
python -m gem my_replay.dem --format json --analysis --output match.json
python -m gem my_replay.dem --format json --no-combat-log --no-entity-visibility --output summary.json
```
:::

::: info Write-only interchange format
JSON output is write-only (`gem.load_json()` and `gem.from_dict()` were removed in v0.18).
When you need a `ParsedMatch` in Python, call `gem.parse()` directly on the `.dem` file
(the bundled Rust engine parses a typical match in ~1.3 s). For reusable tabular storage
across many matches, export Parquet with `gem.to_parquet()` / `gem.parse_many_to_parquet()`
and read back with `gem.read_parquet_table()`.
:::

## Controlling payload size (raw streams)

By default, `to_json()` writes every serializable field on `ParsedMatch`, including the
high-volume `combat_log` and `entity_visibility_events` streams. On a typical match those
two top-level arrays account for ~90–95% of the JSON payload.

When a consumer only needs match metadata, player summaries/curves, fights, objectives,
wards, runes, and analysis results, omit the raw streams before serialization:

::: code-group
```python [Python]
# Skip both raw streams (~90–95% smaller, ~10× faster to serialize):
slim = gem.to_json(
    match,
    include_combat_log=False,
    include_entity_visibility=False,
)

# One call from a replay path:
slim = gem.parse_to_json(
    "my_replay.dem",
    include_combat_log=False,
    include_entity_visibility=False,
)
```

```bash [CLI]
python -m gem parse my_replay.dem --format json \
    --no-combat-log --no-entity-visibility --output match_slim.json
```
:::

- Excluded streams are omitted as top-level keys (not written as `[]`), so consumers can
  tell the difference between an excluded stream and an empty match.
- Per-player event logs (`kills_log`, `purchase_log`, `runes_log`, `buyback_log`) and
  `hero_visibility_events` remain included.
- Internal provenance and lookup caches (`_match_details_fields`,
  `ParsedPlayer._ability_snapshots`) are never serialized.

## Including analysis results

`gem.analyze(match)` runs every default post-parse analysis (smoke lifecycles, Roshan
conversions, farming routes, and fight positioning) and returns a
`MatchAnalysis`. Pass it to `to_json()` to embed the results under an `analysis` key:

```python
analysis = gem.analyze(match)
json_str = gem.to_json(match, analysis=analysis)

# One call from a replay path:
json_str = gem.parse_to_json("my_replay.dem", analyze=True)
```

## Versioning and strict JSON

Every `to_json()` payload carries `schema_version` (currently `4`) and `gem_version`
beside the match fields:

- `schema_version` (`gem.SCHEMA_VERSION`) tracks breaking changes to the JSON layout for
  downstream consumers.
- Output is strict JSON (`allow_nan=False`): `NaN` and infinite floats raise `ValueError`
  instead of being written as non-standard literals.

## Top-level shape

The top-level object mirrors `ParsedMatch`, plus the version keys and the optional
`analysis` section:

```json
{
  "schema_version": 4,
  "gem_version": "0.18.0",
  "match_id": 8461735141,
  "game_mode": 2,
  "leagueid": 18324,
  "radiant_win": true,
  "duration": 3264,
  "radiant_score": 31,
  "dire_score": 18,
  "players": [],
  "draft": [],
  "combat_log": [],
  "wards": [],
  "objectives": [],
  "fights": [],
  "opendota_teamfights": [],
  "smoke_events": [],
  "neutral_item_finds": [],
  "radiant_gold_adv": [],
  "radiant_xp_adv": [],
  "analysis": {}
}
```

The actual output includes more fields than this abbreviated example. For the generated
model documentation, see the [Models API Reference](../reference/models.md).

## Players

`players` contains one object per player slot, ordered 0-4 for Radiant and 5-9 for Dire.

```json
{
  "player_id": 0,
  "hero_name": "npc_dota_hero_sven",
  "player_name": "Ame",
  "team": 2,
  "kills": 11,
  "deaths": 0,
  "assists": 3,
  "net_worth": 37348,
  "last_hits": 605,
  "denies": 32,
  "lane_role": 1,
  "damage_by_type": {
    "physical": 8920,
    "magical": 12340,
    "pure": 450
  },
  "purchase_log": [],
  "position_log": []
}
```

Use `gem.constants.hero_display()` or `gem.catalog.hero_display()` to turn internal hero
NPC names into display names.

## Event arrays

Most match events are arrays of records:

| Field | Contents |
|---|---|
| `combat_log` | Normalized damage, death, heal, item, ability, modifier, gold, XP, rune, and buyback events (omit with `include_combat_log=False`) |
| `draft` | Picks and bans in replay order |
| `wards` | Observer and sentry placements with coordinates |
| `objectives` | OpenDota-shaped objective timeline |
| `towers`, `barracks`, `roshans`, `tormentors`, `shrines` | Typed Gem objective lists |
| `fights` | Gem fight windows with richer participant stats |
| `opendota_teamfights` | OpenDota-compatible teamfight windows |
| `smoke_events` | Smoke activations with grouped heroes and exact per-member modifier lifecycles |
| `neutral_item_finds` | Neutral item find user messages |
| `hero_visibility_events` | Authoritative change-only visibility transitions for canonical player heroes |
| `entity_visibility_events` | Packet-boundary visibility transitions for networked Dota NPCs (omit with `include_entity_visibility=False`) |
| `vision_modifiers` | Vision-relevant modifier applications with semantic, lifecycle, pairing, and provenance evidence |
| `vision_modifier_pairing_issues` | Ambiguous or orphan modifier removals that were not force-paired |

## Combat log entries

Combat log records share one schema. `log_type` tells you which fields are meaningful for
that row.

```json
{
  "tick": 25969,
  "log_type": "DAMAGE",
  "attacker_name": "npc_dota_hero_sven",
  "target_name": "npc_dota_hero_pangolier",
  "inflictor_name": "sven_storm_bolt",
  "value": 58,
  "attacker_is_hero": true,
  "target_is_hero": true,
  "damage_type": "magical"
}
```

Common `log_type` values include `DAMAGE`, `DEATH`, `HEAL`, `ITEM`, `PURCHASE`,
`ABILITY`, `MODIFIER_ADD`, `MODIFIER_REMOVE`, `GOLD`, `XP`, `PICKUP_RUNE`, and
`BUYBACK`.

## JSON vs DataFrames

Use JSON when you need the complete nested match object, including per-player dicts,
fight player breakdowns, and evidence lists. Use `gem.parse_to_dataframe()` when you
want flat, analysis-ready tables with a fixed schema that concatenate across replays.

```python
frames = gem.parse_to_dataframe("my_replay.dem", include=["opendota"])

summary = frames["player_summary"]
combat = frames["combat_log"]
teamfights = frames["opendota_teamfights"]
```

See [Time-Series & DataFrames](05_timeseries.md) for the table list and export examples.
