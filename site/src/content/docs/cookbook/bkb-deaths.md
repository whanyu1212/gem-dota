# Who Died with a Zero BKB Cooldown?

Ember Spirit died twice in 34 seconds in match 8974053011. The first time,
his Black King Bar showed zero cooldown. The second time, it showed **74.6
seconds** remaining. The combat log records an activation between the deaths.

## Compare the deaths

::: figure bkb
**Figure 1.** Choose a replay, then expand **Damage** under a hero or
select an event. Each cooldown comes from the tick before death. A reading
of **0.0s** alone cannot tell us whether the hero could use BKB.
:::

Ember bought back at 30:10 and activated BKB at 30:18. The effect ended
at 30:27. Dazzle’s Shallow Grave kept him alive later in the fight.
Four ticks after it ended, Bramble Maze dealt the final six damage.

**Double Black Hole** shows three teammates in the same fight. Kunkka’s
BKB showed zero. Chaos Knight’s BKB effect ended 1.2 seconds before he
died. Earthshaker activated his just 1.33 seconds before death.
Maledict killed both Chaos Knight and Earthshaker.

**Earth Spirit** had a zero cooldown through the last 4.6 seconds.
Mars’s Hex and Spear stun overlapped for 0.67 seconds. The stun ended
on the death tick.

Damage totals include all damage logged against the hero from five
game seconds before death through the death tick, including self-damage.
**Other** groups entries outside physical, magical and pure damage.
The event markers show order. Their spacing does not measure elapsed time.

## Look one tick back

```bash
python examples/cookbook/bkb_deaths.py 8974053011.dem
```

Both readings come from the same item handle, `3066701`, in main slot 2.
The clock shows the death time. The query uses the preceding replay tick
to avoid changes in the death packet.

| Death | Query tick | Cooldown | Last use |
|---|---:|---:|---|
| 30:04 | 77721 | 0 s | — |
| 30:38 | 78735 | 74.6 s | 30:18 |

The zero reading dates back to tick 68422. The second reading last changed
at tick 78732, three ticks before the query. Check `observed_tick` to see
how recent each reading is.

The script matches the inventory slot **and** item handle to the cooldown.
It finds the hero's latest BKB activation strictly before the death tick.
An activation on that same tick has no reliable ordering relative to death.
The combat log identifies the user, so a previous use could belong to an
earlier copy of the item.

## Count the evidence

With a match parsed with the `heroes` layer, filter the DataFrame from the
function below to main-slot items with an observed zero.

```python
rows = bkb_death_table(match)
zero = (rows.location == "main") & (
    rows.remaining_s == 0
)
print(rows[zero])
```

Across eight replays, 72 of 496 hero deaths had a main-slot BKB. Ten of
those 72 readings were zero. One other death had a BKB in the backpack.
The recipe reports each copy separately, keeps missing readings blank and
distinguishes an observed absence from an incomplete inventory.

Only hero names unique to the roster qualify. The script skips illusions,
groups same-tick deaths of the same hero and drops the group if any entry
flags reincarnation. In match 9098298585, Meepo's clones generated several
entries per death. Grouping them produced the five deaths on his scoreboard.

**Zero cannot establish that the hero could activate BKB.** A disable may
have prevented the player from using it. Use these rows to find moments
worth reviewing alongside [fight readiness](./fight-readiness.md).

## The recipe

<<< @/examples/cookbook/bkb_deaths.py{python}
