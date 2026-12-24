# Replay state coverage

**109,086 historical queries matched across 113 replays.**
The parser reproduced its in-memory answers from Parquet in all 565 runs.
A match can pass even when a value is missing from both sides. For
cross-patch analysis, **creep kind was more consistently available than
creep name**, and **team glyph charges appeared only in 7.42** in this sample.

## Which fields can I use?

Each cell counts files with **at least one non-null observation** of the
field, divided by files on that patch. A positive count does not imply
coverage for every tick, player or entity. A zero can also mean the
mechanic never occurred.

| Observation | 7.39 | 7.40 | 7.41 | 7.42 |
| --- | ---: | ---: | ---: | ---: |
| Hero inventory mask | 2/2 | 3/3 | 13/13 | 95/95 |
| Named hero modifier | 2/2 | 3/3 | 13/13 | 95/95 |
| Courier inventory mask | 2/2 | 3/3 | 13/13 | 95/95 |
| Ward coordinates (X) | 2/2 | 3/3 | 13/13 | 95/95 |
| Rune type | 2/2 | 3/3 | 13/13 | 95/95 |
| Building health | 2/2 | 3/3 | 13/13 | 95/95 |
| Building glyph status | 2/2 | 3/3 | 13/13 | 95/95 |
| Team glyph charges | 0/2 | 0/3 | 0/13 | 95/95 |
| Team glyph end time | 0/2 | 0/3 | 0/13 | 95/95 |
| Tracked unit name | 0/2 | 0/3 | 3/13 | 92/95 |
| Creep name | 0/2 | 0/3 | 3/13 | 95/95 |
| Creep upgrade tier | 0/2 | 0/3 | 3/13 | 95/95 |
| Creep kind | 2/2 | 3/3 | 13/13 | 95/95 |
| Linear launch handle | 2/2 | 3/3 | 13/13 | 95/95 |
| Tracking ability class | 2/2 | 3/3 | 13/13 | 95/95 |

