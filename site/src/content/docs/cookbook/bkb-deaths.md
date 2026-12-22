# Who Died with a Zero BKB Cooldown?

Ember Spirit died twice in 34 seconds in match 8974053011. The first time,
his Black King Bar showed zero cooldown. The second time, it showed **74.6
seconds** remaining. The combat log records an activation between the deaths.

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
