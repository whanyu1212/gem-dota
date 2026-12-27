# Models

Typed output dataclasses produced by `gem.parse()`.

See also: [Full Match Data](../guides/04_match_data.md), [Time Series and DataFrames](../guides/05_timeseries.md), and [DataFrames Reference](dataframes.md).

## Key dataclasses

| Type | Role |
|---|---|
| `ParsedMatch` | Top-level match container: metadata, `game_clock`, `players`, `combat_log`, `draft`, `fights`, `opendota_teamfights`, `wards`, `runes`, `towers`, `barracks`, `roshans`, `tormentors`, `shrines`, `aegis_events`, `smoke_events`, `neutral_item_finds`, `neutral_creeps`, `camp_stacks`, and visibility streams |
| `ParsedPlayer` | Per-player identity (`steam_id`, `account_id`, `hero_name`, `team`), sampled time series, minute series (`gold_t`, `xp_t`, `lh_t`, `dn_t`, `tower_damage_t`, `hero_damage_t`, `camps_stacked_t`), `gold_ledger`, `buybacks`, `assists_log`, `purchase_log`, `damage_by_type`, and lane stats |
| `GameClock` | Pause-aware conversion between replay ticks and in-game seconds (`game_time_at`, `game_seconds_at`, `tick_at`, `format_tick`) |
| `GoldLedger` / `GoldLedgerSnapshot` | End-of-game and per-minute earned, spent, and lost gold breakdown |
| `BuybackEvent` | Buyback tick, exact gold cost from the ledger, and reliable/unreliable split |
| `NeutralItemFoundEvent` | Crafted neutral item tier, item key, enhancement key, and player ID from `DOTA_UM_FoundNeutralItem` |
| `HeroVisibilityEvent` / `EntityVisibilityEvent` | Authoritative per-team visibility transitions for player heroes and networked NPC entities |
| `VisionModifierEvent` / `VisionModifierPairingIssue` | *(Experimental)* Evidence-preserving reveal modifier lifecycles and pairing diagnostics |

## Team perspective

What could Radiant see one tick before the gank? Pass `perspective="radiant"`
or `"dire"` to `match.at()` for an immutable `TeamGameState`. The same query
accepts a clock string such as `"32:15"`, game seconds or a replay tick.

```python
import gem
from gem import StateConfig

config = StateConfig.from_layers(
    "heroes", movement_hz=30
)
match = gem.parse(
    "9097870389.dem", state=config
)
view = match.at(
    tick=62691,
    perspective="radiant",
)
hero = view.player(6)
if hero and hero.last_seen:
    sample = hero.last_seen
    print(sample.position)
    print(sample.age_seconds)
```

At tick 62691, slot 6 is hidden. Radiant last saw that hero at tick 62362,
about 10.97 game seconds earlier. The position belongs to that earlier tick.
At 62692 the hero becomes visible again. This records what the team could
see. It cannot tell you whether anyone noticed.

- `heroes` always has ten slots. `player(0)` through `player(4)` are Radiant
  and slots 5–9 are Dire. Both sides use the same rules for position samples.
- `visible_enemies` includes every visible enemy. A hero's `current` sample
  can be old or absent. Each reveal requires a fresh eligible observation.
- `last_seen_enemies` contains only hidden enemies with a `last_seen` sample.
  Its position stays fixed while hidden. `age_seconds` measures time since
  observation and `hidden_seconds` measures time since vision was lost.
  Both exclude pauses. Tick counts include them.
- Unknown visibility clears both samples, including past the recording.
  With `state=True` alone you get visibility without positions. Enable the
  heroes layer and movement for positions. Treat parsed data as read-only
  because each team's visibility index is cached on first use.

By default the team view omits health and mana. It always omits hero names,
entity handles, current inventory, the other team's vision and estimates. Omitting `perspective` or passing
`"spectator"` returns the full `GameState`. Keep the parsed match and its
exports separate from data you share with a team.

### Visible non-hero entities

When could Radiant see a Dire observer ward? Use the same match with
`include_entities=True`. This works with the heroes layer alone, even
without movement samples.

```python
view = match.at(
    tick=37054,
    perspective="radiant",
    include_entities=True,
)
rows = view.visible_entities or ()
for npc in rows:
    if npc.kind == "observer_ward":
        t = npc.visible_since_tick
        print(npc.team, t)
```

In replay `9097870389`, Radiant first sees a Dire observer ward at tick
37054. It remains visible through 37099. At 37100 it disappears from
Radiant's view while Dire still sees it. A reveal tells you when vision
began. Losing vision alone cannot establish a kill or expiry.

Each anonymous row describes one active network entity with a positive
visibility bit for the selected side. `team` is 2 for Radiant, 3 for Dire,
4 for neutrals or `None` when unavailable. `visible_since_tick` resets on
a reveal, a replacement or a change of category. A change of affiliation
alone preserves it. Identical rows count separately. Their order follows
category, team and visibility start. Never use row order to track a unit.

| Category | Supported values of `kind` |
| --- | --- |
| Wards | `observer_ward`, `sentry_ward` |
| Creeps | `lane_creep`, `siege_creep`, `neutral_creep`, `creep` |
| Structures | `tower`, `barracks`, `ancient`, `outpost`, `fountain` |
| Other units | `courier`, `roshan`, `tormentor`, selected `summon` and `split` classes |

Cosmic Horrors, Lesser Horrors and Tendrils all appear as `kind="summon"`.
Gem checks the live unit name, summon flag and life state as well as the
observing team's visibility bit. This excludes unrelated vision helpers
that share a network class with Tendrils. A summon can be visible while
its caster is hidden. The row gives no form, caster, owner or health.
Death or loss of vision ends the sighting. Seeing the same slot again
starts a fresh interval.

Only recognized network classes qualify. Hero copies, generic NPCs and
unrecognized classes are omitted. The replay mask cannot establish a unit's
life state or what a player noticed. The view supplies no raw names, owners,
coordinates, placement or removal times, or memory of hidden NPCs.

`visible_entities` is `None` by default. An empty tuple means no supported
visible observations, including beyond the recording. The first request
builds an index for that side. Spectator queries reject this option.

### Combat events and enemy items

What had Radiant seen an enemy use before the gank? Add `include_combat=True`
to a team query. The heroes layer is enough, even without movement samples.

```python
view = match.at(
    tick=29176,
    perspective="radiant",
    include_combat=True,
)
for event in view.combat_events:
    print(event.kind, event.count)
for use in view.known_enemy_items:
    print(use.matched_player_id)
    print(use.item_name)
    print(use.last_observed_tick)
```

In replay `9097870389`, Radiant first sees a use of `item_tango` matching
slot 9 at tick 27848. By 29176 it has seen two. At tick 49388 Radiant
receives an `ITEM` event while the actor is hidden. The count appears
without adding anything to Radiant's item history.

- `combat_events` counts direct Source 2 combat messages **at this exact
  tick**, grouped by kind in alphabetical order. Only a positive visibility
  flag for the selected team counts. Supported kinds are `ABILITY`, `DAMAGE`,
  `DEATH`, `HEAL`, `ITEM`, `MODIFIER_ADD` and `MODIFIER_REMOVE`. Counts omit
  actors, targets, locations, values and message order. A single spell can
  generate several messages.
- `known_enemy_items` summarizes qualifying uses **through this tick**,
  ordered by slot and item. Each row remembers the first and latest ticks
  and the number of messages, even after the hero disappears. A later
  reveal cannot identify a past hidden use.

An item needs a visible `ITEM` message with a recognized item name and
explicit hero and non-illusion flags. The attacker name must match exactly
one visible hero at the end of that tick, in an enemy slot. A conflicting
attacker team rules out the match. The message can lack a team and a unique
actor handle, so a same-name copy can be indistinguishable. This is evidence
of a use matched by name. It cannot establish ownership, purchases, current
inventory, charges, cooldowns or what anyone noticed.

Both fields are `None` by default. When enabled, an empty tuple means no
qualifying evidence. Both tuples are empty past the recording boundary.
The first request builds a separate index for that team. You can combine
this with `include_entities=True`. Spectator queries reject both options.

## Enemy vitals

**Was the target below 30% HP before the hit?** In match 9098298585,
Radiant had observed **657 of 1,915 HP** one tick before damage at 79,624.
That gives 34.3%. Looking at the hit tick would give 347 HP and reverse
the answer.

```python
import gem

config = gem.StateConfig.from_layers(
    "heroes", capture_vitals=True
)
match = gem.parse(
    "9098298585.dem", state=config
)
view = match.at(
    tick=79623,
    perspective="radiant",
    include_vitals=True,
)
target = view.player(6)
if target and target.vitals:
    v = target.vitals
    print(v.hp, v.max_hp, v.hp_pct)
    print(v.hp_tick, v.max_hp_tick)
    print(v.hp_age_seconds)
```

Capture requires the heroes layer. Request the fields separately on each
Radiant or Dire query. Both switches default to `False`. Requesting vitals
without capture raises `RuntimeError`. A spectator query rejects the option.
You can combine it with movement, combat or visible entities.

- `hero.vitals` is `None` for allies, hidden or unknown enemies, and visible
  enemies without a qualifying write. It also stays empty past the recording.
  The last-seen position never carries vitals.
- Each of `hp`, `max_hp`, `mana` and `max_mana` needs an explicit field write
  in a packet ending with the same active, uniquely selected enemy hero
  visible to this team. Losing vision or the binding clears all four fields.
  A reveal can therefore show HP alone.
- Check each field's `_tick` and `_age_seconds`. Even a repeated value counts
  as a write. Ages exclude pauses and are `None` without a clock. In this
  example HP was written at 79,622 and its maximum at 79,562.
- A zero is an observation. `hp_pct` and `mana_pct` are percentages from 0 to
  100 only when both fields are known, the maximum is positive and the value
  is in range. Otherwise they return `None`.

These are replay observations. They cannot establish exact live values between
writes, what the client rendered or whether anyone noticed. The spectator
JSON and world-state exports do not include this team observation history.

