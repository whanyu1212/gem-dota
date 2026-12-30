# How Much Did Units Push Without Their Hero Nearby?

At **34:29** in match **9097868416**, Invoker’s Forged Spirits started
hitting Dire’s top Tier 3. Of their 1,357 damage in this push, **879**
landed when Invoker was more than 1,600 world units from the tower.
Invoker himself dealt another 408 to towers during the sequence.

## Watch the separation change

::: figure pushes
**Figure 1.** Choose a hero, then a push by its first hit. The totals above
the push selector cover the whole match. Play or scrub to follow the hero
(diamond), matching units (circles) and building (square). The line tracks
observed HP; marks below it show unit hits. The HP pair compares the tick
before the first hit with the last hit. The hero’s own events cover that
whole sequence, even if they occurred elsewhere.
:::

Switch to **Enigma**. At 69:51 the Eidolons started a push on Radiant’s top
ranged barracks. They dealt 942 damage while Enigma dealt 730 damage to
enemy heroes. All 2,207 barracks damage by Eidolons in this match landed
with Enigma more than 1,600 units from the target.

## How much tower damage was remote?

These are **towers only**, at the default 1,600-unit threshold. The player
above also includes barracks.

| Match | Units | All tower damage | Near | Remote | Unresolved |
| --- | --- | ---: | ---: | ---: | ---: |
| 9097868416 | Forged Spirits | 4,715 | 2,281 | 1,570 | 864 |
| 9101299342 | Eidolons | 4,158 | 2,665 | 1,493 | 0 |
| 9098373280 | Terrorblade copies | 1,901 | 1,680 | 221 | 0 |
| 9101190574 | Chaos Knight copies | 6,549 | 2,042 | 2,180 | 2,327 |

## Reproduce the comparison

```bash
python examples/cookbook/unit_pushes.py tests/fixtures/opendota/9097868416.dem
```

```python
import gem
from examples.cookbook.unit_pushes import CONFIG, push_table

match = gem.parse("tests/fixtures/opendota/9097868416.dem", state=CONFIG)
hits = push_table(match, distance=1600)
print(hits[hits.metric == "Towers"].groupby(["hero", "category"]).amount.sum())
```

The [contribution recipe](unit-contributions.md) supplies the attackers and
positive damage. The script groups hits by player and combat-log building
name. A gap **greater than ten game seconds** starts another push. There
is no minimum damage or requirement that the building fell.

For each hit, compare the building position with the living owner’s most
recent 15 Hz movement sample, at most five replay ticks old. Remote means
strictly beyond the chosen radius. This is a convention, not an attack
range. The display rounds distances up to whole units.

Fresh movement confirms the owner is alive even when a respawn or buyback
hasn’t reached the slower hero snapshot yet. Without a fresh position, a
positive countdown confirms death. If there’s no movement reading, we also
accept a dead hero snapshot up to five ticks old unless the timer changed
afterward. Zero alone doesn’t prove revival. Missing evidence stays unknown.
Both Tier 4 towers share a combat-log name, so their hits stay grouped
without a map pin or HP curve.

The map samples at game-second boundaries and unit hits. Trails connect
nearby samples of the same life (handle and life start tick), not inferred
orders. A matching unit on the map need not be the particular attacker.
Glyph and backdoor readings are observed states, not explanations for a
damage value. Other attackers, healing and simultaneous updates can all
make HP changes differ from unit damage. A dash indicates a missing reading.

## Recipe

Keep both scripts together. Pass several replay paths for batch parsing.
With the four listed replays under `tests/fixtures/opendota/`, run
`python scripts/export_site_units.py` to rebuild both Hero Lab figures.

<<< @/examples/cookbook/unit_pushes.py
