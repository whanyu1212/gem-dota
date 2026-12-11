# Did Power-Spike Items Convert into Won Fights and Objectives?

**Question.** When a hero completes a major power-spike item — Blink Dagger,
Black King Bar, Aghanim's Scepter, or Aghanim's Shard — how soon do they take
their next fight, how often do they win it or take an objective within 3
minutes, and how do neutral item tier timings compare?

## The facts

- `player.purchase_log`: completed item purchases (`item_blink`,
  `item_black_king_bar`, `item_ultimate_scepter` / `item_ultimate_scepter_2`,
  `item_aghanims_shard`) with their replay ticks. Repeat purchases of the same
  spike by the same hero are deduplicated to the first completion.
- `match.fights` + `match.combat_log`: the first fight starting at or after
  the purchase tick within `WINDOW_S` (180 in-game seconds) in which the
  buyer's non-illusion hero actually traded hero damage, heals, or deaths, plus
  the fight's kill-count `winner`.
- `match.towers`, `match.barracks`, `match.roshans`, and `match.tormentors`:
  the first enemy structure or neutral boss credited to the buyer's team within
  `WINDOW_S`.
- `match.neutral_item_finds`: every crafted neutral item (`item_tier` 0–4 →
  Tier 1–5, `item_key`, `enhancement_key`, and craft tick).
- `match.game_clock`: pause-aware in-game seconds for every timing and delay.

## On one match

`python examples/cookbook/power_spikes.py 8974053011.dem`:

```text
  match_id  time    team              hero    item  fight  fight_delay_s fight_winner objective
8974053011 11:55    dire            huskar   blink     12             19         dire      None
8974053011 16:33 radiant abyssal_underlord   shard     17             89         dire     tower
8974053011 17:30 radiant abyssal_underlord scepter     17             32         dire      None
8974053011 18:21    dire             razor     bkb     19              4         dire     tower
8974053011 18:33    dire            huskar     bkb     20             76         dire     tower
8974053011 18:41    dire     winter_wyvern   blink     20             68         dire     tower
8974053011 20:14    dire            huskar   shard     21             92         dire tormentor
8974053011 24:42 radiant      ember_spirit     bkb     24             38         dire      None
8974053011 24:45 radiant      life_stealer scepter     24             35         dire      None
8974053011 26:37    dire            huskar scepter     25             93         dire    roshan
8974053011 26:51 radiant      ember_spirit   shard     25             79         dire      None
8974053011 30:40    dire       dark_willow   blink     28            164         dire     tower
8974053011 30:55    dire         dark_seer     bkb     28            149         dire  barracks
8974053011 32:17    dire         dark_seer   shard     28             67         dire     tower
8974053011 34:57    dire         dark_seer   blink     31             86         dire     tower
8974053011 36:17 radiant            dazzle   blink     31              6         dire      None

16 power-spike completions across 1 match (16 fought within 180 s, won 10 of 16 decided fights, 10 followed by an objective):
  blink  :  5 completions (median 30:40), fought  5/ 5, won  4/ 5 ( 80.0%), objective  3/ 5
  bkb    :  4 completions (median 21:38), fought  4/ 4, won  3/ 4 ( 75.0%), objective  3/ 4
  scepter:  3 completions (median 24:45), fought  3/ 3, won  1/ 3 ( 33.3%), objective  1/ 3
  shard  :  4 completions (median 23:32), fought  4/ 4, won  2/ 4 ( 50.0%), objective  3/ 4
Neutral crafts (36 total):
  Tier 1: 10 crafts (median  9:06), top item ash_legion_shield, top enhancement quickened
  Tier 2: 10 crafts (median 18:57), top item pogo_stick, top enhancement greedy
  Tier 3: 10 crafts (median 26:22), top item gunpowder_gauntlets, top enhancement greedy
  Tier 4:  6 crafts (median 36:38), top item prophets_pendulum, top enhancement quickened
```

