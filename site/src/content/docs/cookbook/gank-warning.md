# Did They See the Gank Coming?

In match **9097870389**, Death Prophet died at tick 62,858. Radiant had
vision of Silencer for 3.8 seconds earlier in the lead-up. Invoker first
appeared in this window on the tick of his Cold Snap damage. Counting that
tick would turn a reveal at impact into apparent advance warning.

## Try it on a replay

Use your own `.dem` path or download the example replay first with
`uv run python scripts/sync_opendota_fixtures.py --match 9097870389`.
Run the recipe from the repository root. The script enables hero movement
at 30 Hz to capture positions at the highest available packet resolution.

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
| Last seen (tick) | 62,362 | 62,520 |
| World X | 10,657.97 | 11,280.03 |
| World Y | 20,406.25 | 19,275.28 |
| Sample age | 10.97 s | 5.70 s |
| Time hidden | 10.90 s | 5.63 s |

Both heroes were hidden immediately before the hit. Radiant's last sighting
of Invoker predates the window by 46 ticks. His coordinates show where
Radiant last saw him. They tell us nothing about his route through fog.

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
4. Query `last_seen` at `first_damage_tick - 1`. The world coordinates
   `last_seen_x` and `last_seen_y` come from a visible movement sample at
   `observed_tick`. Its `age_ticks` includes pauses. Both `age_seconds` and
   `hidden_seconds` exclude them. The latter starts at `hidden_since_tick`,
   which can be later than the sample. Both hidden fields are blank while
   the hero is visible.

`unknown_ticks` measures missing visibility evidence. Calling
`gank_warning(gem.parse(path))` still gives visibility counts. The seven
sighting fields stay blank without hero movement or a usable visible sample.
If no game time elapsed before the hit, the counts are zero and both
`state_before_hit` and the sighting are blank. If the clock is missing or
no damage qualifies, the table is empty.

## The recipe

<<< @/examples/cookbook/gank_warning.py{python}

## How to interpret the result

This is a retrospective question. The combat log tells us which heroes to
check after the fact. Visibility describes each canonical hero's team bit.
The log can give a clone the same name as its hero, and damage over time can
come from an earlier exchange. These rows alone cannot establish a coordinated
gank, a player's camera view or whether anyone noticed a threat.

## Was the target low before the hit?

Switch to the attacking team's perspective. Supply the opposing player slot
and damage tick from your review. The [enemy vitals query](../reference/models.md#enemy-vitals)
checks what that team had observed at the previous tick. It cannot tell you
who dealt the damage.

```sh
replay=tests/fixtures/opendota/9098298585.dem
python examples/cookbook/low_before_hit.py "$replay" radiant 6 79624
```

This prints **Above 30%**. Radiant's latest observations for slot 6 give
657 of 1,915 HP, or 34.3%. The hit reduces the recorded value to 347 HP.
Including that tick would misclassify the target as already low.

In match 9097870389, slot 5 reappears to Radiant at tick 64,704 with
1,126 HP. The maximum is missing. Using 64,705 as the cutoff prints
**Unknown**. Keep these cases separate when calculating a rate.

<<< @/examples/cookbook/low_before_hit.py{python}
