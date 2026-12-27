# Validate historical state on demand

Use this before merging a parser or export change when you need a larger
sample than the local fixtures. It compares two commits on a single temporary
Compute Engine VM. It has no schedule or cloud CI job. Only the manifest,
source bundle and compact results pass through the controller. Replays and
per-match exports stay on the VM.

## Run

Use a clean checkout on macOS or Linux with Git, uv, Python 3.10 and an
authenticated gcloud CLI. Set `CLOUDSDK_CORE_PROJECT` and `GEM_CORPUS_BUCKET`
(the latter in `gs://bucket-name` form), or pass `--project` and `--bucket`.

1. Fetch the intended base and commit your candidate. Review both revisions
   and the checkout running the command. The VM executes their build scripts
   and Python code with access to the corpus. Use only trusted inputs.
2. Preview the resolved commits and modes locally. This step needs no cloud
   connection and does not check object availability.

   ```bash
   uv run --no-project --python 3.10 python scripts/validate_state_corpus.py \
     --baseline origin/main --candidate HEAD --corpus hy-682-v1
   ```

3. To incur compute and disk charges, explicitly select GCE and give a **new**
   output directory. Keep this terminal running through cleanup.

   ```bash
   uv run --no-project --python 3.10 python scripts/validate_state_corpus.py \
     --baseline origin/main --candidate HEAD --corpus hy-682-v1 \
     --backend gce --output /tmp/gem-state-run-1
   ```

The controller resolves local Git refs once. It sends the build inputs from
each commit and the benchmark, independent reader and staging code from
`HEAD` via `git archive`. Uncommitted parser edits are excluded. Both commits
must support these state APIs and the current wheel build layout.

The operator needs manifest read access, SSH/SCP access, permission to use
the VM service account and permission to create, list and delete instances
and inspect disks. Use a project with a least-privilege default Compute
Engine service account that can read the replay objects. The VM requests
the `storage-ro` scope. It needs outbound access to Ubuntu, Rust, uv, Python
packages and Cloud Storage. The Ubuntu image, Rust and bootstrap tools can
change between runs. Both builds use their own lockfiles and Python 3.10
release environments on the same host.

The defaults are `--zone us-central1-a`, `--machine-type c3-standard-22`,
16 parallel pairs and one 80 GB SSD boot disk. `c3-standard-8` runs six
pairs concurrently and may hit the time limit. The setup and validation
command has 50 minutes total, including up to 2,200 seconds for staging and
checks. On completion, error, Ctrl-C or SIGTERM, the controller checks the
run label and available instance ID, requests deletion and checks for a
remaining VM or disk. If creation was interrupted, it polls for a late
instance and flags an unconfirmed outcome if none appears. A one-hour maximum VM lifetime with termination action
`DELETE` and an auto-delete disk cover loss of the controller. If cleanup
fails, inspect the printed instance name and disk in the specified project
and zone. Confirm ownership before any manual deletion.

## What a pass means

The controller checks the pinned SHA-256, version and size before provisioning.
The default `hy-682-v1` has 113 replays. Select `--corpus hy-728-v1` for
the same 113 plus 14 Bex & Bogg matches. On the VM each archive and resulting
replay must match its recorded size and SHA-256. Each replay runs in five
configurations per build. The larger replays start first and the first build
alternates between pairs.

| Mode | State configuration |
| --- | --- |
| `six` | Six default layers |
| `observed` | All layers without movement sampling or tracking estimates |
| `5hz`, `15hz` | Heroes and couriers with movement sampling |
| `30hz` | All layers including 30 Hz movement, tracking estimates off |

Add **`--include-estimates`** to replace only the last mode with `full`.
It explicitly enables tracking estimates at parse and export. Run twice
with different output directories to compare both 30 Hz configurations.

Each build checks replay identity and completion, Arrow IPC against Parquet,
row ordering and historical queries reconstructed from the tables against
`match.at(tick=...)`. Ticks include deterministic random samples, state
changes and boundaries. In the last mode a neutral filename holds an actual
byte prefix. The partial parse must have the expected match ID and end tick,
and match the full parse at 18 ticks including the horn and cut. This checks
sampled agreement with gem's causal API. It cannot establish engine truth or
prove equality at every tick.

Across builds the worker compares decoded Parquet tables including row
order, values and types. It ignores storage encoding and Arrow schema
metadata. The exported `state_metadata.gem_version` column is data, so a
version bump alone flags that table in every pair. Review deliberate changes
separately. Temporary exports are discarded after each pair.

## Read the local results

- `plan.json` records the commits, manifest digest, modes and resource settings.
- `results.json` contains each build's checks, mismatch counts, prefix ticks
  with differences, table counts, timings and sizes for completed batches.
  Up to eight oracle differences per run include the tick and field path.
  Expected and actual replay values stay on the VM.
- `pairs.csv` contains one row per match and mode with candidate minus
  baseline deltas. `README.md` summarizes coverage, failures and medians.

A GCE run exits zero only for a complete passing batch with successful
cleanup. A nonzero exit can indicate a difference, invalid inputs, incomplete
results or an infrastructure failure. Check stderr and any available files.
A failed run can leave only a plan. Use a fresh directory to retry.
Keep reports private since they include match IDs and cloud configuration.

Timings cover parse, Parquet and IPC writes, reads, comparison and query
verification. Peak RSS is the per-process high-water mark through these
phases. Staging, builds, physical prefix checks and cross-build comparisons
are outside those measurements. Timing deltas are informational. Repeat a
suspected regression under comparable load before drawing conclusions.

