# What Was on the Courier When It Died?

At 00:50, Silencer killed the courier carrying Centaur’s only Tangos.
Centaur stayed in top lane. How low did his HP get before the Tangos
arrived, and when did his lane start falling behind?

## Couriers in the laning stage

::: figure couriers
**Figure 1.** Choose a hero, then select a moment or drag across the chart.
HP and mana follow the courier’s owner. A moment keeps the original cargo
in view. Select a slot to trace that item. Primary and secondary are charge
counts. A dash means the count is unknown.
:::

### Centaur under pressure

In match 9097870389, Centaur had 316 of 960 HP at 02:11. The same stack of
three Tangos reached him at 02:22. He used the first at 02:44. The 92 seconds
between the snipe and delivery include travel time. We don’t know when the
courier would have arrived if it had survived.

At 03:22 Centaur killed Silencer and died to Lycan. Switch to **Denies** and
select **Lane at 6 min**. Lycan alone had 25 denies to Centaur’s 3. The top
pairs had 26 and 4 respectively. The gap widened well after the Tangos
arrived, so the snipe alone can’t explain how the lane went.

### Earthshaker and Wyvern

- **Earthshaker** lost his courier to Sand King at 03:14 in match 9101299342.
  Select **12 mana** to inspect his resources before the Magic Stick arrived.
  At 04:47 the Stick reached main slot 4 with zero charges. It gained its
  first charge at 04:54.
- **Wyvern** was in mid when Bounty Hunter killed her courier at 05:44 in
  match 8974053011. Select **See all five item journeys** to compare the
  Magic Stick with the Ward Dispenser. Both reached Wyvern at 07:00, but
  the wards went into her backpack first.

The [lanes recipe](./lanes) assigns heroes by where they spent the most
time in the first six minutes. The chart follows those players for ten
minutes, including rotations. Following individual items across transfers
requires both the `heroes` and `couriers` layers.

## Inspect the cargo

```bash
python examples/cookbook/courier_deaths.py 9097870389.dem
python examples/cookbook/courier_deaths.py 9101299342.dem
python examples/cookbook/courier_deaths.py 8974053011.dem
```

The script produces one row per occupied slot. In the first replay,
courier `3737030` carried Tango stack `15124210` at tick 28252.
In the third replay, Wyvern’s courier `8110598` last changed its cargo at
tick 33546 before dying at tick 33916. The Ward Dispenser held one charge
of each kind.

A death alone tells us nothing about gold lost. Querying the same handle at
tick 35716 shows the courier alive again with those five items still aboard.
That later check doesn't establish the exact respawn time.

## Match the death to the courier

The combat log names the killer but omits the courier handle. The script uses
the `couriers` layer to compare the preceding tick with the death tick. It
requires one death event and exactly one full handle that changed from alive
to dying or dead on that tick. A courier already dead on the preceding tick
cannot match. The owner comes directly from the [courier state](../reference/models.md#courier-health-and-deliveries).
For kills by summons, `killer` prefers the recorded damage source.

Each occupied slot gets a row. Deaths without observed items keep a row too.
Use `cargo` to distinguish the evidence.

| Value | Observation |
|---|---|
| `loaded` | Occupied slots and a complete slot reading |
| `partial` | Items observed alongside unknown slots |
| `empty` | All tracked slots observed empty |
| `unknown` | Missing inventory or unknown slots with no observed items |
| `unresolved` | No unique event and handle pairing |

An unresolved item name can still have an `item_handle`. Blank charges are
unknown. Count deaths by `match_id` and `death` to avoid counting a loaded
courier once per item. Across eight replays, 21 of 52 courier deaths had
cargo covering 35 occupied slots. The other 31 couriers were observed empty.

## The recipe

<<< @/examples/cookbook/courier_deaths.py{python}
