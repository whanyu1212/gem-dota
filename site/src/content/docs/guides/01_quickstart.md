# Quickstart

Get from installation to useful replay data with gem's high-level Python API.

## Install

::: code-group
```bash [pip]
pip install gem-dota
```

```bash [uv]
uv add gem-dota
```

```bash [poetry]
poetry add gem-dota
```
:::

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
under **Watch → Recent Games**.

## Parse a match

```python
import gem
from gem.constants import hero_display

match = gem.parse("replays/8974053011.dem")

winner = "Radiant" if match.radiant_win else "Dire" if match.radiant_win is False else "?"
print(f"Match {match.match_id} | {match.duration / 60:.1f} min | winner: {winner}")

for player in match.players:
    print(
        f"{hero_display(player.hero_name):<18}"
        f" KDA {player.kills}/{player.deaths}/{player.assists}"
        f" NW {player.net_worth:>6,}"
        f" LH/DN {player.last_hits}/{player.denies}"
    )
```

Output on match `8974053011` (MOUZ vs Natus Vincere):

```text
Match 8974053011 | 38.0 min | winner: Dire
Dazzle             KDA 0/10/3 NW  8,204 LH/DN 45/3
Underlord          KDA 0/10/4 NW 15,905 LH/DN 291/14
Ember Spirit       KDA 2/7/3 NW 14,928 LH/DN 251/3
Bounty Hunter      KDA 0/10/3 NW  5,507 LH/DN 31/0
Lifestealer        KDA 3/4/2 NW 20,847 LH/DN 340/16
Razor              KDA 13/0/12 NW 29,925 LH/DN 460/14
Huskar             KDA 13/2/10 NW 22,705 LH/DN 320/18
Dark Seer          KDA 6/1/20 NW 24,119 LH/DN 355/5
Dark Willow        KDA 4/3/24 NW 13,085 LH/DN 66/0
Winter Wyvern      KDA 5/1/21 NW 12,325 LH/DN 61/0
```

`gem.parse()` returns a `ParsedMatch`. Most consumers can stay at this level and work
with fields such as `match.players`, `match.combat_log`, `match.wards`,
`match.fights`, `match.opendota_teamfights`, `match.draft`, `match.runes`,
`match.radiant_gold_adv`, and `match.game_clock` (pause-aware tick ↔ in-game time).
For the bundled post-parse analyses (farming routes, Roshan conversions, smoke
operations, and fight positioning), call `gem.analyze(match)`.

## Find one player

```python
razor = gem.find_player(match, "Razor")

if razor:
    print(razor.hero_name)       # "npc_dota_hero_razor"
    print(razor.kills, razor.deaths, razor.assists)
    print(razor.damage_by_type)
```

`find_player()` accepts display names (`"Anti-Mage"`), loose names (`"anti mage"`), and
full NPC names (`"npc_dota_hero_antimage"`).

## Export data

::: code-group
```python [DataFrames]
import gem

frames = gem.parse_to_dataframe("replays/8974053011.dem")

print(sorted(frames))
print(frames["player_summary"].head())
print(frames["combat_log"].head())
```

```python [JSON]
import gem

json_str = gem.parse_to_json("replays/8974053011.dem", indent=2)

match = gem.parse("replays/8974053011.dem")
data = gem.to_dict(match)
```

```python [Parquet]
import gem

# Requires pyarrow or fastparquet
paths = gem.parse_to_parquet("replays/8974053011.dem", output_dir="./out")
print(paths[:3])
```
:::

- **DataFrames** are flat pandas tables starting with `match_id`, suited for notebooks
  and ML pipelines. Pass `include=["analysis"]`, `include=["gold_ledger"]`, or
  `include=["opendota"]` for optional table groups — see
  [Time Series and DataFrames](05_timeseries.md).
- **JSON** is a strict, write-only interchange format mirroring `ParsedMatch` — see
  [JSON Output Shape](10_json_output.md).
- **Parquet** writes one file per DataFrame table (requires `pyarrow` or `fastparquet`).
  For folders of replays, use `gem.parse_many_to_parquet()` and
  `gem.read_parquet_table()`.

## Command line

```bash
# Match summary
python -m gem replays/8974053011.dem

# JSON to stdout
python -m gem replays/8974053011.dem --format json > match.json

# Parquet files
python -m gem parse replays/8974053011.dem --format parquet --output ./out

# Batch parse a folder in parallel
python -m gem batch replays/ --format parquet --output ./out --workers 4
```

See the [CLI Reference](09_cli.md) for all options.

## See it in action

Once you have a replay parsed, browse the [Recipes](../cookbook/questions.md) for
tested pandas scripts and interactive figures answering concrete match questions
(fights, objectives, gold lead, lanes, wards, runes, and camp stacks).