Dire converted every timing window cleanly: Huskar fought 19 seconds after his
11:55 Blink, Dire then stacked three spikes in 20 seconds at 18:21–18:41 (Razor
BKB, Huskar BKB, Winter Wyvern Blink) into a fight and tower, took Tormentor
right after Huskar's Shard (20:14), Roshan after his Scepter (26:37), and
barracks after Dark Seer's BKB (30:55). Dire also beat Radiant to every neutral
tier (Tier 1 median 8:17 vs 9:46, Tier 2 17:40 vs 19:28, Tier 3 26:21 vs
28:18).

## Across the fixtures

Over the 8 local fixture replays (129 power-spike completions and 238 neutral
crafts):

```text
129 power-spike completions across 8 matches (122 fought within 180 s, won 69 of 116 decided fights, 61 followed by an objective):
  blink  : 42 completions (median 25:13), fought 39/42, won 25/39 ( 64.1%), objective 15/42
  bkb    : 31 completions (median 25:08), fought 30/31, won 19/29 ( 65.5%), objective 16/31
  scepter: 23 completions (median 26:37), fought 22/23, won 13/20 ( 65.0%), objective 13/23
  shard  : 33 completions (median 22:59), fought 31/33, won 12/28 ( 42.9%), objective 17/33
Neutral crafts (238 total):
  Tier 1: 80 crafts (median  9:08), top item stonefeather_satchel, top enhancement mystical
  Tier 2: 80 crafts (median 18:26), top item pogo_stick, top enhancement quickened
  Tier 3: 60 crafts (median 31:58), top item prophets_pendulum, top enhancement greedy
  Tier 4: 18 crafts (median 53:12), top item prophets_pendulum, top enhancement timeless
```

- **Teams fight immediately on completions:** 122 of 129 power-spike purchases
  (`94.6%`) saw the buyer in a fight within 3 minutes.
- **Big three spikes win ~65% of first fights:** BKB (`65.5%`), Aghanim's
  Scepter (`65.0%`), and Blink Dagger (`64.1%`) all converted at nearly
  two-thirds, with over half of BKB (`51.6%`) and Scepter (`56.5%`) timings
  followed by a structure or boss kill within 3 minutes.
- **Aghanim's Shard behaves differently:** Shard completions fought just as
  often (`93.9%`), but won only `42.9%` (`12/28`) of first fights — at 1,400
  gold it is frequently bought by supports or losing teams rather than acting
  as a core initiation spike.
- **Neutral crafting speed alone is noisy:** across the same 8 matches, the
  team with the faster median Tier 1 or Tier 2 craft time won 3 of 8 matches
  (3 of 6 for Tier 3).

## The recipe

<<< @/examples/cookbook/power_spikes.py{python}

## What this does not say

- **Quick sell-backs and courier delivery delay.** `purchase_log` records the
  shop purchase tick, not when the courier delivered the item or whether a
  player sold it back within the 10-second refund window (the script keeps the
  first purchase of each spike per hero).
- **Whether the buyer actually pressed the active item.** `_hero_in_fight()`
  checks non-illusion hero combat participation; join `player.item_uses` or
  `combat_log` `ITEM` entries if you want to verify BKB or Blink activation in
  that specific fight.
- **Other hero-specific spikes.** Extend `SPIKE_ITEMS` with items like
  `item_radiance`, `item_manta`, `item_orchid`, or `item_pipe` when studying
  specific heroes or patches.

## Variations

- Join `fight` with [Smokes and Kills](./smoke-to-kill) to measure how often
  teams smoke immediately after a Blink or BKB completion.
- Split `spike_table()` by core vs support (top 3 net worth at completion) to
  separate early core Blinks (11–18 min) from late support Blinks (30+ min).
- Compare `neutral_table()` median craft times per team against
  [Core Farm, 10 to 20 Minutes](./core-farm) to track jungle control.