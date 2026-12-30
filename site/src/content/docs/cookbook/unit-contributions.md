# How Much Did Each Hero Accomplish Through Their Units?

In match **9101299342**, Enigma’s Eidolons secured 458 of 568 last hits in
our comparison. They also dealt all 4,158 tower damage. Against enemy
heroes the split went the other way: 39,525 damage from Enigma and 5,450
from the Eidolons.

## Compare the two sources

::: figure contributions
**Figure 1.** Choose a hero and metric. The solid line follows the real
hero, the dashed line their units. Each point adds one minute of events
within the selected phase. The last bucket can be a partial minute.
Group the table by target or by gem’s fight windows, including events outside fights.
:::

Try **Chaos Knight → Hero damage**. His illusions dealt 18,311 damage to
real enemy heroes but secured only 110 of 502 last hits. For **Terrorblade**,
copies took more last hits than the real hero (224 to 165). These are four
player-matches, not averages for the heroes.

| Match | Unit group | Lane | Neutral | Unit / combined last hits | Hero damage by units | Tower damage by units |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 9101299342 | Eidolons | 277 | 181 | 458 / 568 | 5,450 | 4,158 |
| 9098373280 | Terrorblade copies | 154 | 70 | 224 / 389 | 5,736 | 1,901 |
| 9097868416 | Forged Spirits | 98 | 18 | 116 / 360 | 6,289 | 4,715 |
| 9101190574 | Chaos Knight copies | 89 | 21 | 110 / 502 | 18,311 | 6,549 |

## Reproduce the split

```bash
python examples/cookbook/unit_contributions.py tests/fixtures/opendota/9101299342.dem
```

The script accepts multiple replay paths. To inspect specific events, run
this from the repository root:

```python
import gem
from examples.cookbook.unit_contributions import contribution_table

match = gem.parse("tests/fixtures/opendota/9101299342.dem")
events = contribution_table(match)
rows = events[events.hero == "npc_dota_hero_enigma"]
print(rows.groupby(["metric", "source"]).amount.sum().unstack(fill_value=0))
```

`damage_source_name` supplies the credited hero. `attacker_name`, team and
illusion flags distinguish the hero’s own events from their selected group.
We compare four named Eidolon variants, Forged Spirits, and copies of
Terrorblade or Chaos Knight credited to that same hero. Item and rune copies
can count too. The comparison excludes other attackers, copies of different
heroes, conflicting teams and ambiguous roster names. It makes no attempt
to pick an individual attacker among identical units.

Last hits here count enemy lane creeps (including siege) and neutral creeps
with the neutral NPC prefix. The ancient catalog splits out ancients within
that prefix. Lane denies are separate. These totals need not match the
scoreboard. Kills exclude reincarnation triggers; damage must be positive.
Illusion targets do not count as real heroes. A phase includes its start
and excludes its end, on the pause-aware clock.

Next: [Where was the real hero when those units hit a building?](unit-pushes.md)

## Recipe

<<< @/examples/cookbook/unit_contributions.py
