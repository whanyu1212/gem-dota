# Which Spells Were on Cooldown at Fight Start?

Dark Seer's Wall of Replica showed **52.9 seconds** remaining when fight 26
opened in match 8974053011. Three other Dire spells on the list showed zero.
By fight 30, all four showed a positive cooldown.

## Follow the same spells across fights

```bash
python examples/cookbook/fight_cooldowns.py 8974053011.dem
```

The table below puts the two fight openings side by side. Values are the last
observed seconds remaining, rounded to one decimal.

| Spell | Fight 26 at 29:36 | Fight 30 at 34:13 |
|---|---:|---:|
| Eye of the Storm | 0 | 10.5 |
| Wall of Replica | 52.9 | 67.4 |
| Terrorize | 0 | 82.0 |
| Winter's Curse | 0 | 60.3 |

The script follows eleven named spells. Across eight replays, 152 of 385
matching observations showed a positive timer. Each observation counts one
ability slot at one fight opening. To change the list, pass the internal
ability names to the function below with a match parsed with the `heroes` layer.

```python
spells = cooldown_table(
    match,
    abilities={
        "enigma_black_hole",
        "tidehunter_ravage",
    },
)
print(spells[spells.remaining_s > 0])
```

## Read the timing

`observed_tick` marks the last change to the slot identity or its cooldown
values. `age_ticks` measures the gap to `start_tick` in replay ticks, including
pauses. The recipe uses the recorded value without subtracting that gap.

A blank timer means the value was unavailable. A spell with no matching
observation has no row. Zero alone cannot tell you whether the hero was alive,
had enough mana or could cast. Join [fight readiness](./fight-readiness.md)
by `match_id`, `fight` and `player_id` for the resource sample.

The `fight_winner` column reports which side later scored more kills in the
window. Keep it separate from the opening observations when building features.

## The recipe

<<< @/examples/cookbook/fight_cooldowns.py{python}
