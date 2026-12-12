# Did Buybacks Save the Fight or the Base — or End in a Dieback?

**Question.** When a hero buys back, how much gold did it cost, did they
re-enter the fight or keep an allied building standing, and how often did they
die back?

## The facts

- `player.buybacks`: every buyback (`BuybackEvent`) with its replay tick, gold
  cost (`cost`), whether the cost came straight from the gold ledger
  (`cost_exact`), and the estimated `reliable_gold` / `unreliable_gold` split.
- `match.fights` (read via `gem.fight_at_tick()`): the fight window containing
  the buyback and its kill-count `winner` (`"radiant"`, `"dire"`, `"draw"`).
- `match.combat_log`: hero combat after the buyback tick (whether the hero
  re-entered the fight) and subsequent non-reincarnating hero deaths
  (`not will_reincarnate`).
- `match.towers` and `match.barracks`: allied structures lost within `WINDOW_S`
  (120 in-game seconds) after the buyback.
- `match.game_clock`: pause-aware in-game seconds for every delay and window.

Two death horizons are tracked separately: a **fast dieback** within
`DIEBACK_S` (120 in-game seconds, usually the same engagement or retreat) and
**died on cooldown** within `COOLDOWN_S` (480 in-game seconds, buyback's
8-minute cooldown).

## On one match

`python examples/cookbook/buybacks.py 8974053011.dem`:

```text
  match_id  buyback  time    team              hero  cost  fight fight_winner  reentered  next_death_s  dieback  buildings_lost
8974053011        1 18:19 radiant     bounty_hunter   410     18         dire       True            20     True               1
8974053011        2 30:10 radiant      ember_spirit  1183     26         dire       True            28     True               3
8974053011        3 30:12 radiant            dazzle   655     26         dire       True           454    False               3
8974053011        4 33:41 radiant     bounty_hunter   563     28         dire       True            19     True               0
8974053011        5 37:21 radiant abyssal_underlord  1507     33         dire       True            15     True               2

5 buybacks (4,318 gold total, median 655): 5 re-entered the same fight, buyer's team won 0 of 5 decided fights, 4 died back within 120 s (5 within the 8-minute cooldown), and 4 still lost an allied building within 120 s.
```

Radiant used all five buybacks while playing from behind. Every hero got back
into the fight, but four of the five died again within 28 seconds — and in
fight 26 (30:10) Radiant spent 1,838 gold across Ember Spirit and Dazzle and
still lost bottom tier-3 and both bottom barracks.

## Across the fixtures

Over the 8 local fixture replays (38 buybacks in 7 of them; the 25-minute match
`9097870389` had none):

- **Total gold spent:** 58,144 gold (median 1,180 gold; all 38 exact from the
  gold ledger, 81.4% from unreliable gold and 18.6% from reliable gold).
- **Who buys back:** losing teams spent 23 buybacks (32,390 gold) versus
  winning teams' 15 (25,754 gold).
- **Fight outcomes:** 35 of 38 re-entered the same fight, yet the buying team
  won only 5 of 32 decided fights — most buybacks happen in fights a team is
  already losing.
- **Diebacks and buildings:** 14 of 38 died back within 2 minutes (24 of 38
  died again during the 8-minute cooldown), and 14 of 38 still lost an allied
  tower or barracks within 2 minutes.

Late-game matches look very different from one-sided games: in the 73-minute
fixture `9101299342` (19 buybacks, 40,803 gold total), both teams used
three-hero defensive buybacks at 51:00 and 63:40 with zero diebacks and zero
buildings lost, before Dire's four offensive buybacks after 70:00 closed the
game.

## The recipe

<<< @/examples/cookbook/buybacks.py{python}

## What this does not say

- **Whether the buyback was a mistake.** A defensive buyback that loses the
  fight on kills can still force the enemy back and save barracks — look at
  `buildings_lost == 0` alongside `fight_winner`.
- **Gold earned or lost after buying back.** Buybacks carry a post-buyback
  unreliable-gold penalty and respawn penalty that are not added to `cost`.
- **Why a hero bought back outside a fight.** When `fight` is `<NA>`, the hero
  bought back after a fight window closed or to defend a push without hero
  deaths.

## Variations

- Group by team and match winner (`match.radiant_win`) to compare defensive vs
  game-closing buybacks.
- Check `reliable_gold` vs `unreliable_gold` to see how often heroes had saved
  reliable gold for buyback.
- Join `fight` with [Fights and Kills](./fights) or [Objectives](./objectives)
  to inspect which specific towers or Roshan kills followed a buyback.