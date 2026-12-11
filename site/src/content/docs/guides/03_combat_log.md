# Combat Log

The combat log records every meaningful game event at the entry level: damage, heals,
kills, ability uses, item uses, gold and XP changes, ward placements, runes, and
buybacks. This guide shows how to filter `match.combat_log` and derive common
statistics.

For how combat log messages are routed during replay decoding, see
[How Proto Parsing Works](../cookbook/proto-parsing-pipeline.md).

## Reading combat log entries

`gem.parse()` decodes the full combat log in the Rust engine and exposes it as
`match.combat_log` (a list of `CombatLogEntry` records in arrival order). If you are
writing a custom streaming callback with the lower-level Python `ReplayParser`, you can
subscribe to entries as they arrive instead.

::: code-group
```python [gem.parse() (recommended)]
import gem

match = gem.parse("my_replay.dem")

for entry in match.combat_log[:10]:
    print(entry.tick, entry.log_type, entry.attacker_name, "->", entry.target_name)
```

```python [DataFrame]
import gem

frames = gem.parse_to_dataframe("my_replay.dem")
combat = frames["combat_log"]

print(combat[["tick", "log_type", "attacker_name", "target_name", "value"]].head(10))
```

```python [ReplayParser (streaming)]
from gem.parser import ReplayParser

parser = ReplayParser("my_replay.dem")

def on_entry(entry):
    print(entry.tick, entry.log_type, entry.attacker_name, "->", entry.target_name)

parser.on_combat_log_entry(on_entry)
parser.parse()
```
:::

All examples below work on `match.combat_log` from `gem.parse()`. The same
`CombatLogEntry` fields are available inside `parser.on_combat_log_entry()` callbacks.

## Filtering by log type

Each entry carries a string `log_type` (`"DAMAGE"`, `"DEATH"`, `"HEAL"`, `"ABILITY"`,
`"ITEM"`, `"PURCHASE"`, `"MODIFIER_ADD"`, `"MODIFIER_REMOVE"`, `"GOLD"`, `"XP"`,
`"PICKUP_RUNE"`, `"BUYBACK"`, and more):

```python
for entry in match.combat_log:
    match entry.log_type:
        case "DAMAGE":
            ...
        case "DEATH":
            ...
        case "MODIFIER_ADD":
            ...
```

Or combine a `log_type` check with the hero/illusion flags:

```python
if entry.log_type == "DAMAGE" and entry.attacker_is_hero and not entry.attacker_is_illusion:
    ...
```

## Hero damage totals

```python
from collections import defaultdict
import gem

match = gem.parse("my_replay.dem")
damage_by_hero: dict[str, int] = defaultdict(int)

for entry in match.combat_log:
    if entry.log_type == "DAMAGE" and entry.attacker_is_hero:
        damage_by_hero[entry.attacker_name] += entry.value

for hero, total in sorted(damage_by_hero.items(), key=lambda x: -x[1]):
    print(f"{hero}: {total:,} damage")
```

## Hero kill log

Use `match.game_clock` to turn replay ticks into pause-aware in-game timestamps:

```python
clock = match.game_clock
kills = [
    entry
    for entry in match.combat_log
    if entry.log_type == "DEATH"
    and entry.attacker_is_hero
    and entry.target_is_hero
    and not entry.target_is_illusion
]

for k in kills:
    via = k.inflictor_name or "auto-attack"
    t = clock.format_tick(k.tick) if clock else f"{k.tick / 30:.0f}s"
    print(f"{t:>6}  {k.attacker_name}  kills  {k.target_name}  [{via}]")
```

Note: `attacker_is_hero or target_is_hero` includes tower kills and creep deaths.
Use `attacker_is_hero and target_is_hero` for hero-vs-hero kills only.

## Crediting kills by summons

A summoned unit's kill names the unit as `attacker_name`, while Valve puts the owning
hero in `damage_source_name`. In the replays checked, every kill by a Beastmaster
boar or hawk, a Brewmaster spirit, or a Warlock golem named its owner there. Credit
a kill to `damage_source_name` first, falling back to `attacker_name`:

```python
from collections import defaultdict

kill_count: dict[str, int] = defaultdict(int)

for entry in match.combat_log:
    if entry.log_type == "DEATH" and entry.target_is_hero and not entry.target_is_illusion:
        killer = entry.damage_source_name or entry.attacker_name
        kill_count[killer] += 1
```

