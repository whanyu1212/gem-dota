# Which Draft Phase Carried the Lanes in Captains Mode?

**Question.** In Captains Mode (`game_mode == 2`), how do teams split cores and
supports across opening picks (pick 1), mid-draft picks (picks 2–4), and
closing last-picks (pick 5) — and how often does the team with the richer
closing pick win the match?

> [!NOTE]
> **Captains Mode only.** This recipe filters to `match.game_mode == 2` and
> skips other modes. In Captains Mode, `match.draft` carries team-partitioned
> bans (7 Radiant, 7 Dire) and ordered picks (5 per team). Ranked All Pick
> replays also populate `match.draft`, but All Pick bans are global
> (`team == 0`) and picks reveal simultaneously across blind phases rather than
> in sequential 1–5 team order.

## The facts

- `match.draft`: every pick and ban (`DraftEvent`) with `is_pick`, `team`
  (`2` = Radiant, `3` = Dire), `slot_index`, and resolved `hero_name`. In
  Captains Mode, slots `0–6` / `7–13` record Radiant / Dire bans in order
  (`1–7`), and slots `0–4` / `5–9` record Radiant / Dire picks in order
  (`1–5`) — even when early draft slots were already filled before the replay
  started recording.
- `match.game_clock.tick_at(600.0)` + `gem.net_worth_at()`: pause-aware
  10-minute net worth per player.
- `player.lane_role` and `player.lane_efficiency_pct`: OpenDota lane
  assignments (`safe`, `mid`, `off`, `jungle`) and 10-minute laning efficiency.
- `player.hero_damage` and `match.radiant_win`: post-game hero damage and match
  outcome.

Each team's picks are grouped into three phases: **opening** (pick 1),
**mid** (picks 2–4), and **closing** (pick 5). A hero is marked `core = True`
when it finishes in its team's top 3 net worth at 10:00, and `lane_nw_diff`
compares its team's 10-minute lane net worth against the opposing team in the
same geometric lane (`top`, `mid`, or `bot`).

## On one match

`python examples/cookbook/draft.py 8974053011.dem`:

```text
  match_id    team  pick_num phase              hero lane  core  nw_10m  lane_eff  lane_nw_diff  hero_dmg   won
8974053011 radiant         1  open     bounty_hunter  mid False    1597        36          -182      3442 False
8974053011 radiant         2   mid      ember_spirit  mid  True    2932        56          -182     20897 False
8974053011 radiant         3   mid            dazzle safe False    1700        38          -769      6822 False
8974053011 radiant         4   mid      life_stealer safe  True    4517        81          -769     15689 False
8974053011 radiant         5 close abyssal_underlord  off  True    3379        65         -3117     27405 False
8974053011    dire         1  open     winter_wyvern safe False    1232        32          3117     15900  True
8974053011    dire         2   mid         dark_seer  off  True    5187        98           769     34327  True
8974053011    dire         3   mid       dark_willow  off False    1799        43           769     19073  True
8974053011    dire         4   mid            huskar  mid  True    4711        88           182     31103  True
8974053011    dire         5 close             razor safe  True    5264        95          3117     37765  True

1 Captains Mode match (10 picks, 14 bans):
  Opening (pick 1):  2 picks,  0 cores (  0.0%), median 10m NW 1,414, lane eff 34.0%, hero dmg 9,671
  Mid (picks 2–4) :  6 picks,  4 cores ( 66.7%), median 10m NW 3,724, lane eff 68.5%, hero dmg 19,985
  Closing (pick 5):  2 picks,  2 cores (100.0%), median 10m NW 4,322, lane eff 80.0%, hero dmg 32,585
Closing-pick lead: the team with the richer 5th pick at 10:00 won 1 of 1 matches.
Radiant bans (7): kez, bane, keeper_of_the_light, slardar, axe, terrorblade, templar_assassin.
Dire bans (7): doom_bringer, treant, largo, lina, slark, shredder, undying.
```

Both teams opened with supports (Bounty Hunter and Winter Wyvern) and saved a
core for pick 5. Dire's closing Razor faced Radiant's closing Underlord in the
same lane, led by 3,117 lane net worth at 10:00 (`95%` vs `65%` lane
efficiency), and topped the match with 37,765 hero damage.

## Across the fixtures

Over the 8 local Captains Mode fixtures (80 picks, 112 bans):

```text
8 Captains Mode matches (80 picks, 112 bans):
  Opening (pick 1): 16 picks,  4 cores ( 25.0%), median 10m NW 1,764, lane eff 38.5%, hero dmg 17,729
  Mid (picks 2–4) : 48 picks, 28 cores ( 58.3%), median 10m NW 3,378, lane eff 65.0%, hero dmg 20,520
  Closing (pick 5): 16 picks, 16 cores (100.0%), median 10m NW 4,142, lane eff 77.5%, hero dmg 27,665
Closing-pick lead: the team with the richer 5th pick at 10:00 won 6 of 8 matches.
Most banned: lycan (6), slark (5), bounty_hunter (5), doom_bringer (5), chen (5).
```

- **Opening picks hide lanes:** 12 of 16 first picks were supports (`25.0%`
  cores, median 1,764 net worth at 10:00).
- **Closing picks are always cores:** all 16 fifth picks finished in their
  team's top 3 net worth at 10:00 (median 4,142 net worth, `77.5%` lane
  efficiency, 27,665 hero damage).
- **Closing-pick conversion:** the team whose 5th pick had the higher 10-minute
  net worth won 6 of the 8 matches (including Dire's Razor in `8974053011`,
  Radiant's Invoker in `9097868416`, Dire's Kez in `9101299342`, and Dire's
  Luna in `9101479361`).

## The recipe

<<< @/examples/cookbook/draft.py{python}

## What this does not say

- **Which team had first pick.** Per-team `slot_index` gives each team's
  internal pick order (`1–5`) and ban order (`1–7`) even when a replay starts
  recording mid-draft; reconstructing exact interleaved turn order (`1–24`)
  between Radiant and Dire requires full draft ticks or the match's postgame
  summary.
- **Role swaps during the draft.** `core` is computed from 10-minute net worth
  rank rather than lobby role labels, so a flex opening pick that played core
  is counted as a core.
- **All Pick drafts.** Because All Pick bans have no team owner (`team == 0`)
  and picks reveal in blind phases, `draft_table()` returns an empty DataFrame
  when `match.game_mode != 2`.

## Variations

- Group `ban_table(match)` by `ban_num <= 3` vs `ban_num >= 4` to separate
  first-phase meta bans from targeted late-draft bans.
- Join `pick_num` with [Lanes](./lanes) to compare closing-pick lane net worth
  against deaths and TP rotations before 10:00.
- Compare `nw_10m` across `phase` on your own team's tournament replays to see
  whether last-pick mid or last-pick carry wins more lanes.