For a different trusted corpus, pass a new `--corpus` version and its
independently recorded `--manifest-sha256`. The schema-v1 manifest lives at
`corpus/versions/<version>/manifest.json` in the bucket. Each match needs a
unique ID and replay digest, patch, filenames, archive and replay sizes and
digests, horn and end ticks, and a verified physical cut offset and tick.
See `_validate_match` in [the controller](../scripts/validate_state_corpus.py)
for accepted paths and fields. Check that the corpus fits the disk and time
budget before running.

## Per-hero coverage

Add `--hero-coverage` to the same command for complete five-a-side matches
with ten distinct picks. Only the last mode uses this check. It reuses each
build's parsed match and validated Parquet tables after the timed phases.
There is no extra parse, scheduled job or change to the library defaults.

The worker checks draft, roster and catalog identity. It queries 41 evenly
spaced replay ticks from horn through end, including both endpoints. It
checks the spectator slot and compares the opposing team's visibility with
the corresponding spectator visibility bit. Registered aliases
must select the same hero as the player slot in the candidate. This permits
a baseline that predates an alias fix. To cover another hero, add its
alternate names to `ALIASES` in [the collector](../scripts/_state_heroes.py).

`heroes.csv` sums the candidate counters by observed NPC key. `matches`
counts picks and `checks` counts sampled ticks. The six history columns
from `heroes` through `modifiers` count export rows. `casts` sums the
player's ability uses, including helper actions and copied abilities.
`damage` is the player's hero damage. Zero casts or damage, missing movement
samples, unknown visibility and missing sightings can all be legitimate.

Missing player samples, upgrade records, history tables for a player, required
spectator fields or learned abilities fail the check. Empty cooldown and
modifier collections count as available. A current sighting while hidden or
unknown also fails. This check leaves enemy vitals disabled. Inspect
`results.json` for per-match counters when the two builds differ. Differences
fail the comparison except for repaired alias failures. A passing report
measures observed opportunities and API agreement. It cannot establish
coverage of unplayed heroes, unused mechanics or every tick.

## Bex & Bogg regression checks

Add `--bex-mechanics` to include `--hero-coverage` and check both builds
after timing in the final mode. For the expanded set, run

```bash
uv run --no-project --python 3.10 python scripts/validate_state_corpus.py \
  --baseline origin/main --candidate HEAD --corpus hy-728-v1 \
  --bex-mechanics --backend gce --output /tmp/gem-state-127
```

Both versions use the [18 original picks](bex-hy-682-v1.csv) from build
7053 and the same 95 negative controls, including two bans. The controls
must have zero Bex evidence. Only `hy-728-v1` adds the [14 new picks](bex-hy-728-v1.csv)
and their additional copied-spell columns. The new games are mode 22 on
7.42 builds 7050, 7057 and 7058. Two are league games. This sample does
not cover Captains Mode picks or a later patch. For unreviewed corpora
use `--hero-coverage` alone.

Under `corpus/versions/hy-728-v1/` in the private bucket, `manifest.json`
lists all 127 matches, preserving the original object paths and hashes.
`supplement.json` lists just the 14 additions with their source and build,
and pins the parent manifest. The original screening files and checksums
are under `evidence/`. Their preview paths describe staging. Use the
versioned manifest to locate the promoted archives.

The [tick checks](../scripts/_state_bex_cases.py) cover three transitions
from Scepter item to consumed modifier, overlapping Tendrils, simultaneous
and near-simultaneous copied casts, Morphling with Shard, and a Lesser
Horror changing owner within one life. A normal Horror end followed by
two Lesser starts records timing only. Match 9172101051 has two windows
around uncompleted casting phases from the source audit. The validator
checks for a stray cast or summon there. It cannot identify why a phase
ended. In 9172103960 two Tendrils have no recorded damage, slow or kills.
In 9170903340 the cast at tick 89398 has three attributed deaths despite
no damage or slow. These distinctions prevent labeling a quiet cast as a
confirmed miss.

Read `bex.csv` for candidate values by match. Zero in a first-tick column
means no such observation in that replay. The report names differing
fields and `results.json` retains the counters for each build. Inspect the
replay before revising an expectation, even if both builds agree.

- Columns starting with `bex_`, `rubick_` or `morphling_` count ability
  events by caster. Only Grasp casts have named targets here. Hero-flagged
  casts must agree with each player's totals, including copied spells. A cast level can lead a sampled
  level (`level_lag`). Check agreement again 30 ticks later without
  backfilling the earlier sample.
- `item` and `consumed` count Tendril casts with inventory or consumed
  modifier evidence at the cast tick. Match 9165348656 has both paths
  at different times. `shard` is the end-of-match player flag.
  `normal`, `lesser` and `tendril` count distinct unit lives. A Lesser
  Horror in a Shard game does not identify the parent that split.
- Modifier columns use the suffix after `modifier_bex_` and count starts
  on canonical heroes across all casters. Keep Grasp latch and pull,
  transformation and active form, Shriek Stop casts and radial effects,
  and Engorge victim and ejection observations separate. Their counts
  need not match. Avoid inferring forced targets, barrier amounts or paths.
- `writes` includes refreshes. Compare every payload with spectator
  state, require a single payload per instance, and check disappearance
  at clear or replacement (`ends`).
  An early intrinsic precedes the first hero sample in each pick
  (`early`). Check it at that first sample. `stacks` counts explicit
  Madness tracker values including zero. `stack_change` records whether
  two successive explicit values differed within one instance.
  `tracker_ends` counts observed resets, with no assumption about expiry
  or dispel. These checks share the parser and cannot prove engine truth.