`gem.parse()` credits kills the same way, matching OpenDota. An entry counts for a
player only through that player's hero, so kills by creeps and towers — and a summon's
own ability uses — count for no one.

## Damage type breakdown

`DAMAGE` entries include a `damage_type` field (`"physical"`, `"magical"`, `"pure"`, or
`""` for unset):

```python
from collections import defaultdict

damage_by_type: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))

for entry in match.combat_log:
    if entry.log_type == "DAMAGE" and entry.attacker_is_hero and entry.damage_type:
        damage_by_type[entry.attacker_name][entry.damage_type] += entry.value

for hero, by_type in sorted(damage_by_type.items()):
    total = sum(by_type.values())
    print(f"{hero}: {dict(by_type)}  (total {total:,})")
```

`gem.parse()` also pre-aggregates this on each `ParsedPlayer` as `damage_by_type` and
`damage_taken_by_type` (keys: `"physical"`, `"magical"`, `"pure"`, `"others"`).

::: info
`damage_type` is populated on Source 2 combat log entries (modern replays).
The `"others"` bucket in the pre-aggregated dicts covers damage against non-hero
units where Valve does not set the type field.
:::

## Healing totals

```python
from collections import defaultdict

healing: dict[str, int] = defaultdict(int)

for entry in match.combat_log:
    if entry.log_type == "HEAL" and entry.attacker_is_hero:
        healing[entry.attacker_name] += entry.value
```

## Ability usage count

```python
from collections import Counter

ability_uses: Counter[str] = Counter(
    entry.inflictor_name
    for entry in match.combat_log
    if entry.log_type == "ABILITY" and entry.attacker_is_hero
)
```

## Ward placements

Ward placements appear as `ITEM` log entries:

```python
_WARD_ITEMS = frozenset({
    "item_ward_observer",
    "item_ward_dispenser",
    "item_ward_sentry",
})

ward_events = [
    entry
    for entry in match.combat_log
    if entry.log_type == "ITEM" and entry.inflictor_name in _WARD_ITEMS
]
```

The combat log records who placed the ward and when, but **not where**. For exact map
coordinates, read `match.wards` (see [Full Match Data](04_match_data.md#wards)).

## Buybacks

```python
buybacks = [
    {
        "tick": entry.tick,
        "player_slot": entry.value,  # value field holds the player slot
    }
    for entry in match.combat_log
    if entry.log_type == "BUYBACK"
]
```

`gem.parse()` also builds `player.buybacks` (`list[BuybackEvent]`) with estimated or
exact gold costs; see [Full Match Data](04_match_data.md#time-series-logs).

## Display names

`gem.constants` provides human-readable names backed by bundled dotaconstants data:

```python
from gem.constants import hero_display, item_display, ability_display

hero_display("npc_dota_hero_axe")          # → "Axe"
item_display("item_blink")                 # → "Blink Dagger"
ability_display("nevermore_shadowraze1")   # → "Shadowraze"
```

`ability_display()` handles Aghanim's Scepter and Shard abilities that use internal
names (like `arc_warden_scepter` or `ability_lamp_use`) missing from dotaconstants by
stripping the hero prefix and title-casing the remainder:

```python
ability_display("arc_warden_scepter")  # → "Scepter"
ability_display("ability_lamp_use")    # → "Lamp Use"
ability_display("zuus_shard")          # → "Shard"
```

When comparing ability names across replays, match on the raw `entry.inflictor_name`
rather than the display name.

## See also

- [Fights and Kills recipe](../cookbook/fights.md) and [Gold and XP Lead recipe](../cookbook/lead.md) — interactive recipes built over `match.combat_log`
- [`gem.group_ability_hits()`](../reference/analysis.md) — collapse multi-target `DAMAGE` entries into per-cast `AbilityCast` records (Ravage, Black Hole, RP, etc.)
- [`gem.ability_level_at_tick()`](../reference/analysis.md) — look up what level an ability was when it was cast
- [`gem.fight_at_tick()`](../reference/analysis.md) — find the fight window containing any combat log event
- `examples/extraction_demo.py` — full low-level `ReplayParser` callback example