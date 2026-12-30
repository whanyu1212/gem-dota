<p align="center">
  <img src="https://raw.githubusercontent.com/whanyu1212/gem-dota/main/site/public/gem-readme-banner-wordmark-subtitle-spaced.png" alt="gem: a Dota 2 replay parser for Python" width="860">
</p>

<p align="center">
  <strong>Turn Dota 2 replays into analysis-ready Python data.</strong><br>
  Parse Source 2 <code>.dem</code> files offline in seconds with a bundled Rust engine —
  into typed models, pandas DataFrames, JSON and Parquet.
</p>

<p align="center">
  <a href="https://pypi.org/project/gem-dota/"><img alt="PyPI version" src="https://img.shields.io/pypi/v/gem-dota.svg"></a>
  <a href="https://pypi.org/project/gem-dota/"><img alt="Python versions" src="https://img.shields.io/pypi/pyversions/gem-dota.svg"></a>
  <a href="https://github.com/whanyu1212/gem-dota/actions/workflows/ci.yml"><img alt="CI status" src="https://github.com/whanyu1212/gem-dota/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://codecov.io/gh/whanyu1212/gem-dota"><img alt="Coverage" src="https://codecov.io/gh/whanyu1212/gem-dota/graph/badge.svg"></a>
  <a href="https://github.com/whanyu1212/gem-dota/blob/main/LICENSE"><img alt="License" src="https://img.shields.io/badge/license-MIT-2ea44f"></a>
  <a href="https://www.greptile.com/?utm_source=oss_badge&amp;utm_medium=readme&amp;utm_campaign=greptile_for_open_source"><img alt="Greptile: The War on Bugs" src="https://www.greptile.com/badge.svg"></a>
</p>

<p align="center">
  <a href="https://whanyu1212.github.io/gem-dota/">Documentation</a> ·
  <a href="https://whanyu1212.github.io/gem-dota/guides/01_quickstart">Quickstart</a> ·
  <a href="https://whanyu1212.github.io/gem-dota/cookbook/questions">Recipes</a> ·
  <a href="https://whanyu1212.github.io/gem-dota/reference/">API reference</a> ·
  <a href="https://github.com/whanyu1212/gem-dota/blob/main/CHANGELOG.md">Changelog</a>
</p>

---

gem reads a replay the way the game recorded it: every entity update, combat-log
entry and chat event, rebuilt into one `ParsedMatch`. It runs offline, needs no API
keys, and handles both the old and new combat-log formats.