[Try the pre-hit recipe](../cookbook/gank-warning.md#was-the-target-low-before-the-hit).

## Hero and courier movement

Pass `movement_hz` to sample living heroes and couriers at packet end.
The ordinary `position` stays paired with the rest of the hero or courier
snapshot. Use `movement.position` for a finer track.

```python
import gem

config = gem.StateConfig.from_layers(
    "heroes", "couriers", movement_hz=15
)
match = gem.parse("9097870389.dem", state=config)
for tick in (51537, 51538):
    hero = match.at(tick=tick).player(1)
    if hero and hero.movement:
        point = hero.movement
        print(point.sample_tick, point.position)
```

Death Prophet moves from (12069.78125, 20804.65625) at tick 51536 to
(10883.9375, 20843.5) at 51538. The query at 51537 still returns the
earlier point. The ordinary hero sample remains at tick 51530.

Choose an integer from 5 through 30 Hz. On the eight 7.41 and 7.42 fixtures,
15 Hz captures every recorded packet position. Higher settings can only
help when the replay supplies more frequent packets. Lower settings can
miss a turn or show a blink one packet later.

Gem selects the first entity packet in each sampling interval measured
from replay tick zero. It never interpolates. `sample_age_ticks` counts
replay ticks, including pauses. `position_tick` records the last observed
change as of the sample, so it can be much older for a stationary unit.

Movement is available on existing rows only. It is `None` when disabled
(including plain `state=True`), dead, inactive or missing a reliable binding
or position. The first living position after a gap or respawn is sampled
immediately. Packet-level life can change before the ordinary hero
snapshot catches up. The units layer keeps its own position history.

## Building health at a tick

Radiant’s mid Tier 1 tower fell at tick 36458 in match 8974053011. Both
the last positive HP reading and the zero appear at 07:09 on the clock.
Use ticks to distinguish them.

```python
import gem

config = gem.StateConfig.from_layers("buildings")
match = gem.parse("8974053011.dem", state=config)
for tick in (36457, 36458, 36760, 36910):
    tower = match.at(tick=tick).building("dota_goodguys_tower1_mid")
    assert tower is not None
    print(tick, tower.health, tower.life_state, tower.destroyed_tick)
```

| Tick | HP | Raw life state | First zero HP tick |
|---|---:|---|---|
| 36457 | 8 | 0 (alive) | `None` |
| 36458 | 0 | 1 (dying) | 36458 |
| 36760 | 0 | 2 (dead) | 36458 |
| 36910 | 0 | 2 (dead) | 36458 |

The entity disappears at 36910. Its terminal reading remains available.
An Ancient can still report life state 0 at zero HP. Use `destroyed` to
check for an observed zero. Disappearance alone never establishes destruction.

With `state=True` or the `buildings` layer, iterate over `state.buildings`
to discover map names. The 7.41 and 7.42 fixtures show 22 towers, 12 barracks,
two Ancients, two fountains and two outposts. Counts depend on what the replay
has shown by the query tick. The two Tier 4 towers have distinct map names
ending in `tower4_top` and `tower4_bot`. Outposts keep their names when their
team changes. Positions use the same XY coordinates as heroes.

## Building protection

The `buildings` layer also tracks glyph and backdoor protection. Both effects
can be active on the same building. In match 9097868416, Dire used glyph at
18:33 while its bottom Tier 2 tower already had backdoor protection.

```python
import gem

config = gem.StateConfig.from_layers(
    "buildings"
)
match = gem.parse(
    "9097868416.dem", state=config
)
state = match.at(tick=60400)
tower = state.building(
    "dota_badguys_tower2_bot"
)
dire = state.glyph(3)

assert tower and tower.glyph_active
assert tower.backdoor_active
assert dire and dire.charges == 1
assert dire.last_use_tick == 60400
```

Use `glyph_active` and `backdoor_active` for observed effects. They can be
`None` before live modifier data arrives. A tower may retain its
`backdoor_ability` while the effect is absent. The application ticks refer
only to current effects. `protection_observed_tick` tracks changes separately
from the building’s HP and position.

Team 2 is Radiant and team 3 is Dire. Team cooldowns and active ends are
absolute engine timestamps. A team can have a charge while the next one
recharges. On 7.41 the replay omits charges and the team active deadline.
Check individual buildings for glyph coverage on either patch.

## Projectiles at a tick

Select `projectiles` to read exact-tick messages and open linear flights.
Plain `state=True` keeps the six default layers and returns `None` for
`state.projectiles`. To keep those layers as well, pass
`gem.DEFAULT_STATE_LAYERS | {"projectiles"}` as the `layers` argument to
`gem.StateConfig`.

```python
import gem

config = gem.StateConfig.from_layers(
    "projectiles"
)
match = gem.parse(
    "8974053011.dem", state=config
)
shots = match.at(tick=37544).projectiles
handles = [
    f.launch.handle for f in shots.linear
]
assert handles == [3086, 3087]
assert shots.estimated_tracking is None
later = match.at(tick=37550).projectiles
assert not later.linear
```

- `events` preserves message order on the queried replay tick. Use
  `event_id` to distinguish launches even when a handle repeats.
  Same-tick creates and destroys remain visible here.
- `linear` contains creations through the tick before destruction or handle
  reuse. `launch.origin` is observed world XY. `estimated_position` advances it
  by velocity and unpaused time from first observation. Unsupported motion
  or missing coordinates leave the estimate unavailable.
- `launches` selects tracking launches from `events`. Use `observed_tick` for
  replay joins. The raw `launch_tick` follows the engine clock. Entity handles
  include serials. An associated entity need not be the caster or owner.

### Optional tracking estimates

```python
config = gem.StateConfig.from_layers(
    "projectiles", estimate_tracking=True
)
match = gem.parse(
    "9101190574.dem", state=config
)
shots = match.at(tick=34186).projectiles
for flight in shots.estimated_tracking:
    print(
        flight.launch.handle,
        flight.position,
    )
```

Tracking projectiles rarely report destruction. Even selecting every layer
leaves `estimated_tracking` disabled unless you set the flag. When enabled,
the tuple contains straight-line estimates toward a fixed launch-time point.
The model uses reported locations or packet-end entity centers. A source
that leaves during the packet can use its pre-delta center. This ignores
attachment offsets and later target movement. Flights without usable endpoints,
positive speed or nonzero distance are omitted.

The estimate ends at nominal arrival, earlier explicit destruction or handle
reuse. Both models freeze movement from the first packet showing a pause
until the first packet showing play has resumed. Those observation ticks
can differ from the final game clock. A dodge message identifies a target slot and
a particle control point changes an effect. Neither closes a flight.
After a parse error the last complete packet bounds the projectile history.
No projectile rows are returned beyond the recording. Never infer a hit,
damage, successful dodge or actual expiry from these estimates.

## Lane and siege creeps at a tick

Select `creeps` explicitly. Plain `state=True` keeps the six default layers.
To add creeps to those layers, use
`gem.StateConfig(layers=gem.DEFAULT_STATE_LAYERS | {"creeps"})`.

```python
import gem

config = gem.StateConfig.from_layers("creeps")
match = gem.parse("9101299342.dem", state=config)
wave = [c for c in match.at(tick=65742).creeps if c.life_start_tick == 65742]
print(len(wave))  # 18
print(sum(c.kind == "siege" for c in wave))  # 3
```

Each row represents a living, active creep. A preloaded creep can have
positive HP while waiting to spawn. Its `first_seen_tick` can therefore be
earlier than `life_start_tick`. Rows disappear on death, leave or removal,
and queries beyond the last recorded tick return no creeps. An empty result
after the recording ends gives no evidence of a death.

Use `(handle, life_start_tick)` to join a converted creep to the same life
in `units`. Keep `spawn_team` for the original side and `team` for the current
side. The replay can omit names and upgrade tiers, as in 7.41. In that case
the network class, attack type and linked abilities can still identify the
role. Unknown values stay `None`.

The index retains changes to HP and world XY at packet end. `movement_hz`
only affects heroes and couriers. Check `position_tick` for the last change
and `status_tick` for the latest health or identity change. When a creep
is attached to a parent, its coordinates can be relative to that parent,
so `position` and `position_tick` are both `None`.

## Summons and illusions at a tick

Enable `units` to follow supported living units separately from the ten
heroes. In match 9097870389, a wolf changed teams at 12:25. Its original
player field stayed at 5 even after player 3 took ownership.

```python
import gem

config = gem.StateConfig.from_layers("units")
match = gem.parse("9097870389.dem", state=config)
for tick in (49095, 49096):
    units = match.at(tick=tick).units
    wolf = next(u for u in units if u.handle == 6473955)
    print(wolf.life_start_tick, wolf.team, wolf.owner_player_id)
# 48976 3 5
# 48976 2 3
```

Use `owner_player_id` for the player identified by the current owner
handle. It can be `None`. The control mask can have zero or several bits
set. An illusion can copy an enemy hero, so its `replicated_hero_handle`
and `illusion_caster_handle` answer separate questions.

Within a match, group observations by `(handle, life_start_tick)`. A Chaos
Knight illusion can return with the same handle after death. The first
observed living tick may precede conversion. Absence from a query can also
mean the entity left observation or lost its qualifying modifier.

Arc Warden’s Tempest Double appears as `kind="tempest_double"` in
`match.at(tick=tick).units` and `state_unit_status.kind`. The replay can
keep the same `modifier_arc_warden_tempest_double` on one handle across
several lives. Gem checks that marker on an unassigned Arc Warden and
uses the entity’s own life state to close each life. A cast or the
short-lived debuff alone cannot identify the double. On 7.42, the raw
`clone_flag` was false even on confirmed doubles. Ordinary Arc Warden
illusions still have `kind="illusion"`.

Bex & Bogg’s Cosmic Horrors, Lesser Horrors and Tendrils appear as
`kind="summon"` in spectator queries and exports. Use `unit_name` to
distinguish `npc_dota_bex_cosmic_horror`, `npc_dota_bex_cosmic_horror_lesser`
and `npc_dota_bex_tendril`. Both Horror forms share a network class.
Tendrils share theirs with unrelated entities. Gem requires a matching
class, unit name and summon flag.

In match `9165298331`, handle `6538028` starts lives at ticks 6700 and
7654. Enchantress takes ownership at ticks 6722 and 7702. Each transfer
changes the owner and team while preserving `life_start_tick`. A copied
spell can also produce a Rubick-owned Horror. These observations alone
cannot identify the originating cast, its victim or a Lesser Horror’s
parent. [Team queries](#visible-non-hero-entities) show only anonymous
sightings while the summons are visible.

The layer also covers the observed summons of Beastmaster, Enigma, Invoker,
Lycan and Warlock, Necronomicon units, controlled skeletons, illusions,
Meepo clones, Dazzle projections, Brewmaster and controlled mud golem
splits, and creeps with live domination or Infest evidence. Ordinary lane
creeps, wards and temporary map objects are excluded. On 7.41, use
`class_name` when the replay omits `unit_name`.

## Inventory at a fight

Enable the heroes layer and query the opening tick of the fight window. A purchase can
precede delivery, so check the slot where the replay actually shows the item.

```python
import gem

match = gem.parse("replay.dem", state=gem.StateConfig.from_layers("heroes"))
for fight in match.fights:
    for hero in match.at(tick=fight.start_tick).heroes:
        inventory = hero.inventory
        if inventory is None:
            continue
        for item in inventory.items:
            if item.name == "item_black_king_bar":
                print(hero.hero_name, item.location, item.slot, inventory.observed_tick)
```

The index tracks changes to hero slots and held item entities. At packet end it
rereads affected heroes, so a move and a charge update in the same packet appear
together. It keeps the final change at each tick, including changes to charges
alone. Changes between packets are invisible. `observed_tick` is the last
inventory change at or before the query and can differ from the hero's
`sample_tick`. Track the same `handle` across moves.

Slots 0–5 are main, 6–8 backpack, 9–14 stash, 15 TP and 16 neutral on the
7.41 and 7.42 fixtures. The separate neutral
enhancement slot is outside this range. An inventory of `None` means no usable
observation. An empty `items` tuple with no `unknown_slots` means all tracked
slots were empty. An occupied slot can have an unresolved name or missing charge
counts. A missing count is `None`, while zero is an observed value.

## Courier health and deliveries

Enable `couriers` alone to inspect cargo, or include `heroes` to follow the same
item handle across a transfer. For example, inspect the first courier death
and the items still on that courier.

```python
import gem

match = gem.parse("replay.dem", state=gem.StateConfig.from_layers("couriers"))
if match.courier_deaths:
    tick = match.courier_deaths[0].tick
    for courier in match.at(tick=tick).couriers:
        if courier.status_tick == tick and courier.alive is False:
            print(courier.handle, courier.owner_player_id, courier.hp, courier.life_state)
            if courier.inventory is not None:
                for item in courier.inventory.items:
                    print(item.slot, item.handle, item.name, item.charges, item.secondary_charges)
```

Each courier appears at its first packet boundary and leaves on deletion or
replacement. Death alone does not remove it or empty its cargo. The full
`handle` includes the entity serial. `owner_player_id` comes directly from
`m_nPlayerOwnerID`. Team, control permissions and who bought an item cannot
establish who carried it.

- `status_tick` and `status_age_ticks` date the last change to the owner, HP,
  max HP or raw life state. `alive` is derived from `life_state == 0` and
  stays `None` when life state is missing.
- `inventory.observed_tick` and `inventory.age_ticks` date the last slot or
  item-detail change. Slots 0–24 are raw vector indices on 7.41 and 7.42.
  Recipes can appear in slots 6 and 7. Missing slots, empty slots, unresolved
  handles and zero charges follow the same rules as hero inventory.
- `sample_tick` and `sample_age_ticks` date the team, action `state`, flight
  and position at first appearance and on the regular courier cadence.
  `state` is the raw decoded `m_nCourierState`, falling back to
  `m_iCourierState`. It can differ from the legacy `match.courier_snapshots`,
  which read only `m_iCourierState`. Use `life_state` for deaths and returns.
  The bot-world courier enum uses a separate encoding.

Packet observations use the final values at or before the query tick. In
replay 8974053011, sentry handle 5096464 moved from player 9's stash to
courier 8110598 at tick 23076 and into hero slot 7 at tick 25186.

## Active modifiers at a fight

Use the heroes layer to see what was already affecting a hero at the
opening tick of a fight. In match 9101190574, check Batrider for a stun
at the start of the seventh fight window.

```python
import gem

match = gem.parse(
    "9101190574.dem", state=True
)
tick = match.fights[6].start_tick
state = match.at(tick=tick)
hero = state.hero("Batrider")
assert hero is not None

effects = hero.active_modifiers
if effects is None:
    print("Unknown modifiers")
else:
    stun = "modifier_stunned"
    for m in effects:
        if m.name == stun:
            t = m.first_observed_tick
            print(m.ability_name, t)
```

The result is `chaos_knight_chaos_bolt` and `45474`.
Batrider's last hero sample was at tick 45470.
Chaos Knight's Chaos Bolt stunned him at 45474. The fight window opened
at **45486 (07:55)**, so the query includes the stun. Its removal first
appears at 45528. Querying at `hero.sample_tick` would miss the stun.

- **Membership.** Each `ActiveModifier` comes from live `ActiveModifiers`
  updates for the canonical hero's full handle. `None` means the set is
  unknown. An empty tuple means the previously observed set is now empty.
  Missing names and omitted stack counts remain `None`. Zero is a reported count.
- **Instances.** Passives, item effects and repeated names are included.
  Identify an instance by `(parent_handle, index, serial_num)`. In replay
  8974053011 at tick 32566, Underlord had ten Atrophy Aura creep buffs from
  the same caster and a separate damage counter reporting 20.
- **Timing.** `first_observed_tick` stays fixed on refresh. `observed_tick`
  dates the latest payload, including repeats. The final packet at a tick wins.
  A removal or replacement of the table row ends the observation. An effect
  can start and finish between updates, and the combat log can differ by a
  packet. Sign-on and full snapshots can contain future rows and are excluded.
- **Sources and duration.** Caster player IDs and ability or item names are
  resolved at observation. A raw handle can remain available when its source
  cannot be resolved. `creation_time_s` is engine game time and can change on
  refresh. `duration_s` records the reported duration. Neither field predicts
  when an effect disappears.

## Teleports at a fight

Where was Lifestealer planning to go when the fight began? In match
8974053011, the fight opens at tick 36276 (07:03), partway through a
five-second Town Portal Scroll channel.

```python
import gem

match = gem.parse(
    "8974053011.dem", state=True
)
state = match.at(tick=36276)
hero = state.player(4)
assert hero and hero.teleport
tp = hero.teleport
print(tp.planned_destination)
print(tp.remaining_s)
```

The reported destination is about `(9267, 18079)` in the same world
coordinates as `hero.position`. The countdown shows **1.7 seconds** left.
The channel actually ends early at tick 36326. That later observation
doesn't affect the answer at 36276.

- **Membership.** `hero.teleport` follows a single live `modifier_teleporting`
  on the canonical hero. It can persist briefly after the item disappears.
  It is `None` when the row is absent, ambiguous or unknown. Check
  `hero.active_modifiers` for the underlying observations.
- **Time.** `elapsed_s` uses the reported creation time and freezes during
  pauses. `remaining_s` assumes an uninterrupted channel. It can reach zero
  while the modifier is still present. Missing timing evidence leaves the
  corresponding values at `None`.
- **Position.** `reported_start` and `planned_destination` come from the
  modifier. The hero can move during the channel and land elsewhere.
  Boots of Travel also use `item_tpscroll`. A unique incoming Travel marker
  with matching caster, source handle and creation time supplies
  `target_handle` even when the target is a creep. The planned point
  doesn't follow that unit. Twin Gates and Underlord portals use separate
  modifiers and are outside this view.

## Cooldowns at a fight

With the same heroes layer enabled, read the last observed cooldown for each
copy of Black King Bar or a learned ability at the opening tick.

```python
for fight in match.fights:
    for hero in match.at(tick=fight.start_tick).heroes:
        for cd in hero.cooldowns:
            if cd.name in {"item_black_king_bar", "axe_berserkers_call"}:
                seconds = "unknown" if cd.remaining_s is None else f"{cd.remaining_s:.1f}s"
                print(hero.hero_name, cd.name, cd.slot, seconds, cd.observed_tick)
```

`remaining_s` is the replay's last `m_fCooldown` reading in seconds. For
example, in replay 8974053011 player 6's BKB changed to 95 seconds at tick
75352. At 75355 the answer is still 95, with `age_ticks == 3`. The next
reading, about 94.9, first appears at 75356. The index never counts down
between packets or during a pause. A reset or reduction appears when observed.
`length_s` reports the separate, quantized `m_flCooldownLength` field. It
can stay positive after expiry or be zero during a countdown.

Each entry identifies its `kind` and raw slot. Match items to `inventory.items`
by `handle`, including across moves. Ability slots 0–31 require a positive
`m_iLevel` at the packet boundary, which can differ from the sampled
`ability_levels`. This includes learned passives and talents. Missing slots
give no evidence. A missing or invalid reading is `None`. Zero means the
replay reported zero cooldown. Charges, mana, slot restrictions and other
conditions can still prevent use.

## Facing, respawn and buyback

With `gem.parse(path, state=True)`, each hero has three independent packet
histories. Query them at a replay tick or an in-game timestamp.

```python
for hero in match.at("24:35").heroes:
    if hero.facing is not None:
        print(hero.hero_name, hero.facing.yaw_degrees, hero.facing.observed_tick)
    for timer in (hero.respawn, hero.buyback_cooldown):
        if timer is not None:
            print(timer.deadline_s, timer.remaining_s, timer.age_ticks)
```

`facing.yaw_degrees` is the second component of
`CBodyComponent.m_angRotation`. Zero points along +X and 90° along +Y.
The 7.41 and 7.42 fixtures encode yaw in 1.40625° steps. A hero can turn
without moving. Position and `alive` still come from the older hero sample.

`deadline_s` preserves the observed engine timestamp in seconds. The hero
supplies `m_flRespawnTime` and the player's team row supplies
`m_vecDataTeam.NNNN.m_flBuybackCooldownTime`. Both start at zero on these
replays. Respawn commonly resets to −1 on revival. For a positive deadline,
`remaining_s` subtracts the pause-aware engine time at the query and clamps
the result at zero. A missing timer is `None`. Remaining time can also be
`None`, for example when a positive deadline needs a clock anchor that has
yet to be observed. Expiry alone establishes neither revival nor buyback
eligibility.

At tick 56576 in replay 8974053011, player 3 bought back. The raw respawn
deadline stayed at 1919.73 engine seconds, but packet-level life state
returned to alive, so `respawn.remaining_s` became zero immediately.
The buyback cooldown had about 480 seconds left. Each `observed_tick`
tracks the last change to the value or its binding, including the alive
transition for respawn. During a pause, `age_ticks` grows while the
countdown stays frozen.

---

## Generated API

## Module `gem.results.models`

Output data models for gem replay parsing.

Source: [src/gem/results/models.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L1)

### Top-level classes

### `VisibilityState`

```python
class VisibilityState(str, Enum)
```

A team's authoritative visibility state for one hero entity.

Source: [src/gem/results/models.py:43](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L43)

### `HeroVisibilityEvent`

```python
class HeroVisibilityEvent
```

A visibility-state transition for one canonical player hero identity.

Source: [src/gem/results/models.py:60](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L60)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `player_id` | `int` | `-` |
| `hero_name` | `str` | `-` |
| `entity_index` | `int` | `-` |
| `entity_serial` | `int` | `-` |
| `radiant_state` | `VisibilityState` | `-` |
| `dire_state` | `VisibilityState` | `-` |

### `EntityVisibilityEvent`

```python
class EntityVisibilityEvent
```

Packet-boundary visibility evidence for one networked Dota NPC entity.

Source: [src/gem/results/models.py:83](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L83)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `entity_index` | `int` | `-` |
| `entity_serial` | `int` | `-` |
| `class_name` | `str` | `-` |
| `npc_name` | `str` | `-` |
| `team` | `int \| None` | `-` |
| `active` | `bool` | `-` |
| `radiant_state` | `VisibilityState` | `-` |
| `dire_state` | `VisibilityState` | `-` |

### `VisionModifierSemantic`

```python
class VisionModifierSemantic(str, Enum)
```

How a tracked modifier contributes vision evidence.

Source: [src/gem/results/models.py:114](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L114)

### `VisionModifierLifecycleStatus`

```python
class VisionModifierLifecycleStatus(str, Enum)
```

Best-supported lifecycle state for a modifier application.

Source: [src/gem/results/models.py:125](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L125)

### `VisionModifierCloseEvidence`

```python
class VisionModifierCloseEvidence(str, Enum)
```

Evidence supporting the lifecycle close classification.

Source: [src/gem/results/models.py:136](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L136)

### `VisionModifierPairingStatus`

```python
class VisionModifierPairingStatus(str, Enum)
```

Confidence with which a removal was paired to an application.

Source: [src/gem/results/models.py:147](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L147)

### `VisionModifierTeamSource`

```python
class VisionModifierTeamSource(str, Enum)
```

Evidence source used to attribute a modifier participant's team.

Source: [src/gem/results/models.py:158](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L158)

### `VisionModifierEvent`

```python
class VisionModifierEvent
```

One tracked vision-relevant modifier application and its evidence.

Source: [src/gem/results/models.py:169](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L169)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `end_tick` | `int \| None` | `-` |
| `modifier_name` | `str` | `-` |
| `target_name` | `str` | `-` |
| `caster_name` | `str` | `-` |
| `caster_team` | `int` | `-` |
| `semantic` | `VisionModifierSemantic` | `VisionModifierSemantic.DIRECT_TARGET_REVEAL` |
| `lifecycle_status` | `VisionModifierLifecycleStatus` | `VisionModifierLifecycleStatus.OPEN` |
| `close_evidence` | `VisionModifierCloseEvidence` | `VisionModifierCloseEvidence.UNOBSERVED` |
| `pairing_status` | `VisionModifierPairingStatus` | `VisionModifierPairingStatus.EXACT` |
| `target_is_hero` | `bool` | `True` |
| `caster_is_hero` | `bool` | `False` |
| `caster_is_illusion` | `bool` | `False` |
| `target_is_illusion` | `bool` | `False` |
| `caster_is_hero_present` | `bool` | `False` |
| `target_is_hero_present` | `bool` | `False` |
| `caster_is_illusion_present` | `bool` | `False` |
| `target_is_illusion_present` | `bool` | `False` |
| `target_team` | `int` | `0` |
| `caster_team_source` | `VisionModifierTeamSource` | `VisionModifierTeamSource.UNKNOWN` |
| `target_team_source` | `VisionModifierTeamSource` | `VisionModifierTeamSource.UNKNOWN` |
| `add_attacker_team` | `int \| None` | `None` |
| `add_target_team` | `int \| None` | `None` |
| `remove_attacker_team` | `int \| None` | `None` |
| `remove_target_team` | `int \| None` | `None` |
| `add_source` | `CombatLogSource` | `CombatLogSource.UNKNOWN` |
| `remove_source` | `CombatLogSource \| None` | `None` |
| `add_game_time_s` | `int \| None` | `None` |
| `remove_game_time_s` | `int \| None` | `None` |
| `add_modifier_duration_s` | `float \| None` | `None` |
| `remove_modifier_duration_s` | `float \| None` | `None` |
| `add_modifier_elapsed_duration_s` | `float \| None` | `None` |
| `remove_modifier_elapsed_duration_s` | `float \| None` | `None` |
| `add_aura_modifier` | `bool \| None` | `None` |
| `remove_aura_modifier` | `bool \| None` | `None` |
| `remove_modifier_purged` | `bool \| None` | `None` |
| `remove_modifier_purged_duration_s` | `float \| None` | `None` |
| `remove_caster_name` | `str` | `''` |
| `remove_caster_is_hero` | `bool \| None` | `None` |
| `remove_target_is_hero` | `bool \| None` | `None` |
| `remove_caster_is_illusion` | `bool \| None` | `None` |
| `remove_target_is_illusion` | `bool \| None` | `None` |
| `evidence_gaps` | `list[str]` | `field(...)` |

### `VisionModifierPairingIssue`

```python
class VisionModifierPairingIssue
```

Removal evidence that could not be paired to one application safely.

Source: [src/gem/results/models.py:269](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L269)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `reason` | `str` | `-` |
| `modifier_name` | `str` | `-` |
| `caster_name` | `str` | `-` |
| `target_name` | `str` | `-` |
| `source` | `CombatLogSource` | `CombatLogSource.UNKNOWN` |
| `candidate_add_ticks` | `list[int]` | `field(...)` |
| `game_time_s` | `int \| None` | `None` |
| `modifier_duration_s` | `float \| None` | `None` |
| `modifier_elapsed_duration_s` | `float \| None` | `None` |
| `attacker_team` | `int \| None` | `None` |
| `target_team` | `int \| None` | `None` |
| `caster_is_hero` | `bool \| None` | `None` |
| `target_is_hero` | `bool \| None` | `None` |
| `caster_is_illusion` | `bool \| None` | `None` |
| `target_is_illusion` | `bool \| None` | `None` |
| `aura_modifier` | `bool \| None` | `None` |
| `modifier_purged` | `bool \| None` | `None` |
| `modifier_purged_duration_s` | `float \| None` | `None` |

### `SmokeParticipant`

```python
class SmokeParticipant
```

One hero's observed Smoke of Deceit modifier lifecycle.

Source: [src/gem/results/models.py:313](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L313)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `hero_name` | `str` | `-` |
| `player_id` | `int \| None` | `-` |
| `applied_tick` | `int` | `-` |
| `removed_tick` | `int \| None` | `None` |
| `modifier_duration_s` | `float \| None` | `None` |
| `modifier_elapsed_duration_s` | `float \| None` | `None` |
| `applied_x` | `float \| None` | `None` |
| `applied_y` | `float \| None` | `None` |
| `removed_x` | `float \| None` | `None` |
| `removed_y` | `float \| None` | `None` |
| `applied_game_time_s` | `int \| None` | `None` |
| `removed_game_time_s` | `int \| None` | `None` |

### `SmokeEvent`

```python
class SmokeEvent
```

One Smoke of Deceit activation.

Source: [src/gem/results/models.py:352](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L352)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `activator` | `str` | `-` |
| `team` | `int` | `-` |
| `smoked` | `list[str]` | `field(...)` |
| `x` | `float \| None` | `None` |
| `y` | `float \| None` | `None` |
| `activation_x` | `float \| None` | `None` |
| `activation_y` | `float \| None` | `None` |
| `participants` | `list[SmokeParticipant]` | `field(...)` |
| `activation_game_time_s` | `int \| None` | `None` |

### `BuybackEvent`

```python
class BuybackEvent
```

One buyback and its gold cost.

Source: [src/gem/results/models.py:387](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L387)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `player_slot` | `int` | `-` |
| `cost` | `int` | `-` |
| `net_worth` | `int` | `-` |
| `cost_exact` | `bool` | `False` |
| `reliable_gold` | `int \| None` | `None` |
| `unreliable_gold` | `int \| None` | `None` |

### `AssistLogEntry`

```python
class AssistLogEntry
```

One scoreboard-credited assist paired with its same-tick hero death.

Source: [src/gem/results/models.py:432](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L432)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `victim` | `str` | `-` |
| `game_time_s` | `int \| None` | `None` |
| `ambiguous` | `bool` | `False` |

### `GoldLedgerSnapshot`

```python
class GoldLedgerSnapshot
```

One reading of a player's gold ledger from the team data entity.

Source: [src/gem/results/models.py:460](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L460)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `game_time_s` | `int` | `-` |
| `hero_kill_gold` | `int` | `0` |
| `creep_kill_gold` | `int` | `0` |
| `neutral_kill_gold` | `int` | `0` |
| `income_gold` | `int` | `0` |
| `building_gold` | `int` | `0` |
| `roshan_gold` | `int` | `0` |
| `bounty_gold` | `int` | `0` |
| `ward_kill_gold` | `int` | `0` |
| `courier_gold` | `int` | `0` |
| `ability_gold` | `int` | `0` |
| `comeback_gold` | `int` | `0` |
| `creep_deny_gold` | `int` | `0` |
| `other_gold` | `int` | `0` |
| `shared_gold` | `int` | `0` |
| `spent_on_items` | `int` | `0` |
| `spent_on_consumables` | `int` | `0` |
| `spent_on_support` | `int` | `0` |
| `spent_on_buybacks` | `int` | `0` |
| `lost_to_death` | `int` | `0` |
| `summon_kill_gold` | `int \| None` | `None` |
| `midas_gold` | `int \| None` | `None` |
| `experimental_gold` | `int \| None` | `None` |
| `experimental2_gold` | `int \| None` | `None` |

### `GoldLedger`

```python
class GoldLedger
```

A player's gold ledger at game end and at every game minute.

Source: [src/gem/results/models.py:542](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L542)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `final` | `GoldLedgerSnapshot \| None` | `None` |
| `per_minute` | `list[GoldLedgerSnapshot]` | `field(...)` |

### `ChatEntry`

```python
class ChatEntry
```

A single chat message from the match.

Source: [src/gem/results/models.py:558](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L558)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `player_slot` | `int` | `-` |
| `channel` | `str` | `-` |
| `text` | `str` | `-` |

### `NeutralItemFoundEvent`

```python
class NeutralItemFoundEvent
```

A neutral item found event emitted by DOTA_UM_FoundNeutralItem.

Source: [src/gem/results/models.py:577](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L577)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `player_id` | `int` | `-` |
| `item_ability_id` | `int` | `-` |
| `item_key` | `str` | `''` |
| `item_tier` | `int` | `0` |
| `tier_item_count` | `int` | `0` |
| `enhancement_ability_id` | `int` | `-1` |
| `enhancement_key` | `str` | `''` |
| `enhancement_level` | `int` | `0` |
| `trinket_level` | `int` | `0` |

### `ParsedPlayer`

```python
class ParsedPlayer
```

Aggregated statistics for one player over a full match.

Source: [src/gem/results/models.py:611](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L611)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `player_id` | `int` | `-` |
| `hero_name` | `str` | `''` |
| `player_name` | `str` | `''` |
| `steam_id` | `int` | `0` |
| `account_id` | `int` | `0` |
| `team` | `int` | `0` |
| `times` | `list[int]` | `field(...)` |
| `gold_t` | `list[int]` | `field(...)` |
| `total_earned_gold_t` | `list[int]` | `field(...)` |
| `net_worth_t` | `list[int]` | `field(...)` |
| `lh_t` | `list[int]` | `field(...)` |
| `dn_t` | `list[int]` | `field(...)` |
| `xp_t` | `list[int]` | `field(...)` |
| `times_min` | `list[int]` | `field(...)` |
| `gold_t_min` | `list[int]` | `field(...)` |
| `total_earned_gold_t_min` | `list[int]` | `field(...)` |
| `total_earned_xp_t_min` | `list[int]` | `field(...)` |
| `net_worth_t_min` | `list[int]` | `field(...)` |
| `lh_t_min` | `list[int]` | `field(...)` |
| `dn_t_min` | `list[int]` | `field(...)` |
| `xp_t_min` | `list[int]` | `field(...)` |
| `total_hero_damage_t_min` | `list[int]` | `field(...)` |
| `total_hero_healing_t_min` | `list[int]` | `field(...)` |
| `total_deaths_t_min` | `list[int]` | `field(...)` |
| `total_stuns_t_min` | `list[float]` | `field(...)` |
| `obs_log` | `list[WardEvent]` | `field(...)` |
| `sen_log` | `list[WardEvent]` | `field(...)` |
| `obs_left_log` | `list[dict[str, Any]]` | `field(...)` |
| `sen_left_log` | `list[dict[str, Any]]` | `field(...)` |
| `obs` | `dict[str, dict[str, int]]` | `field(...)` |
| `sen` | `dict[str, dict[str, int]]` | `field(...)` |
| `damage` | `dict[str, int]` | `field(...)` |
| `damage_taken` | `dict[str, int]` | `field(...)` |
| `damage_by_type` | `dict[str, int]` | `field(...)` |
| `damage_taken_by_type` | `dict[str, int]` | `field(...)` |
| `damage_inflictor` | `dict[str, int]` | `field(...)` |
| `damage_inflictor_received` | `dict[str, int]` | `field(...)` |
| `damage_targets` | `dict[str, dict[str, int]]` | `field(...)` |
| `ability_targets` | `dict[str, dict[str, int]]` | `field(...)` |
| `hero_hits` | `dict[str, int]` | `field(...)` |
| `max_hero_hit` | `dict[str, Any] \| None` | `None` |
| `healing` | `dict[str, int]` | `field(...)` |
| `ability_uses` | `dict[str, int]` | `field(...)` |
| `ability_upgrades_arr` | `list[int]` | `field(...)` |
| `item_uses` | `dict[str, int]` | `field(...)` |
| `final_items` | `dict[int, str]` | `field(...)` |
| `gold_reasons` | `dict[str, int]` | `field(...)` |
| `xp_reasons` | `dict[str, int]` | `field(...)` |
| `kills_log` | `list[CombatLogEntry]` | `field(...)` |
| `purchase_log` | `list[CombatLogEntry]` | `field(...)` |
| `runes_log` | `list[CombatLogEntry]` | `field(...)` |
| `buyback_log` | `list[CombatLogEntry]` | `field(...)` |
| `buybacks` | `list[BuybackEvent]` | `field(...)` |
| `lane_pos` | `dict[str, dict[str, int]]` | `field(...)` |
| `position_log` | `list[tuple[int, float, float]]` | `field(...)` |
| `stuns_dealt` | `float` | `0.0` |
| `kills` | `int` | `0` |
| `deaths` | `int` | `0` |
| `assists` | `int` | `0` |
| `lane` | `int` | `0` |
| `lane_role` | `int` | `0` |
| `is_roaming` | `bool` | `False` |
| `lane_last_hits` | `int` | `0` |
| `lane_denies` | `int` | `0` |
| `lane_total_gold` | `int` | `0` |
| `lane_total_xp` | `int` | `0` |
| `lane_efficiency_pct` | `int` | `0` |
| `lane_gold_adv` | `int \| None` | `None` |
| `lane_xp_adv` | `int \| None` | `None` |
| `net_worth` | `int` | `0` |
| `last_hits` | `int` | `0` |
| `denies` | `int` | `0` |
| `camps_stacked` | `int` | `0` |
| `creeps_stacked` | `int` | `0` |
| `obs_placed` | `int` | `0` |
| `sen_placed` | `int` | `0` |
| `rune_pickups` | `int` | `0` |
| `tower_kills` | `int` | `0` |
| `kda` | `float` | `0.0` |
| `buyback_count` | `int` | `0` |
| `is_radiant` | `bool` | `False` |
| `win` | `int` | `0` |
| `kills_per_min` | `float` | `0.0` |
| `hero_damage` | `int` | `0` |
| `tower_damage` | `int` | `0` |
| `hero_healing` | `int` | `0` |
| `gold_per_min` | `int` | `0` |
| `xp_per_min` | `int` | `0` |
| `total_gold` | `int` | `0` |
| `total_xp` | `int` | `0` |
| `killed` | `dict[str, int]` | `field(...)` |
| `ancient_kills` | `int` | `0` |
| `neutral_kills` | `int` | `0` |
| `lane_kills` | `int` | `0` |
| `courier_kills` | `int` | `0` |
| `observer_kills` | `int` | `0` |
| `sentry_kills` | `int` | `0` |
| `roshan_kills` | `int` | `0` |
| `hero_id` | `int` | `0` |
| `level` | `int` | `0` |
| `gold_spent` | `int` | `0` |
| `life_state_dead` | `int` | `0` |
| `firstblood_claimed` | `int` | `0` |
| `teamfight_participation` | `float` | `0.0` |
| `purchase` | `dict[str, int]` | `field(...)` |
| `purchase_time` | `dict[str, int]` | `field(...)` |
| `first_purchase_time` | `dict[str, int]` | `field(...)` |
| `purchase_tpscroll` | `int` | `0` |
| `purchase_ward_observer` | `int` | `0` |
| `purchase_ward_sentry` | `int` | `0` |
| `observer_uses` | `int` | `0` |
| `sentry_uses` | `int` | `0` |
| `observers_placed` | `int` | `0` |
| `game_times_min` | `list[int]` | `field(...)` |
| `aghanims_scepter` | `int \| None` | `None` |
| `aghanims_shard` | `int \| None` | `None` |
| `moonshard` | `int \| None` | `None` |
| `total_earned_xp_t` | `list[int]` | `field(...)` |
| `gold` | `int` | `0` |
| `gold_ledger` | `GoldLedger \| None` | `None` |
| `multi_kills` | `dict[str, int]` | `field(...)` |
| `kill_streaks` | `dict[str, int]` | `field(...)` |
| `killed_by` | `dict[str, int]` | `field(...)` |
| `hp_t` | `list[int]` | `field(...)` |
| `max_hp_t` | `list[int]` | `field(...)` |
| `mana_t` | `list[float]` | `field(...)` |
| `max_mana_t` | `list[float]` | `field(...)` |
| `assists_log` | `list[AssistLogEntry]` | `field(...)` |
| `tower_damage_t_min` | `list[int]` | `field(...)` |
| `camps_stacked_t_min` | `list[int]` | `field(...)` |

### `ParsedMatch`

```python
class ParsedMatch
```

Top-level parsed output for a single Dota 2 replay.

Source: [src/gem/results/models.py:1100](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L1100)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `match_id` | `int` | `0` |
| `game_mode` | `int` | `0` |
| `leagueid` | `int` | `0` |
| `radiant_win` | `bool \| None` | `None` |
| `radiant_team_id` | `int` | `0` |
| `radiant_team_name` | `str` | `''` |
| `radiant_team_tag` | `str` | `''` |
| `dire_team_id` | `int` | `0` |
| `dire_team_name` | `str` | `''` |
| `dire_team_tag` | `str` | `''` |
| `game_start_tick` | `int \| None` | `None` |
| `game_end_tick` | `int` | `0` |
| `duration` | `int` | `0` |
| `radiant_score` | `int` | `0` |
| `dire_score` | `int` | `0` |
| `first_blood_time` | `int` | `0` |
| `pre_game_duration` | `int` | `0` |
| `players` | `list[ParsedPlayer]` | `field(...)` |
| `towers` | `list[TowerKill]` | `field(...)` |
| `barracks` | `list[BarracksKill]` | `field(...)` |
| `roshans` | `list[RoshanKill]` | `field(...)` |
| `aegis_events` | `list[AegisEvent]` | `field(...)` |
| `tormentors` | `list[TormentorKill]` | `field(...)` |
| `shrines` | `list[ShrineKill]` | `field(...)` |
| `courier_deaths` | `list[CourierDeath]` | `field(...)` |
| `objectives` | `list[dict[str, Any]]` | `field(...)` |
| `tower_status_radiant` | `int` | `0` |
| `tower_status_dire` | `int` | `0` |
| `barracks_status_radiant` | `int` | `0` |
| `barracks_status_dire` | `int` | `0` |
| `wards` | `list[WardEvent]` | `field(...)` |
| `radiant_gold_adv` | `list[int]` | `field(...)` |
| `radiant_xp_adv` | `list[int]` | `field(...)` |
| `combat_log` | `list[CombatLogEntry]` | `field(...)` |
| `chat` | `list[ChatEntry]` | `field(...)` |
| `courier_snapshots` | `list[CourierSnapshot]` | `field(...)` |
| `neutral_item_finds` | `list[NeutralItemFoundEvent]` | `field(...)` |
| `smoke_events` | `list[SmokeEvent]` | `field(...)` |
| `draft` | `list[DraftEvent]` | `field(...)` |
| `fights` | `list[Fight]` | `field(...)` |
| `opendota_teamfights` | `list[OpenDotaTeamfight]` | `field(...)` |
| `vision_modifiers` | `list[VisionModifierEvent]` | `field(...)` |
| `banner_plants` | `list[BannerPlant]` | `field(...)` |
| `game_times_min` | `list[int]` | `field(...)` |
| `hero_visibility_events` | `list[HeroVisibilityEvent]` | `field(...)` |
| `vision_modifier_pairing_issues` | `list[VisionModifierPairingIssue]` | `field(...)` |
| `entity_visibility_events` | `list[EntityVisibilityEvent]` | `field(...)` |
| `post_game_tick` | `int \| None` | `None` |
| `game_clock` | `GameClock \| None` | `None` |
| `parse_error` | `str \| None` | `None` |
| `truncated_at_tick` | `int \| None` | `None` |
| `runes` | `list[Rune]` | `field(...)` |
| `neutral_creeps` | `list[NeutralCreep]` | `field(...)` |
| `camp_stacks` | `list[CampStack]` | `field(...)` |

#### Properties

##### `state_layers`

Signature: `def ParsedMatch.state_layers(self) -> frozenset[str]`

World-state layers indexed for :meth:`at`, or an empty set when disabled.

Source: [src/gem/results/models.py:1296](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L1296)

##### `duration_seconds`

Signature: `def ParsedMatch.duration_seconds(self) -> float`

Game duration in seconds, derived from ``game_start_tick`` and ``game_end_tick``.

Source: [src/gem/results/models.py:1444](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L1444)

##### `duration_minutes`

Signature: `def ParsedMatch.duration_minutes(self) -> float`

Game duration in minutes, derived from ``game_start_tick`` and ``game_end_tick``.

Source: [src/gem/results/models.py:1450](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L1450)

#### Methods

##### `at`

Signature: `def ParsedMatch.at(self, timestamp: str | int | float | None = None, *, tick: int | None = None, perspective: Literal['spectator', 'radiant', 'dire'] = 'spectator', include_entities: bool = False, include_combat: bool = False, include_vitals: bool = False) -> GameState | TeamGameState`

Reconstruct causal world state at a timestamp, game time, or replay tick.

Source: [src/gem/results/models.py:1339](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/models.py#L1339)

## `gem.results.state.StateConfig`

### `StateConfig`

```python
class StateConfig
```

Configuration for opt-in point-in-time world-state reconstruction.

Source: [src/gem/results/state.py:31](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L31)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `layers` | `frozenset[str]` | `DEFAULT_STATE_LAYERS` |
| `movement_hz` | `int \| None` | `None` |
| `estimate_tracking` | `bool` | `False` |
| `capture_vitals` | `bool` | `False` |

#### Methods

##### `default`

Signature: `def StateConfig.default(cls) -> StateConfig`

Return the six default layers without creeps, projectiles or movement sampling.

Source: [src/gem/results/state.py:82](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L82)

##### `from_layers`

Signature: `def StateConfig.from_layers(cls, *layers: str, movement_hz: int | None = None, estimate_tracking: bool = False, capture_vitals: bool = False) -> StateConfig`

Build a :class:`StateConfig` from explicit layer names.

Source: [src/gem/results/state.py:87](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L87)

## `gem.results.state.GameState`

### `GameState`

```python
class GameState
```

Immutable point-in-time match snapshot returned by :meth:`gem.ParsedMatch.at`.

Source: [src/gem/results/state.py:733](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L733)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `game_time_s` | `float \| None` | `-` |
| `game_time_str` | `str` | `-` |
| `layers` | `frozenset[str]` | `-` |
| `heroes` | `tuple[HeroState, ...]` | `-` |
| `wards` | `tuple[WardState, ...]` | `-` |
| `runes` | `tuple[RuneState, ...]` | `-` |
| `couriers` | `tuple[CourierState, ...]` | `-` |
| `buildings` | `tuple[BuildingState, ...]` | `()` |
| `glyphs` | `tuple[GlyphState, ...]` | `()` |
| `units` | `tuple[UnitState, ...]` | `()` |
| `creeps` | `tuple[CreepState, ...]` | `()` |
| `projectiles` | `ProjectileState \| None` | `None` |

#### Methods

##### `glyph`

Signature: `def GameState.glyph(self, team: int) -> GlyphState | None`

Look up the latest glyph evidence for a team.

Source: [src/gem/results/state.py:774](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L774)

##### `building`

Signature: `def GameState.building(self, name: str) -> BuildingState | None`

Look up a building by its exact map entity name.

Source: [src/gem/results/state.py:785](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L785)

##### `hero`

Signature: `def GameState.hero(self, hero: str) -> HeroState | None`

Look up a hero snapshot by display name, NPC name, or bare suffix.

Source: [src/gem/results/state.py:797](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L797)

##### `player`

Signature: `def GameState.player(self, player_id: int) -> HeroState | None`

Look up a hero snapshot by player slot (``0``-``9``).

Source: [src/gem/results/state.py:814](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L814)

## `gem.results.perspective.TeamGameState`

### `TeamGameState`

```python
class TeamGameState
```

What one team could observe at a replay tick.

Source: [src/gem/results/perspective.py:128](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L128)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `perspective` | `Literal['radiant', 'dire']` | `-` |
| `heroes` | `tuple[TeamHeroState, ...]` | `-` |
| `visible_entities` | `tuple[TeamEntityState, ...] \| None` | `None` |
| `combat_events` | `tuple[TeamCombatEvent, ...] \| None` | `None` |
| `known_enemy_items` | `tuple[EnemyItemKnowledge, ...] \| None` | `None` |

#### Properties

##### `observing_team`

Signature: `def TeamGameState.observing_team(self) -> int`

Return the replay team number, 2 for Radiant or 3 for Dire.

Source: [src/gem/results/perspective.py:153](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L153)

##### `allies`

Signature: `def TeamGameState.allies(self) -> tuple[TeamHeroState, ...]`

Return the five allied slots under the same visibility rules.

Source: [src/gem/results/perspective.py:164](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L164)

##### `enemies`

Signature: `def TeamGameState.enemies(self) -> tuple[TeamHeroState, ...]`

Return the five opposing slots regardless of visibility.

Source: [src/gem/results/perspective.py:169](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L169)

##### `visible_enemies`

Signature: `def TeamGameState.visible_enemies(self) -> tuple[TeamHeroState, ...]`

Return visible enemies, including those without position samples.

Source: [src/gem/results/perspective.py:174](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L174)

##### `last_seen_enemies`

Signature: `def TeamGameState.last_seen_enemies(self) -> tuple[TeamHeroState, ...]`

Return hidden enemies with a remembered position.

Source: [src/gem/results/perspective.py:179](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L179)

#### Methods

##### `player`

Signature: `def TeamGameState.player(self, player_id: int) -> TeamHeroState | None`

Look up an integer player slot from 0 through 9, or None for an invalid slot.

Source: [src/gem/results/perspective.py:157](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L157)

## `gem.results.perspective.TeamHeroState`

### `TeamHeroState`

```python
class TeamHeroState
```

One fixed player slot as observed by a single team.

Source: [src/gem/results/perspective.py:106](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L106)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `player_id` | `int` | `-` |
| `visibility` | `VisibilityState` | `-` |
| `current` | `HeroSighting \| None` | `-` |
| `last_seen` | `HeroSighting \| None` | `-` |
| `vitals` | `HeroVitals \| None` | `None` |

## `gem.results.perspective.HeroVitals`

### `HeroVitals`

```python
class HeroVitals
```

Latest explicit writes within this enemy's current visible interval.

Source: [src/gem/results/perspective.py:37](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L37)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `hp` | `int \| None` | `-` |
| `max_hp` | `int \| None` | `-` |
| `mana` | `float \| None` | `-` |
| `max_mana` | `float \| None` | `-` |
| `hp_tick` | `int \| None` | `-` |
| `max_hp_tick` | `int \| None` | `-` |
| `mana_tick` | `int \| None` | `-` |
| `max_mana_tick` | `int \| None` | `-` |
| `hp_age_seconds` | `float \| None` | `-` |
| `max_hp_age_seconds` | `float \| None` | `-` |
| `mana_age_seconds` | `float \| None` | `-` |
| `max_mana_age_seconds` | `float \| None` | `-` |

#### Properties

##### `hp_pct`

Signature: `def HeroVitals.hp_pct(self) -> float | None`

Observed HP percentage (0–100) for a consistent pair with positive capacity.

Source: [src/gem/results/perspective.py:72](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L72)

##### `mana_pct`

Signature: `def HeroVitals.mana_pct(self) -> float | None`

Observed mana percentage (0–100) for a consistent pair with positive capacity.

Source: [src/gem/results/perspective.py:77](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/perspective.py#L77)

## `gem.results.team_combat.TeamCombatEvent`

### `TeamCombatEvent`

```python
class TeamCombatEvent
```

Anonymous count of one visible combat category at a replay tick.

Source: [src/gem/results/team_combat.py:33](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/team_combat.py#L33)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `kind` | `str` | `-` |
| `count` | `int` | `-` |

## `gem.results.team_combat.EnemyItemKnowledge`

### `EnemyItemKnowledge`

```python
class EnemyItemKnowledge
```

Visible item uses matching one visible enemy hero name through the query.

Source: [src/gem/results/team_combat.py:48](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/team_combat.py#L48)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `matched_player_id` | `int` | `-` |
| `item_name` | `str` | `-` |
| `first_observed_tick` | `int` | `-` |
| `last_observed_tick` | `int` | `-` |
| `observed_uses` | `int` | `-` |

## `gem.results.team_entities.TeamEntityState`

### `TeamEntityState`

```python
class TeamEntityState
```

One currently visible non-hero NPC, anonymous even across reveals.

Source: [src/gem/results/team_entities.py:48](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/team_entities.py#L48)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `kind` | `str` | `-` |
| `team` | `int \| None` | `-` |
| `visible_since_tick` | `int` | `-` |

## `gem.results.state.UnitState`

### `UnitState`

```python
class UnitState
```

One supported unit observed alive at the query tick.

Source: [src/gem/results/state.py:580](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L580)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `handle` | `int` | `-` |
| `class_name` | `str` | `-` |
| `kind` | `Literal['summon', 'illusion', 'clone', 'projection', 'tempest_double', 'split', 'converted']` | `-` |
| `unit_name` | `str \| None` | `-` |
| `first_seen_tick` | `int` | `-` |
| `life_start_tick` | `int` | `-` |
| `summoned_flag` | `bool \| None` | `-` |
| `clone_flag` | `bool \| None` | `-` |
| `illusion_flag` | `bool \| None` | `-` |
| `team` | `int` | `-` |
| `owner_handle` | `int \| None` | `-` |
| `owner_player_id` | `int \| None` | `-` |
| `owner_npc_handle` | `int \| None` | `-` |
| `player_owner_id` | `int \| None` | `-` |
| `player_id` | `int \| None` | `-` |
| `control_mask` | `int \| None` | `-` |
| `dominated` | `bool` | `-` |
| `infested` | `bool` | `-` |
| `replicated_hero_handle` | `int \| None` | `-` |
| `illusion_label` | `str \| None` | `-` |
| `illusion_caster_handle` | `int \| None` | `-` |
| `hp` | `int \| None` | `-` |
| `max_hp` | `int \| None` | `-` |
| `status_tick` | `int` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `position_tick` | `int \| None` | `-` |

## `gem.results.state.CreepState`

### `CreepState`

```python
class CreepState
```

One living lane or siege creep observed at the query tick.

Source: [src/gem/results/state.py:528](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L528)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `handle` | `int` | `-` |
| `class_name` | `str` | `-` |
| `first_seen_tick` | `int` | `-` |
| `life_start_tick` | `int` | `-` |
| `kind` | `Literal['melee', 'ranged', 'flagbearer', 'siege'] \| None` | `-` |
| `unit_name` | `str \| None` | `-` |
| `upgrade_tier` | `Literal['base', 'upgraded', 'mega'] \| None` | `-` |
| `spawn_team` | `int` | `-` |
| `team` | `int` | `-` |
| `hp` | `int \| None` | `-` |
| `max_hp` | `int \| None` | `-` |
| `status_tick` | `int` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `position_tick` | `int \| None` | `-` |
| `parent_handle` | `int \| None` | `-` |
| `owner_handle` | `int \| None` | `-` |
| `owner_player_id` | `int \| None` | `-` |
| `control_mask` | `int \| None` | `-` |
| `dominated` | `bool` | `-` |
| `infested` | `bool` | `-` |

## `gem.results.projectiles.ProjectileState`

### `ProjectileState`

```python
class ProjectileState
```

Projectile evidence and opt-in estimates at one replay tick.

Source: [src/gem/results/projectiles.py:126](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L126)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `events` | `tuple[ProjectileEvent, ...]` | `-` |
| `linear` | `tuple[LinearFlight, ...]` | `-` |
| `estimated_tracking` | `tuple[TrackingEstimate, ...] \| None` | `-` |

#### Properties

##### `launches`

Signature: `def ProjectileState.launches(self) -> tuple[TrackingLaunch, ...]`

Return only tracking launches observed on this exact tick.

Source: [src/gem/results/projectiles.py:141](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L141)

## `gem.results.projectiles.LinearLaunch`

### `LinearLaunch`

```python
class LinearLaunch
```

Observed linear creation (471). The associated entity need not be the caster.

Source: [src/gem/results/projectiles.py:13](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L13)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `event_id` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `handle` | `int` | `-` |
| `entity_index` | `int \| None` | `-` |
| `entity_handle` | `int \| None` | `-` |
| `origin` | `tuple[float, float] \| None` | `-` |
| `origin_z` | `float \| None` | `-` |
| `velocity` | `tuple[float, float] \| None` | `-` |
| `acceleration` | `tuple[float, float] \| None` | `-` |
| `max_speed` | `float \| None` | `-` |
| `distance` | `float \| None` | `-` |
| `particle_index` | `int \| None` | `-` |

## `gem.results.projectiles.LinearFlight`

### `LinearFlight`

```python
class LinearFlight
```

Open linear interval with pause-aware, constant-velocity world XY if supported.

Source: [src/gem/results/projectiles.py:97](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L97)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `launch` | `LinearLaunch` | `-` |
| `estimated_position` | `tuple[float, float] \| None` | `-` |

## `gem.results.projectiles.TrackingLaunch`

### `TrackingLaunch`

```python
class TrackingLaunch
```

Observed tracking launch (518 or 519), independent of estimated flight.

Source: [src/gem/results/projectiles.py:35](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L35)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `event_id` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `handle` | `int` | `-` |
| `from_location` | `bool` | `-` |
| `launch_tick` | `int \| None` | `-` |
| `source_handle` | `int \| None` | `-` |
| `source_attachment` | `int \| None` | `-` |
| `target_handle` | `int \| None` | `-` |
| `target_projectile_handle` | `int \| None` | `-` |
| `ability_handle` | `int \| None` | `-` |
| `ability_class` | `str \| None` | `-` |
| `source_position` | `tuple[float, float] \| None` | `-` |
| `target_position` | `tuple[float, float] \| None` | `-` |
| `speed` | `int \| None` | `-` |
| `is_attack` | `bool \| None` | `-` |
| `dodgeable` | `bool \| None` | `-` |
| `particle_system_handle` | `int \| None` | `-` |
| `expire_time` | `float \| None` | `-` |
| `max_impact_time` | `float \| None` | `-` |

## `gem.results.projectiles.TrackingEstimate`

### `TrackingEstimate`

```python
class TrackingEstimate
```

Straight-line estimate toward a fixed launch-time destination in world XY.

Source: [src/gem/results/projectiles.py:105](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L105)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `launch` | `TrackingLaunch` | `-` |
| `origin` | `tuple[float, float]` | `-` |
| `destination` | `tuple[float, float]` | `-` |
| `position` | `tuple[float, float]` | `-` |
| `source_before_delta` | `bool` | `-` |

## `gem.results.projectiles.ProjectileDestroy`

### `ProjectileDestroy`

```python
class ProjectileDestroy
```

Explicit linear (472) or tracking (571) destruction, with no outcome implied.

Source: [src/gem/results/projectiles.py:66](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L66)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `event_id` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `handle` | `int` | `-` |
| `tracking` | `bool` | `-` |

## `gem.results.projectiles.ProjectileDodge`

### `ProjectileDodge`

```python
class ProjectileDodge
```

Target-slot dodge signal (473). It identifies no individual projectile.

Source: [src/gem/results/projectiles.py:76](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L76)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `event_id` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `entity_index` | `int` | `-` |
| `attacks_only` | `bool \| None` | `-` |

## `gem.results.projectiles.ProjectileControlPoint`

### `ProjectileControlPoint`

```python
class ProjectileControlPoint
```

Linear particle control update (622) with a raw, effect-specific vector.

Source: [src/gem/results/projectiles.py:86](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/projectiles.py#L86)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `event_id` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `handle` | `int` | `-` |
| `control_point` | `int \| None` | `-` |
| `vector` | `tuple[float, float, float] \| None` | `-` |

## `gem.results.state.BuildingState`

### `BuildingState`

```python
class BuildingState
```

One observed map building, including its terminal state after destruction.

Source: [src/gem/results/state.py:645](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L645)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `handle` | `int` | `-` |
| `name` | `str \| None` | `-` |
| `kind` | `Literal['tower', 'barracks', 'ancient', 'fountain', 'outpost']` | `-` |
| `lane` | `Literal['top', 'mid', 'bot'] \| None` | `-` |
| `tier` | `int \| None` | `-` |
| `tier4_side` | `Literal['top', 'bot'] \| None` | `-` |
| `barracks_type` | `Literal['melee', 'ranged'] \| None` | `-` |
| `team` | `int \| None` | `-` |
| `health` | `int \| None` | `-` |
| `max_health` | `int \| None` | `-` |
| `life_state` | `int \| None` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `first_observed_tick` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `age_ticks` | `int` | `-` |
| `destroyed` | `bool \| None` | `-` |
| `destroyed_tick` | `int \| None` | `-` |
| `glyph_active` | `bool \| None` | `None` |
| `glyph_applied_tick` | `int \| None` | `None` |
| `backdoor_ability` | `str \| None` | `None` |
| `backdoor_active` | `bool \| None` | `None` |
| `backdoor_applied_tick` | `int \| None` | `None` |
| `protection_observed_tick` | `int \| None` | `None` |

## `gem.results.state.GlyphState`

### `GlyphState`

```python
class GlyphState
```

Team glyph observations from chat events and GameRules.

Source: [src/gem/results/state.py:707](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L707)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `team` | `int` | `-` |
| `last_use_tick` | `int \| None` | `-` |
| `charges` | `int \| None` | `-` |
| `cooldown_end_s` | `float \| None` | `-` |
| `active_end_s` | `float \| None` | `-` |
| `observed_tick` | `int` | `-` |

## `gem.results.state.HeroState`

### `HeroState`

```python
class HeroState
```

Causal snapshot of one canonical player hero at a queried tick.

Source: [src/gem/results/state.py:342](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L342)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `player_id` | `int` | `-` |
| `hero_name` | `str` | `-` |
| `team` | `int` | `-` |
| `level` | `int` | `-` |
| `xp` | `int` | `-` |
| `gold` | `int` | `-` |
| `net_worth` | `int` | `-` |
| `total_earned_gold` | `int` | `-` |
| `total_earned_xp` | `int` | `-` |
| `last_hits` | `int` | `-` |
| `denies` | `int` | `-` |
| `hp` | `int` | `-` |
| `max_hp` | `int` | `-` |
| `mana` | `float` | `-` |
| `max_mana` | `float` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `life_state` | `int` | `-` |
| `alive` | `bool` | `-` |
| `radiant_visibility` | `VisibilityState` | `-` |
| `dire_visibility` | `VisibilityState` | `-` |
| `ability_levels` | `dict[str, int]` | `-` |
| `sample_tick` | `int` | `-` |
| `sample_age_ticks` | `int` | `-` |
| `inventory` | `HeroInventory \| None` | `None` |
| `cooldowns` | `tuple[Cooldown, ...]` | `()` |
| `facing` | `HeroFacing \| None` | `None` |
| `respawn` | `HeroTimer \| None` | `None` |
| `buyback_cooldown` | `HeroTimer \| None` | `None` |
| `active_modifiers` | `tuple[ActiveModifier, ...] \| None` | `None` |
| `teleport` | `Teleport \| None` | `None` |
| `movement` | `Movement \| None` | `None` |

## `gem.results.state.ActiveModifier`

### `ActiveModifier`

```python
class ActiveModifier
```

One instance reported on a canonical hero by the ActiveModifiers table.

Source: [src/gem/results/state.py:260](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L260)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `name` | `str \| None` | `-` |
| `parent_handle` | `int` | `-` |
| `index` | `int` | `-` |
| `serial_num` | `int` | `-` |
| `first_observed_tick` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `stack_count` | `int \| None` | `-` |
| `caster_handle` | `int \| None` | `-` |
| `caster_player_id` | `int \| None` | `-` |
| `ability_handle` | `int \| None` | `-` |
| `ability_name` | `str \| None` | `-` |
| `ability_level` | `int \| None` | `-` |
| `creation_time_s` | `float \| None` | `-` |
| `duration_s` | `float \| None` | `-` |
| `aura_owner_handle` | `int \| None` | `-` |
| `aura_within_range` | `bool \| None` | `-` |

## `gem.results.state.Teleport`

### `Teleport`

```python
class Teleport
```

One observed ``modifier_teleporting`` on a canonical hero.

Source: [src/gem/results/state.py:301](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L301)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `parent_handle` | `int` | `-` |
| `index` | `int` | `-` |
| `serial_num` | `int` | `-` |
| `first_observed_tick` | `int` | `-` |
| `observed_tick` | `int` | `-` |
| `ability_handle` | `int \| None` | `-` |
| `ability_name` | `str \| None` | `-` |
| `creation_time_s` | `float \| None` | `-` |
| `channel_time_s` | `float \| None` | `-` |
| `reported_start` | `tuple[float, float] \| None` | `-` |
| `planned_destination` | `tuple[float, float] \| None` | `-` |
| `target_handle` | `int \| None` | `-` |
| `elapsed_s` | `float \| None` | `-` |
| `remaining_s` | `float \| None` | `-` |

## `gem.results.state.HeroFacing`

### `HeroFacing`

```python
class HeroFacing
```

Last packet observation of hero yaw.

Source: [src/gem/results/state.py:224](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L224)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `yaw_degrees` | `float` | `-` |
| `observed_tick` | `int` | `-` |
| `age_ticks` | `int` | `-` |

## `gem.results.state.Movement`

### `Movement`

```python
class Movement
```

Latest selected packet-end XY for one active, living entity.

Source: [src/gem/results/state.py:201](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L201)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `handle` | `int` | `-` |
| `position` | `tuple[float, float]` | `-` |
| `sample_tick` | `int` | `-` |
| `sample_age_ticks` | `int` | `-` |
| `position_tick` | `int` | `-` |

## `gem.results.state.HeroTimer`

### `HeroTimer`

```python
class HeroTimer
```

Observed hero timer and its derived countdown at the query tick.

Source: [src/gem/results/state.py:239](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L239)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `deadline_s` | `float` | `-` |
| `remaining_s` | `float \| None` | `-` |
| `observed_tick` | `int` | `-` |
| `age_ticks` | `int` | `-` |

## `gem.results.state.Cooldown`

### `Cooldown`

```python
class Cooldown
```

Last packet observation of a learned ability or occupied item slot.

Source: [src/gem/results/state.py:173](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L173)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `kind` | `Literal['ability', 'item']` | `-` |
| `slot` | `int` | `-` |
| `handle` | `int` | `-` |
| `name` | `str \| None` | `-` |
| `remaining_s` | `float \| None` | `-` |
| `length_s` | `float \| None` | `-` |
| `observed_tick` | `int` | `-` |
| `age_ticks` | `int` | `-` |

## `gem.results.state.HeroInventory`

### `HeroInventory`

```python
class HeroInventory
```

Last observed inventory change at or before the query tick.

Source: [src/gem/results/state.py:152](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L152)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `observed_tick` | `int` | `-` |
| `age_ticks` | `int` | `-` |
| `items` | `tuple[InventoryItem, ...]` | `-` |
| `unknown_slots` | `tuple[int, ...]` | `-` |

## `gem.results.state.InventoryItem`

### `InventoryItem`

```python
class InventoryItem
```

An occupied hero slot at a replay packet boundary.

Source: [src/gem/results/state.py:117](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L117)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `slot` | `int` | `-` |
| `handle` | `int` | `-` |
| `name` | `str \| None` | `-` |
| `charges` | `int \| None` | `-` |
| `secondary_charges` | `int \| None` | `-` |

#### Properties

##### `location`

Signature: `def InventoryItem.location(self) -> Literal['main', 'backpack', 'stash', 'tp', 'neutral']`

Return the inventory area for this slot.

Source: [src/gem/results/state.py:136](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L136)

## `gem.results.state.WardState`

### `WardState`

```python
class WardState
```

Causal snapshot of one active ward at a queried tick.

Source: [src/gem/results/state.py:418](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L418)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `placed_tick` | `int` | `-` |
| `ward_type` | `str` | `-` |
| `team` | `int` | `-` |
| `player_id` | `int` | `-` |
| `placer` | `str` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `age_ticks` | `int` | `-` |

## `gem.results.state.RuneState`

### `RuneState`

```python
class RuneState
```

Snapshot of one active map rune at a queried tick (half-open lifetime).

Source: [src/gem/results/state.py:441](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L441)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `spawn_tick` | `int` | `-` |
| `rune_type` | `int` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `age_ticks` | `int` | `-` |

## `gem.results.state.CourierState`

### `CourierState`

```python
class CourierState
```

One courier entity as of the query tick.

Source: [src/gem/results/state.py:487](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L487)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `team` | `int` | `-` |
| `state` | `int` | `-` |
| `flying` | `bool` | `-` |
| `position` | `tuple[float, float] \| None` | `-` |
| `sample_tick` | `int` | `-` |
| `sample_age_ticks` | `int` | `-` |
| `handle` | `int \| None` | `None` |
| `owner_player_id` | `int \| None` | `None` |
| `hp` | `int \| None` | `None` |
| `max_hp` | `int \| None` | `None` |
| `life_state` | `int \| None` | `None` |
| `status_tick` | `int \| None` | `None` |
| `status_age_ticks` | `int \| None` | `None` |
| `inventory` | `CourierInventory \| None` | `None` |
| `movement` | `Movement \| None` | `None` |

#### Properties

##### `alive`

Signature: `def CourierState.alive(self) -> bool | None`

Derive aliveness from life state alone, preserving unknown readings.

Source: [src/gem/results/state.py:522](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L522)

## `gem.results.state.CourierInventory`

### `CourierInventory`

```python
class CourierInventory
```

Packet-end contents of raw courier slots 0–24 on patches 7.41 and 7.42.

Source: [src/gem/results/state.py:470](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L470)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `observed_tick` | `int` | `-` |
| `age_ticks` | `int` | `-` |
| `items` | `tuple[CourierItem, ...]` | `-` |
| `unknown_slots` | `tuple[int, ...]` | `-` |

## `gem.results.state.CourierItem`

### `CourierItem`

```python
class CourierItem
```

One occupied raw courier slot, without hero inventory area labels.

Source: [src/gem/results/state.py:451](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/state.py#L451)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `slot` | `int` | `-` |
| `handle` | `int` | `-` |
| `name` | `str \| None` | `-` |
| `charges` | `int \| None` | `-` |
| `secondary_charges` | `int \| None` | `-` |

## Module `gem.state.game_clock`

Pause-aware conversion between replay ticks and the in-game clock.

Source: [src/gem/state/game_clock.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L1)

### Top-level functions

### `parse_timestamp`

```python
def parse_timestamp(timestamp: str) -> float
```

Parse a signed ``MM:SS`` (or ``MM:SS.frac``) in-game clock string into seconds.

Source: [src/gem/state/game_clock.py:43](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L43)

### `game_clock_for`

```python
def game_clock_for(match: object) -> GameClock
```

Return a match's game clock, or a tick-only fallback for older matches.

Source: [src/gem/state/game_clock.py:241](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L241)

### Top-level classes

### `GamePause`

```python
class GamePause
```

One interval during which the in-game clock was stopped.

Source: [src/gem/state/game_clock.py:80](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L80)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `start_tick` | `int` | `-` |
| `end_tick` | `int \| None` | `-` |

#### Properties

##### `duration_ticks`

Signature: `def GamePause.duration_ticks(self) -> int | None`

Paused length in ticks, or ``None`` for a pause that never ended.

Source: [src/gem/state/game_clock.py:93](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L93)

### `GameClock`

```python
class GameClock
```

Maps replay ticks to pause-aware in-game time and back.

Source: [src/gem/state/game_clock.py:101](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L101)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `game_start_tick` | `int \| None` | `None` |
| `pauses` | `list[GamePause]` | `field(...)` |
| `game_start_time_s` | `float \| None` | `None` |
| `net_tick_offset` | `int` | `0` |

#### Methods

##### `paused_ticks_before`

Signature: `def GameClock.paused_ticks_before(self, tick: int) -> int`

Return how many ticks of pause elapsed before ``tick``.

Source: [src/gem/state/game_clock.py:124](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L124)

##### `game_time_at`

Signature: `def GameClock.game_time_at(self, tick: int) -> float | None`

Return the exact in-game clock reading at a replay tick.

Source: [src/gem/state/game_clock.py:149](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L149)

##### `game_seconds_at`

Signature: `def GameClock.game_seconds_at(self, tick: int) -> int | None`

Return whole in-game seconds at a replay tick, as OpenDota reports them.

Source: [src/gem/state/game_clock.py:164](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L164)

##### `tick_at`

Signature: `def GameClock.tick_at(self, game_time_s: float) -> int | None`

Return the first replay tick at which the in-game clock reads a time.

Source: [src/gem/state/game_clock.py:186](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L186)

##### `tick_at_timestamp`

Signature: `def GameClock.tick_at_timestamp(self, timestamp: str) -> int | None`

Return the first replay tick at which the in-game clock reads ``timestamp``.

Source: [src/gem/state/game_clock.py:209](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L209)

##### `format_tick`

Signature: `def GameClock.format_tick(self, tick: int) -> str`

Format a replay tick as the in-game clock (``MM:SS``, ``-MM:SS`` pre-horn).

Source: [src/gem/state/game_clock.py:224](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L224)

### `GameClockTracker`

```python
class GameClockTracker
```

Builds the in-game clock while a replay is parsed.

Source: [src/gem/state/game_clock.py:294](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L294)

#### Properties

##### `combat_log_start_s`

Signature: `def GameClockTracker.combat_log_start_s(self) -> int | None`

Rounded combat-log ``GAME_IN_PROGRESS`` anchor timestamp, if observed.

Source: [src/gem/state/game_clock.py:521](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L521)

#### Methods

##### `on_net_tick`

Signature: `def GameClockTracker.on_net_tick(self, net_tick: int) -> None`

Record a ``CNETMsg_Tick``.

Source: [src/gem/state/game_clock.py:345](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L345)

##### `net_tick_offset`

Signature: `def GameClockTracker.net_tick_offset(self, tick: int) -> int`

Return ``net_tick - tick``, or 0 before any network tick.

Source: [src/gem/state/game_clock.py:350](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L350)

##### `update`

Signature: `def GameClockTracker.update(self, entity: Entity, tick: int) -> None`

Refresh the clock from the ``CDOTAGamerulesProxy`` entity.

Source: [src/gem/state/game_clock.py:354](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L354)

##### `snapshot_tick_start`

Signature: `def GameClockTracker.snapshot_tick_start(self, entity: Entity | None) -> None`

Record OpenDota's running clock at the start of an outer replay tick.

Source: [src/gem/state/game_clock.py:385](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L385)

##### `observe_game_start`

Signature: `def GameClockTracker.observe_game_start(self, entity: Entity, tick: int) -> bool`

Refresh the clock, and report whether the game has just started.

Source: [src/gem/state/game_clock.py:409](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L409)

##### `track_pause`

Signature: `def GameClockTracker.track_pause(self, paused: bool, pause_start_net_tick: int | None, total_paused_ticks: int | None, tick: int) -> None`

Record pause intervals from ``m_bGamePaused`` transitions.

Source: [src/gem/state/game_clock.py:434](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L434)

##### `combat_log_time`

Signature: `def GameClockTracker.combat_log_time(self, timestamp: float | None, game_state: int | None) -> int | None`

Return OpenDota-style game-relative time for a combat-log entry.

Source: [src/gem/state/game_clock.py:490](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L490)

##### `finish`

Signature: `def GameClockTracker.finish(self) -> None`

Close a pause still open when the replay ends.

Source: [src/gem/state/game_clock.py:525](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/state/game_clock.py#L525)

## Module `gem.results.serialization`

JSON serialization for :class:`ParsedMatch` and nested result dataclasses.

Source: [src/gem/results/serialization.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/serialization.py#L1)

### Top-level functions

### `to_dict`

```python
def to_dict(value: Any) -> Any
```

Convert a supported dataclass or nested value to JSON-compatible data.

Source: [src/gem/results/serialization.py:197](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/serialization.py#L197)

### `to_json`

```python
def to_json(match: ParsedMatch, *, analysis: MatchAnalysis | None = None, include_combat_log: bool = True, include_entity_visibility: bool = True, indent: int | None = None, sort_keys: bool = False) -> str
```

Serialize a :class:`ParsedMatch` to a JSON string.

Source: [src/gem/results/serialization.py:216](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/serialization.py#L216)