- **Creeps and controlled units** — Check each row before joining on a
  name. In 7.41, match `9051212593` supplied creep names and
  `8974053011` supplied none. Prefer the [creep kind and network
  class](../../reference/models.md#lane-and-siege-creeps-at-a-tick) when
  a name or tier is missing. The three 7.42 games without tracked unit
  names had no tracked unit rows at all.
- **Glyph** — For earlier patches use [building protection](../../reference/models.md#building-protection)
  to check the effect on an individual building. Missing team charges
  do not imply zero charges.
- **Inventory** — Check the unknown-slot mask before treating a slot as
  empty. A purchase can precede delivery.
- **Wards** — 3,374 of 9,287 placements lacked a
  directly resolved placer name. Keep unknown values in historical
  features. The retrospective ward log can include names learned later.
- **Projectiles** — Launches and explicit destroys are events.
  Positions are estimates. A destroy alone cannot establish a hit.
  [Tracking estimates](../../reference/api.md#exporting-historical-state)
  require separate opt-ins at parse and export time.

## What changed with the larger sample?

The 68 baseline games covered 127 hero names. The 45 additions brought
that to all 128 names in the tested catalog. The combined set contains
49 Captains Mode, 50 All Draft and 14 Turbo games. The 18 games before
7.42 all used Captains Mode. The two oldest patch
samples are too small to support broad compatibility claims.

| Games with observed evidence | Baseline (68) | Added (45) | Total |
| --- | ---: | ---: | ---: |
| Bex ability use and named modifier | 0 | 18 | 18 |
| Morphling Replicate use | 1 | 6 | 7 |
| Mirror Image use and Naga illusions | 1 | 5 | 6 |
| Tempest Double use | 1 | 5 | 6 |
| Meepo clone | 3 | 3 | 6 |
| Dominated unit | 14 | 12 | 26 |
| Resolved owner changed during a life | 3 | 2 | 5 |
| Control mask changed during a life | 32 | 21 | 53 |
| Full handle seen in multiple lives | 54 | 31 | 85 |
| Entity index seen with multiple serials | 34 | 29 | 63 |
| Disconnect signal through the cut | 9 | 18 | 27 |
| Reconnect signal through the cut | 8 | 17 | 25 |

For example, match `9165298331` recorded 26 Cosmic Horrors uses and
the modifier `modifier_bex_cosmic_horrors_rooted`. Both are evidence of
activity. They do not pair each cast with a specific victim.

**The tested revision missed Tempest Double.** All six games with recorded casts
also had the modifier in the combat log. Four exported Arc Warden
units only as illusions and two exported no Arc Warden units. None
identified a clone of that hero. Do not infer the double's position,
owner or lifetime from the cast. The six games with explicit clones
all featured Meepo. Later versions distinguish
[Tempest Double](../../reference/models.md#summons-and-illusions-at-a-tick)
using the entity’s persistent modifier.

For units, join on the full handle and `life_start_tick` within a match.
We counted changes between consecutive present records of the same
life when both values were known. A control bit signals permission.
It cannot identify the player who issued an order. Disconnect and reconnect
counts use explicit chat events from the horn through the cut, excluding
departures at the end of a game.

### Projectile concentration

The baseline's two busiest games contributed 37,466 of 54,209 linear
launches. Six games in the expanded set contributed **118,582 of 152,514**
(77.8%). All six recorded uses of Tinker's March of the Machines.
Match `9165317685` alone had 35,340 launches. The counts include
all abilities in each game.
Report per-match results alongside pooled event counts.

We also counted raw packet IDs before filtering by projectile handle.
**No message 622** (linear control-point update) appeared in any of the
126 screened games, covering 170,582 linear launches.
This path still lacks a real replay example. In the 113 retained games,
counts for all seven projectile message types matched the event tables.
We found 1,631,001 tracking launches and just 485 explicit tracking
destroys. These events cannot provide complete flight outcomes.

## Validation by patch

All five configurations passed for each match. The last two columns
compare complete and physically cut files in full mode. A ward check
compares the active set at one distinct placement or end tick in a match.

| Patch | Files | Export queries | Prefix queries | Ward checks |
| --- | ---: | ---: | ---: | ---: |
| 7.39 | 2 | 2,008 | 36 | 283 |
| 7.40 | 3 | 2,875 | 54 | 382 |
| 7.41 | 13 | 13,080 | 234 | 1,806 |
| 7.42 | 95 | 91,123 | 1,710 | 8,913 |

The baseline contributed 64,890 export queries and the additions
contributed 44,196. No ordering errors were found.
We compared 18,306 Arrow IPC and Parquet table pairs containing
664,490,297 rows across the five configurations. Baseline row counts,
query counts and output sizes matched the earlier run on the same code.

Both files in every pair retained their match ID and default replay key
in Arrow batches and Parquet. Explicit keys survived the wards projection.
All 2,034 prefix comparisons, 6,399 exported
ward placements through the cut and 11,384 ward boundary
checks agreed. Enabling tracking estimates left the observed tables
(1,965,679 events) and 14,803 sampled projectile views unchanged.

## Cost per match

The six defaults cover heroes, wards, runes, couriers, buildings and
units. “All observed” adds creeps and projectiles. “Full” also enables
30 Hz hero and courier movement and tracking estimates. The 5 Hz and
15 Hz rows cover heroes and couriers alone.

Time columns show median / p95 wall seconds per file. Write and read
refer to Parquet. Peak is the highest process RSS through the write.
The final column sums compressed bytes across each group, expressed
in MiB.

### Original 68

| Mode | Parse (s) | Write (s) | Read (s) | Peak MiB | Parquet MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default six | 2.45 / 6.14 | 0.41 / 0.70 | 0.07 / 0.15 | 744 | 239.1 |
| All observed | 2.82 / 7.02 | 0.62 / 1.26 | 0.14 / 0.31 | 808 | 831.1 |
| Full, 30 Hz | 2.74 / 6.69 | 0.72 / 1.46 | 0.16 / 0.36 | 821 | 1,174.7 |
| 5 Hz | 2.63 / 5.74 | 0.45 / 0.73 | 0.07 / 0.15 | 711 | 309.9 |
| 15 Hz | 2.24 / 5.84 | 0.49 / 0.86 | 0.09 / 0.19 | 716 | 531.4 |

### Additional 45

| Mode | Parse (s) | Write (s) | Read (s) | Peak MiB | Parquet MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default six | 2.67 / 4.83 | 0.43 / 0.62 | 0.08 / 0.13 | 544 | 166.6 |
| All observed | 3.32 / 5.43 | 0.69 / 1.21 | 0.15 / 0.25 | 603 | 582.1 |
| Full, 30 Hz | 3.26 / 5.47 | 0.80 / 1.29 | 0.19 / 0.31 | 634 | 813.2 |
| 5 Hz | 2.51 / 4.46 | 0.46 / 0.63 | 0.08 / 0.14 | 563 | 215.9 |
| 15 Hz | 2.43 / 4.55 | 0.49 / 0.88 | 0.11 / 0.18 | 570 | 364.8 |

The [tested revision](https://github.com/whanyu1212/gem-dota/commit/4c1a11f0b5010e6a64bcb131eb50228c61706318)
ran as a release wheel under CPython 3.10.22 and PyArrow 25.0.1
on a Compute Engine c3-standard-8 with 32 GiB RAM and an 80 GB SSD.
Six workers shared the machine. Each match and mode started a new
process, largest inputs first within a mode. Parquet was written before
uncompressed Arrow IPC. Reads used a warm cache and a single thread.
Percentiles use nearest rank. File size and match mix differ between
groups, so these timings cannot isolate the cost of a patch change.

## How to interpret the checks

A round trip asks whether the exported histories reproduce
[`match.at(tick=…)`](../../reference/api.md#exporting-historical-state).
The [independent reader](https://github.com/whanyu1212/gem-dota/blob/4c1a11f0b5010e6a64bcb131eb50228c61706318/tests/_state_oracle.py)
shares the parser and public record types with the query. A missing field
can round-trip perfectly. Use the availability counts above to decide
which features to require.

For each file, the [benchmark](https://github.com/whanyu1212/gem-dota/blob/4c1a11f0b5010e6a64bcb131eb50228c61706318/scripts/benchmark_state_export.py)
verified its size, SHA-256 and match ID, wrote Parquet and Arrow IPC,
validated both formats and compared every table. It reconstructed
historical states from Parquet at 96 pseudorandom ticks seeded by match
ID, plus ticks around changes, pauses, the horn and end of file. The
reader also checked ordering. The exact query count varies by mode.

For the separate prefix test, we copied the first `cut_bytes` of each
recording into a file named `cut.dem`. Each cut ends at a complete packet
tick about two thirds of the way through play. We kept the original cuts
for all 68 baseline files. We compared the horn, halfway to the cut, the
last 12 ticks and offsets of 30, 120, 300 and 600 ticks. For wards, we
clipped each lifetime to the cut plus one and compared placements and
active sets at placement and end ticks.

A clean prefix can end without a parse error. Verify the source digest
when completeness matters. Before a match ID arrives, the default replay
key can be null. Supply an explicit key to separate different cuts of the
same match.

## Sources and selection

The frozen `hy-682-v1` selection keeps all 68 baseline matches. We
screened 58 more files and retained 45. We used match IDs and SHA-256
digests to exclude duplicates. The additions favor evidence of specific
mechanics, including domination, ownership changes and projectile-heavy
games. Frequencies describe this sample only.

- The baseline combines 63 indexed games and five additional mirrored
  fixtures. Three of the eight fixtures were already in the index.
- We selected 17 professional games across three earlier patches from
  [Roman Khomutov (wolframko), dota2-replays-raw](https://huggingface.co/datasets/wolframko/dota2-replays-raw/tree/a53803d26576ea86556d5393f1f660522c18f1f7).
  We verified archive members against the published digests and checked
  patch labels against [OpenDota patch dates](https://api.opendota.com/api/constants/patch).
  The source index, curation and packaging are [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
  We selected a subset and computed Gem measurements from the original
  recordings. See the [source notice](https://huggingface.co/datasets/wolframko/dota2-replays-raw/blob/a53803d26576ea86556d5393f1f660522c18f1f7/NOTICE).
- We used [OpenDota](https://www.opendota.com/) to discover recent
  public matches, then screened 41 Valve replays and kept 28. The
  remaining 13 count only toward the packet screen.

The [per-match evidence](coverage.csv) and [per-run measurements](runs.csv)
identify the inputs and cuts. The replay payloads stay outside the repo.
To check a recording you have, verify its digest and use the
[fixture benchmark instructions](../../reference/api.md#reproducing-the-corpus-check)
with a matching manifest entry.

In the coverage file, `msg_*` columns count raw packet messages. A table
name alone counts rows. A `table.field` column counts non-null values,
including zero, false and empty strings. A `.true` suffix counts true
values. `unresolved_ward` counts empty placer names. The evidence tags
summarize qualifying events or histories, and can overlap. In the runs file,
times are in seconds and memory values are process high-water marks
through the named phase.