**Facts, not verdicts.** gem reports what happened: who was where, what they did,
what it cost and what followed. It doesn't score plays or decide whether a Roshan
"converted"; the [recipes](#recipes) show how to answer questions like that from the
facts, in code you can change.

**Patch 7.42** includes Bex & Bogg. The [historical state checks](https://github.com/whanyu1212/gem-dota/blob/main/benchmarks/state-corpus.md)
cover 127 replays across patches 7.39–7.42, with all 128 heroes represented.
If you find an edge case, please
[open an issue](https://github.com/whanyu1212/gem-dota/issues) with the match ID.

## Install

gem needs Python 3.10 or newer.

```bash
pip install gem-dota
# or with uv:
uv add gem-dota
```

Historical state export needs `pyarrow` for both Arrow and Parquet.
DataFrame Parquet export accepts either `pyarrow` or `fastparquet`
([engine notes](https://whanyu1212.github.io/gem-dota/reference/dataframes)).

The wheels include the Rust parser for CPython on Linux (x86-64 and ARM64),
macOS (Intel and ARM64), and Windows (x86-64). A source install needs a Rust
toolchain.

## Quickstart

```python
import gem

match = gem.parse("match.dem")

print(f"Score: {match.radiant_score}–{match.dire_score}")
for player in match.players:
    hero = gem.constants.hero_display(player.hero_name)
    print(f"{hero:20} {player.kills}/{player.deaths}/{player.assists}  {player.net_worth:,} NW")
```

No replay yet? `gem.fetch_replay(match_id, "replays/")` downloads and decompresses one
through OpenDota (Valve keeps replays for a limited time).

Prefer tables?

```python
frames = gem.parse_to_dataframe("match.dem")
frames["player_summary"]      # one row per player
frames["player_timeseries"]   # sampled gold, XP and net worth
frames["positions"]           # hero positions over time
frames["combat_log"]          # every normalized combat-log entry
```

Or the command line:

```bash
python -m gem match.dem
python -m gem match.dem --format json --output match.json
python -m gem batch replays/ --format parquet --output out/ --workers 4
```

Beyond the scoreboard:

```python
obs = [w for w in match.wards if w.ward_type == "observer"]
print(f"{len(obs)} observers placed; first in {gem.region_of(obs[0].x, obs[0].y)}")

for p in match.players:
    if p.buybacks:
        print(gem.constants.hero_display(p.hero_name), [bb.cost for bb in p.buybacks])

state = gem.hero_visibility_at(match, player_id=5, observing_team=2, tick=60_000)
```

## When to use gem

- **Want match histories, hero meta stats, or quick summaries without handling `.dem` files?** Use hosted platforms and APIs like [OpenDota](https://www.opendota.com), [STRATZ](https://stratz.com), or [Dotabuff](https://www.dotabuff.com) — they have already indexed millions of public matches.
- **Building a high-throughput parsing service in Go or on the JVM?** Use [Manta](https://github.com/dotabuff/manta) or [Clarity](https://github.com/skadistats/clarity).
- **Working in Python directly from `.dem` files?** That is what `gem` is for: offline analysis, private/scrim or unparsed replays, and tick-level facts (hero movement trails, exact ward positions, per-team fog visibility, per-source gold ledgers, buyback costs, smoke lifecycles, or custom entity hooks) straight into dataclasses, pandas DataFrames, and Parquet.

## What you get

| Domain | Examples |
|---|---|
| Match and players | Score, winner, duration, teams, K/D/A, level, GPM/XPM, final net worth |
| Draft and objectives | Picks and bans, towers, barracks, Roshan and the Aegis, Tormentors, building status |
| Combat | The normalized combat log, damage and healing, kills, ability and item use, fights |
| Economy | Gold, XP and net-worth curves, minute-aligned advantages, purchases, a per-player gold ledger, exact buyback costs |
| Map | Hero positions, map regions, neutral camps, lane heatmaps, wards, smoke groups, couriers, runes |
| Items | Final inventories, neutral-item finds, consumed upgrades, Roshan drops, banner plants |
| Lookups | Position, net worth or ability level at a tick, nearby heroes, the fight at a tick, hero visibility |
| Exports | Dataclasses, DataFrames, JSON, Parquet, parallel multi-replay batches |

<p align="center">
  <img src="https://raw.githubusercontent.com/whanyu1212/gem-dota/main/site/public/map-annotations.jpg" alt="gem's map regions and the 28 neutral camps drawn over the 7.41 map (camp catalog covers 7.41 and 7.42)" width="720">
  <br>
  <sub>gem's map model: the river, both halves, the lotus pools and all 28 neutral camps, drawn over the 7.41 map (the camp catalog covers both 7.41 and 7.42, checked against the replays).
  <code>gem.region_of(x, y)</code> labels any position.</sub>
</p>

Good entry points:

- `gem.parse()` → `ParsedMatch`; `gem.parse_many()` for parallel batches
- `gem.parse_to_dataframe()`, `gem.to_json()`, `gem.to_parquet()`
- `gem.find_player()`, `gem.position_at_tick()`, `gem.fight_at_tick()`, `gem.region_of()`
- `gem.fetch_replay()` to download and decompress a replay by match ID

To inspect the start of each fight across a [batch of replays](https://whanyu1212.github.io/gem-dota/reference/batch),
enable historical state on each match with `state=True`.

```python
import gem

for result in gem.parse_many("replays/", state=True):
    if result.match is None:
        print(result.path, result.error)
        continue
    for fight in result.match.fights:
        snapshot = result.match.at(tick=fight.start_tick)
        print(result.path, snapshot.game_time_str, len(snapshot.wards))
```

To check what Radiant could see before a fight, enable movement samples
and query the tick before it started. The team view keeps current sightings
separate from the last observed positions of hidden enemies.

```python
import gem

match = gem.parse("match.dem", state=gem.StateConfig(movement_hz=15))
for fight in match.fights:
    view = match.at(tick=fight.start_tick - 1, perspective="radiant")
    print(fight.start_tick, len(view.visible_enemies), len(view.last_seen_enemies))
```

## Recipes

The [historical state recipes](https://whanyu1212.github.io/gem-dota/cookbook/questions#game-state-and-decision-making)
use `match.at()` to compare health, mana and cooldowns at fight openings,
check Black King Bar just before a hero dies, and inspect what a courier
carried when it died. [Did they see the gank coming?](https://whanyu1212.github.io/gem-dota/cookbook/gank-warning)
walks through the victim team's view just before the first hit.

The [recipes](https://whanyu1212.github.io/gem-dota/cookbook/questions) answer one
question each from gem's facts and pandas. Each page includes a worked example
and the code to run on your own replays. Seven recipes (fights,
wards, lanes, lead, objectives, runes, and stacks) include interactive maps or timelines on
the docs site (try the [live fight player](https://whanyu1212.github.io/gem-dota/#fight-caption)):

<p align="center">
  <a href="https://whanyu1212.github.io/gem-dota/cookbook/fights">
    <img src="https://raw.githubusercontent.com/whanyu1212/gem-dota/main/site/public/fight-player-preview.jpg" alt="gem's interactive fight player showing hero positions, HP/mana bars, ability casts, damage lines, buybacks, and combat-log feed" width="760">
  </a>
  <br>
  <sub>Interactive fight player built from <code>gem.build_fight_timeline()</code>: packet-rate hero positions, HP and mana, casts, damage lines, buybacks, and fog visibility. <a href="https://whanyu1212.github.io/gem-dota/cookbook/fights">Try it live</a>.</sub>
</p>

- [Where were the fights, and who got the kills?](https://whanyu1212.github.io/gem-dota/cookbook/fights)
- [Where did each team ward, and what could the wards see?](https://whanyu1212.github.io/gem-dota/cookbook/wards)
- [How did each lane go?](https://whanyu1212.github.io/gem-dota/cookbook/lanes)
- [What moved the gold and XP lead?](https://whanyu1212.github.io/gem-dota/cookbook/lead)
- [When did each objective fall, and did teams convert their edges?](https://whanyu1212.github.io/gem-dota/cookbook/objectives)
- [Who took each rune, and what happened while a power rune lasted?](https://whanyu1212.github.io/gem-dota/cookbook/runes)
- [Who stacked each camp, who cleared it, and what did the stacks give?](https://whanyu1212.github.io/gem-dota/cookbook/stacks)
- [Did the Roshan team win the next fight?](https://whanyu1212.github.io/gem-dota/cookbook/roshan-next-fight) ·
  [How fast did each core farm from 10 to 20 minutes?](https://whanyu1212.github.io/gem-dota/cookbook/core-farm) ·
  [How often did a smoke lead to a kill?](https://whanyu1212.github.io/gem-dota/cookbook/smoke-to-kill)

The code lives in [`examples/cookbook/`](https://github.com/whanyu1212/gem-dota/tree/main/examples/cookbook):

```bash
python examples/cookbook/fights.py replays/*.dem
```

## Accuracy

gem's parser is checked against the
[Manta](https://github.com/dotabuff/manta), [Clarity](https://github.com/skadistats/clarity)
and [OpenDota](https://github.com/odota/parser) parsers at pinned revisions. On the
test replays and a 57-match patch 7.42 tournament + ranked corpus (November 2026),
its per-player totals (K/D/A, last hits, net worth, GPM/XPM, hero and tower
damage, healing, wards, stacks, runes, buybacks) and per-minute gold, XP, last-hit and
deny curves match OpenDota exactly. Replays with an embedded postgame summary give
exact final gold, net worth and spending; older or incomplete replays fall back to
replay-derived values, and fields whose absence means something stay `None`.

Some outputs are reconstructed rather than recorded:

- Farming routes, smoke analysis, fight positioning and Roshan records are
  [experimental](https://whanyu1212.github.io/gem-dota/experimental/): they join replay
  facts with documented, inspectable rules.
- A truncated or corrupt replay returns what was read, with `parse_error` and
  `truncated_at_tick` set.
- Healing Lotus pickups aren't in the replay's event stream.

See [Replay Edge Cases](https://whanyu1212.github.io/gem-dota/deep-dives/replay-edge-cases)
for the details.

## Performance

`gem.parse()` runs binary decoding, collectors, and post-parse assembly in Rust,
then constructs typed Python models and columnar DataFrames / streaming PyArrow
Parquet exports. `gem.parse_many()` releases the GIL across worker threads, and
`gem.parse_many_to_parquet()` scales across dedicated worker subprocesses while
keeping at most one replay active per worker.

Across a 63-match (`5.86 GiB`) corpus on GCE `c3-standard-8` (8 vCPUs):

- Single-worker `gem.parse()`: **85.22 s** (`70.4 MiB/s`, `1.33 s` median per match, `434.2 MiB` peak RSS — **1.64×** faster than v0.17.0 and **3.49×** faster than v0.16)
- 8-worker `gem.parse_many()`: **32.73 s** (`183.2 MiB/s`, `115.5 matches/min` — **1.35×** faster than v0.17.0 and **3.30×** faster than v0.16)
- 8-worker `gem.parse_many_to_parquet()`: **25.59 s** (`234.3 MiB/s`, `147.7 matches/min`; 4-worker `30.76 s` is **7.44×** faster than v0.16's `228.80 s`)

See [Parser Performance](https://whanyu1212.github.io/gem-dota/deep-dives/parser-performance)
for the full GCE cross-parser study (`gem`, `source2-demo`, `manta`, `clarity`,
and `odota/parser`) and the earlier
[v0.16 Rust cutover benchmark](https://whanyu1212.github.io/gem-dota/deep-dives/parser-performance#rust-cutover).

## Documentation

- [Quickstart](https://whanyu1212.github.io/gem-dota/guides/01_quickstart) and the
  [guides](https://whanyu1212.github.io/gem-dota/guides/) (entity state, combat log,
  DataFrames, fights, laning, the CLI, JSON output)
- [Recipes](https://whanyu1212.github.io/gem-dota/cookbook/questions)
- [API reference](https://whanyu1212.github.io/gem-dota/reference/)
- [Architecture](https://whanyu1212.github.io/gem-dota/architecture) and
  [parser internals](https://whanyu1212.github.io/gem-dota/deep-dives/); new to replay
  internals? Start with the
  [Bits & Bytes Primer](https://whanyu1212.github.io/gem-dota/cookbook/bits-and-bytes-primer)
- [Map regions and camps](https://whanyu1212.github.io/gem-dota/experimental/map-annotations)

## Development

```bash
git clone https://github.com/whanyu1212/gem-dota.git
cd gem-dota
uv sync --group dev

uv run pytest                                   # fast suite
uv run pytest -m "integration and not network"  # full replays (sync them first)
uv run ruff check . && uv run mypy src/gem/
```

Contributions are welcome: [CONTRIBUTING.md](https://github.com/whanyu1212/gem-dota/blob/main/CONTRIBUTING.md)
has the workflow and PR checklist. Parser changes are checked against the upstream
revisions pinned in [`upstream-refs.lock.json`](https://github.com/whanyu1212/gem-dota/blob/main/upstream-refs.lock.json)
(see [CLAUDE.md](https://github.com/whanyu1212/gem-dota/blob/main/CLAUDE.md)) and come
with focused regression tests.

## Acknowledgements

gem builds on years of open work by the Dota replay community:
[Manta](https://github.com/dotabuff/manta),
[Clarity](https://github.com/skadistats/clarity),
the [OpenDota parser](https://github.com/odota/parser),
[dotaconstants](https://github.com/odota/dotaconstants) and
[SteamTracking/Protobufs](https://github.com/SteamTracking/Protobufs). No source code
was copied from these projects: they are the references used to understand the protocol
and to validate gem's own implementation. See
[THIRD_PARTY_LICENSES](https://github.com/whanyu1212/gem-dota/blob/main/THIRD_PARTY_LICENSES)
for license texts.

gem is named after the **Gem of True Sight**: it reveals the match hidden in the
replay's bytes.

<p align="center">
  <a href="https://github.com/sponsors/whanyu1212"><img alt="Sponsor gem" src="https://img.shields.io/badge/Sponsor-GitHub-ea4aaa?logo=github"></a>
</p>
