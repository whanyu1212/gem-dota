# What Did Each Team Have When the Fight Opened?

At 28:10 in match 8974053011, all ten heroes were alive. Huskar had both
Black King Bar and Blink Dagger showing zero cooldown, but only **1,174 of
3,455 HP**. The two timers alone miss that part of the picture.

## Compare the lineups

::: figure readiness
**Figure 1.** All ten roster slots at the opening tick, including heroes
elsewhere on the map. Expand a hero for inventory and backpack slots.
**0s** is an observed cooldown. It doesn't guarantee use. **—** means no
reading. Item timers use main slots only.
:::

Choose fight 30 at 34:13 and expand Huskar. Blink still showed zero, but
Huskar was dead with 71.1 seconds left to respawn. **All readings** shows
the age of each observation in replay ticks, including pauses. Cooldowns
keep their recorded values. The respawn countdown is calculated at fight
opening. Its tick marks the last change to the underlying timer or life state.
The ultimate column follows each spell by name, even when it changes slots.
**Watch fight** plays the same fight, including any smoke lead-in.

Run the script with one replay or several. It requests the `heroes` layer
and queries `match.at(tick=fight.start_tick)` once per fight.

```bash
python examples/cookbook/fight_readiness.py 8974053011.dem
python examples/cookbook/fight_readiness.py replays/*.dem
```

Here are three rows from fight 25, with mana rounded and timers in seconds.

| Hero | HP | Mana | BKB | Blink |
|---|---:|---:|---:|---:|
| Ember Spirit | 1,798 / 1,902 | 443 / 955 | 0 | — |
| Huskar | 1,174 / 3,455 | 0 / 0 | 0 | 0 |
| Winter Wyvern | 1,347 / 1,374 | 1,331 / 1,456 | — | 0 |

The fight window opened at tick 74306. The resource samples came from 74304.
Huskar's inventory last changed at 73268 and his Blink timer at 73820.
The DataFrame keeps these separate in `sample_tick`, `inventory_tick` and
`blink_tick`. A dash means there is no matching main-slot reading.
Check `main`, `backpack` and `unknown_slots` before inferring where an item was.
For multiple BKBs or Blink variants, each timer column uses the first matching
main slot, even when that copy has no cooldown reading.

## Count living heroes by team

With the function below and a match parsed with `state=True`, count the
observed heroes alongside the living ones. A missing sample leaves a blank row
for that player slot. The hero and team come from the opening sample,
so a later hero swap cannot relabel earlier observations.

```python
rows = readiness_table(match)
teams = rows.groupby(
    ["match_id", "fight", "team"],
    dropna=False,
)
print(teams.alive.agg(["count", "sum"]))
```

Across eight replays, 274 fights produced 2,740 roster rows. The snapshots
showed 2,526 living heroes and 214 dead ones. The roster includes heroes
elsewhere on the map. The [fight window](./fights.md) starts before the
first death and can open before anyone exchanges damage.

## The recipe

<<< @/examples/cookbook/fight_readiness.py{python}

For the same fight numbers, inspect [spell cooldowns](./fight-cooldowns.md)
or follow [Black King Bar through a death](./bkb-deaths.md).
