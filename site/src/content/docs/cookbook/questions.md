# Answering Questions from the Facts

gem reports what the replay records and leaves the interpretation to you. These
recipes show what that looks like in practice: each answers one question a
player or analyst might ask, using `gem.parse()`, the facts on `ParsedMatch`, and
pandas — with no hidden tags, scores, or verdicts.

## Fights and objectives

<div class="guide-grid">
  <a class="guide-card" href="/cookbook/fights">
    <span class="guide-card-kicker">Interactive map + fight player</span>
    <span class="guide-card-title">Where were the fights, and who got the kills?</span>
    <span class="guide-card-desc">Joins <code>match.fights</code>, buildings, Roshan kills, and the game clock.</span>
  </a>
  <a class="guide-card" href="/cookbook/objectives">
    <span class="guide-card-kicker">Interactive map + timeline</span>
    <span class="guide-card-title">When did each objective fall, and did teams convert their edges?</span>
    <span class="guide-card-desc">Joins buildings, Roshan, Tormentors, wisdom runes, building damage, and fights.</span>
  </a>
  <a class="guide-card" href="/cookbook/roshan-next-fight">
    <span class="guide-card-kicker guide-card-kicker--script">Script + DataFrame</span>
    <span class="guide-card-title">Did the Roshan team win the next fight?</span>
    <span class="guide-card-desc">Joins <code>match.roshans</code>, <code>match.aegis_events</code>, <code>match.fights</code>, and the game clock.</span>
  </a>
  <a class="guide-card" href="/cookbook/buybacks">
    <span class="guide-card-kicker guide-card-kicker--script">Script + DataFrame</span>
    <span class="guide-card-title">Did buybacks save the fight or the base — or end in a dieback?</span>
    <span class="guide-card-desc">Joins <code>player.buybacks</code>, <code>match.fights</code>, subsequent hero deaths, and allied buildings lost.</span>
  </a>
</div>

## Economy and farming

<div class="guide-grid">
  <a class="guide-card" href="/cookbook/lead">
    <span class="guide-card-kicker">Interactive chart + source breakdown</span>
    <span class="guide-card-title">What moved the gold and XP lead?</span>
    <span class="guide-card-desc">Splits earned gold and XP leads via <code>gold_ledger</code> and combat-log XP/death ticks.</span>
  </a>
  <a class="guide-card" href="/cookbook/stacks">
    <span class="guide-card-kicker">Interactive timeline + camp map</span>
    <span class="guide-card-title">Who stacked each camp, who cleared it, and what did the stacks give?</span>
    <span class="guide-card-desc">Joins <code>match.camp_stacks</code>, <code>match.neutral_creeps</code>, and neutral-kill gold.</span>
  </a>
  <a class="guide-card" href="/cookbook/core-farm">
    <span class="guide-card-kicker guide-card-kicker--script">Script + DataFrame</span>
    <span class="guide-card-title">How fast did each core farm from 10 to 20 minutes?</span>
    <span class="guide-card-desc">Joins minute curves, neutral deaths in <code>combat_log</code>, positions, and <code>gem.region_of()</code>.</span>
  </a>
  <a class="guide-card" href="/cookbook/power-spikes">
    <span class="guide-card-kicker guide-card-kicker--script">Script + DataFrame</span>
    <span class="guide-card-title">Did power-spike items convert into won fights and objectives?</span>
    <span class="guide-card-desc">Joins <code>player.purchase_log</code>, <code>match.fights</code>, structures/bosses, and <code>match.neutral_item_finds</code>.</span>
  </a>
</div>

## Vision, lanes and map

<div class="guide-grid">
  <a class="guide-card" href="/cookbook/wards">
    <span class="guide-card-kicker">Interactive map + timeline</span>
    <span class="guide-card-title">Where did each team ward, and what could the wards see?</span>
    <span class="guide-card-desc">Checks <code>match.wards</code> circles against <code>gem.region_of()</code>, hero positions, and authoritative visibility.</span>
  </a>
  <a class="guide-card" href="/cookbook/lanes">
    <span class="guide-card-kicker">Interactive lane map + metrics</span>
    <span class="guide-card-title">How did each lane go?</span>
    <span class="guide-card-desc">Joins OpenDota's lane grid, 6:00/10:00 minute curves, <code>gold_ledger</code>, deaths, and teleports.</span>
  </a>
  <a class="guide-card" href="/cookbook/draft">
    <span class="guide-card-kicker guide-card-kicker--script">Script + DataFrame</span>
    <span class="guide-card-title">Which draft phase carried the lanes in Captains Mode?</span>
    <span class="guide-card-desc">Joins <code>match.draft</code> with 10:00 net worth, lane roles, efficiency, and hero damage.</span>
  </a>
  <a class="guide-card" href="/cookbook/runes">
    <span class="guide-card-kicker">Interactive map + timeline</span>
    <span class="guide-card-title">Who took each rune, and what happened while a power rune lasted?</span>
    <span class="guide-card-desc">Joins <code>match.runes</code>, <code>PICKUP_RUNE</code> entries, rune buffs, kills, and objectives.</span>
  </a>
  <a class="guide-card" href="/cookbook/smoke-to-kill">
    <span class="guide-card-kicker guide-card-kicker--script">Script + DataFrame</span>
    <span class="guide-card-title">How often did a smoke lead to a kill?</span>
    <span class="guide-card-desc">Joins <code>gem.build_smoke_analysis()</code>, hero deaths in <code>combat_log</code>, and <code>match.fights</code>.</span>
  </a>
</div>

## How the recipes are laid out

Each recipe is a self-contained script in
[`examples/cookbook/`](https://github.com/whanyu1212/gem-dota/tree/main/examples/cookbook).
It defines pure functions that take a `ParsedMatch` and return pandas DataFrames
with fixed columns, plus a `main` CLI that runs on one replay or a folder of them:

```bash
python examples/cookbook/roshan_next_fight.py match.dem
python examples/cookbook/roshan_next_fight.py replays/*.dem
```

With more than one replay, `main` parses them in parallel with
`gem.parse_many`. It runs the Rust replay reader on threads and also works
from stdin or notebooks.

The functions are tested in `tests/test_cookbook.py`, both on small built
matches and on a fixture replay, so the code on these pages runs as shown.

## The sample

The outputs come from TI match 8974053011 (MOUZ vs Natus Vincere; the seven
interactive recipes use 8856501050, the home page's match) and, for the totals,
the 9 local fixture replays (`tests/fixtures/opendota/`). Nine pro matches are
enough to show the method, not to draw conclusions; run the same code over your
own replays.

## Times

Replay ticks keep running during pauses, and the in-game clock does not. The
recipes measure every delay and window with the match's game clock
(`match.game_clock`), so a pause between two events is not counted.