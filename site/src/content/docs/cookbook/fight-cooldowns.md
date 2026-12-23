# Which Spells Were on Cooldown at Fight Start?

All four tracked Dire spells showed a cooldown when fight 20 opened at
**19:49** in match 8974053011. Dark Seer and Winter Wyvern both cast theirs
during the fight. Razor’s earlier cast was still dealing damage.

## Watch the timers

::: figure cooldowns
**Figure 1.** Choose **Opening** to start at the first tick, or jump to a
cast or the first death. The left column keeps the opening readings while
the right follows the playhead. Select a spell to pause and inspect its
casts and the age of its opening reading. Zero alone cannot tell us whether
the hero could cast.
:::

Wall of Replica and Terrorize both reached zero at 19:55. Dark Seer cast
Wall at **20:01**, three seconds before the first death. Dark Willow’s next
Terrorize came at 22:39, well outside this window. Winter Wyvern cast
Winter’s Curse on Underlord at 20:08.

Razor cast Eye of the Storm at 19:36. It showed **56.8 seconds** remaining
at the opening and dealt 132 damage to Bounty Hunter and Lifestealer
between 20:04 and 20:06.

## Follow the same spells across fights

```bash
python examples/cookbook/fight_cooldowns.py 8974053011.dem
```

In fight 26, the three spells showing zero were all cast by 30:00. In
fight 30, all four timers started positive. Eye of the Storm reached zero
and Razor cast it four ticks later. Both events show **34:24** on the clock.

The table shows seconds remaining at each opening, rounded to one decimal.

| Spell | Fight 20 at 19:49 | Fight 26 at 29:36 | Fight 30 at 34:13 |
|---|---:|---:|---:|
| Eye of the Storm | 56.8 | 0 | 10.5 |
| Wall of Replica | 5.2 | 52.9 | 67.4 |
| Terrorize | 5.7 | 0 | 82.0 |
| Winter's Curse | 8.1 | 0 | 60.3 |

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

The fight window starts 15 seconds before the first death in these examples.
The figure follows each spell’s slot and handle through the window. Stripes
show a positive reading, green shows zero and diamonds mark casts from the
combat log. A timer reaching zero and a cast are separate observations.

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
