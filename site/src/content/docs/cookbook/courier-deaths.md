# What Was on the Courier When It Died?

At 05:44 in match 8974053011, Bounty Hunter killed the courier belonging to
player slot 9. Its inventory still held five items, including a ward dispenser
with one charge of each kind.

## Inspect the cargo

```bash
python examples/cookbook/courier_deaths.py 8974053011.dem
```

The second death occurred at tick 33916. Courier handle `8110598` last changed
its cargo at tick 33546.

| Slot | Item | Charges | Secondary charges |
|---:|---|---:|---:|
| 0 | Smoke of Deceit | 1 | 0 |
| 1 | Magic Stick | 0 | 0 |
| 2 | Clarity | 1 | 0 |
| 3 | Enchanted Mango | 1 | 0 |
| 4 | Ward Dispenser | 1 | 1 |

A death alone tells us nothing about gold lost. Querying the same handle at
tick 35716 shows the courier alive again with those five items still aboard.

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
