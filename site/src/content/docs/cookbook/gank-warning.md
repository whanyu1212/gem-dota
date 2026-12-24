# Did They See the Gank Coming?

In match **9097870389**, Death Prophet died at tick 62,858. Radiant had
vision of Silencer for 3.8 seconds earlier in the lead-up. Invoker first
appeared in this window on the tick of his Cold Snap damage. Counting that
tick would turn a reveal at impact into apparent advance warning.

## Try it on a replay

Use your own `.dem` path or download the example replay first with
`uv run python scripts/sync_opendota_fixtures.py --match 9097870389`.
Run the recipe from the repository root. A normal `gem.parse()` collects
all the events it needs.

```sh
replay=tests/fixtures/opendota/9097870389.dem
python examples/cookbook/gank_warning.py "$replay"
```

For this death the window starts at 62,408. The first qualifying damage
was at 62,692, so both attackers have the same 284 ticks of pre-hit evidence.

| Pre-hit evidence | Invoker (6) | Silencer (8) |
| --- | ---: | ---: |
| Visible ticks | 0 | 114 |
| Hidden ticks | 284 | 170 |
| Unknown ticks | 0 | 0 |
| At 62,691 | Hidden | Hidden |

Both heroes were hidden immediately before the hit. Only Silencer had been
visible earlier in the window. A single lookup would miss that distinction.

## How the window works

1. Look back 15 game seconds from each hero death, stopping at the start of
   the recording or just after the victim's previous death or reincarnation
   trigger. Ignore illusion deaths and reincarnation triggers as outcomes.
2. Find positive damage from enemy heroes through the death tick. Require
   unique roster names and skip illusions, summons and conflicting team
   records. A tower or another unit can still deal the killing blow.
3. For every qualifying attacker, query the [victim team's visibility index](../reference/analysis.md#hero-visibility-index)
   from the start **up to but excluding the first hit by any of them**.
   Count each state in unpaused ticks. Divide by 30 for game seconds.

`unknown_ticks` measures missing evidence. If no game time elapsed before
the hit, all durations are zero and `state_before_hit` is blank. If the clock
is missing or no damage qualifies, the table is empty.

## The recipe

<<< @/examples/cookbook/gank_warning.py{python}

## How to interpret the result

This is a retrospective question. The combat log tells us which heroes to
check after the fact. Visibility describes each canonical hero's team bit.
The log can give a clone the same name as its hero, and damage over time can
come from an earlier exchange. These rows alone cannot establish a coordinated
gank, a player's camera view or whether anyone noticed a threat.
