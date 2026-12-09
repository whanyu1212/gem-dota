# Quickstart

Get from installation to useful replay data with the high-level Python API.

## Install

```bash
pip install gem-dota
```

Or with `uv`:

```bash
uv add gem-dota
```

::: info Requirements
Python 3.10 or later is required. The import name is `gem`. Prebuilt wheels bundle
the Rust engine for Linux (x86-64/ARM64), macOS (Intel/ARM64), and Windows
(x86-64); only building from source requires a Rust toolchain.
:::

## Get a replay

`gem.parse()` expects a decompressed Source 2 `.dem` replay file.

The quickest way to grab one by match ID is `gem.fetch_replay()`, which downloads and
decompresses a replay from OpenDota / the Valve CDN (Valve retains public replays for a
limited time):

```python
import gem

path = gem.fetch_replay(8974053011, "replays/")
```

You can also download replays manually from [OpenDota](https://www.opendota.com) by
opening a match and clicking "Download Replay", or use replays saved by the Dota 2 client
under **Watch -> Recent Games**.

## Parse a match

```python
import gem
from gem.constants import hero_display

match = gem.parse("my_replay.dem")

winner = "Radiant" if match.radiant_win else "Dire" if match.radiant_win is False else "?"
print(f"Match {match.match_id} | {match.duration_minutes:.1f} min | winner: {winner}")

for player in match.players:
    print(
        f"{hero_display(player.hero_name):<18}"
        f" KDA {player.kills}/{player.deaths}/{player.assists}"
        f" NW {player.net_worth:>6,}"
        f" LH/DN {player.last_hits}/{player.denies}"
    )
```

`gem.parse()` returns a `ParsedMatch`. Most consumers can stay at this level and work
with fields such as `match.players`, `match.combat_log`, `match.wards`,
`match.fights`, `match.opendota_teamfights`, `match.draft`, and
`match.radiant_gold_adv`.

## Find one player

```python
axe = gem.find_player(match, "Axe")

if axe:
    print(axe.hero_name)
    print(axe.kills, axe.deaths, axe.assists)
    print(axe.damage_by_type)
```

`find_player()` accepts display names (`"Anti-Mage"`), loose names (`"anti mage"`), and
full NPC names (`"npc_dota_hero_antimage"`).

## Export data

### JSON

```python
json_str = gem.parse_to_json("my_replay.dem", indent=2)

match = gem.parse("my_replay.dem")
data = gem.to_dict(match)
```

Use JSON when you want the full nested `ParsedMatch` shape.

### DataFrames

```python
frames = gem.parse_to_dataframe("my_replay.dem")

print(sorted(frames))
print(frames["player_summary"].head())
print(frames["combat_log"].head())
```

Use DataFrames for pandas, notebooks, and ML pipelines. Every table is flat and starts
with a `match_id` column. Common tables include `player_summary` (one row per player),
`player_timeseries`, `players_minute`, `positions`, `combat_log`, `wards`,
`objectives`, `fights`, `neutral_item_finds`, and per-player event logs. Pass
`include=["analysis"]`, `include=["gold_ledger"]`, or `include=["opendota"]` for
the optional post-parse analysis, gold ledger, and OpenDota-shaped tables; see
[Time-Series & DataFrames](05_timeseries.md).

### Parquet

::: info Parquet dependency
Parquet output requires an optional engine: install `pyarrow` or `fastparquet`.
:::

```python
paths = gem.parse_to_parquet("my_replay.dem", output_dir="./out")
print(paths[:3])
```

## Command line

```bash
# Match summary
python -m gem my_replay.dem

# JSON to stdout
python -m gem my_replay.dem --format json > match.json

# Parquet files
python -m gem parse my_replay.dem --format parquet --output ./out

# Batch parse a folder
python -m gem batch replays/ --format parquet --output ./out --workers 4
```

See the [CLI Reference](09_cli.md) for all options.

## Next steps

| Task | Read |
|---|---|
| Inspect every `ParsedMatch` field | [Full Match Data](04_match_data.md) |
| Work with pandas tables and time series | [Time-Series & DataFrames](05_timeseries.md) |
| Analyze combat log events | [Combat Log](03_combat_log.md) |
| Work with fight windows | [Fight Detection](06_fights.md) |
| Build custom parser callbacks | [Custom Extractors](07_custom_extractors.md) |
| Understand parser internals | [Parser Internals](../deep-dives/index.md) |
