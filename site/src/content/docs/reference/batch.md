# Batch Processing

`parse_many()` runs the Rust engine on worker threads and releases the GIL
during replay ingestion and post-parse assembly. `parse_many_to_parquet()` runs
each replay's parse and Parquet export inside dedicated worker subprocesses when
`workers > 1` (breaking the Python GIL wall across PyO3 model materialization
and DataFrame/Parquet construction), and executes in-process when `workers == 1`.
Both work from stdin and from scripts without a `__main__` guard.

## Historical state across replays

Pass `state=True` to `gem.parse_many()` to query heroes, wards, runes and
couriers, buildings and units with `result.match.at()`. As with `gem.parse()`, you can select just
the layers you need. For example, inspect each [courier's cargo](models.md#courier-health-and-deliveries)
at the first courier death in each replay.

```python
import gem

config = gem.StateConfig.from_layers(
    "couriers"
)
results = gem.parse_many(
    "replays/", state=config
)
for result in results:
    match = result.match
    if match is None:
        print(result.error)
        continue
    if not match.courier_deaths:
        continue
    death = match.courier_deaths[0]
    world = match.at(tick=death.tick)
    print(result.path, world.tick)
    for c in world.couriers:
        print(c.handle, c.inventory)
```

Results arrive in completion order. An invalid `state` argument raises before
workers start. A replay that fails to open has its own `result.error`. To save the index histories, call
[`gem.write_state_parquet()`](api.md#exporting-historical-state) on each indexed match
with a new directory per replay. A partial match can still have an index. Check `result.complete` if you need a whole replay.

::: info Memory
Each returned match keeps its own index after the workers finish. For large
batches, limit the layers or process smaller groups of files. Omitting `state`
or passing `False` skips indexing. The index stays out of JSON and dictionary exports.

`parse_many_to_parquet` writes and discards each replay immediately, keeping memory
bounded by the worker count regardless of batch size. Load one table back across
replays with `read_parquet_table`.
:::

::: tip Parquet dependency
Parquet output requires an optional engine. Install `pyarrow` (recommended):
```bash
pip install pyarrow
```
:::

---

## Generated API

## Module `gem.replays.batch`

Bulk replay parsing — process many ``.dem`` files in parallel.

Source: [src/gem/replays/batch.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L1)

### Top-level functions

### `parse_many`

```python
def parse_many(source: str | Path | Sequence[str | Path], *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None, state: bool | StateConfig = False) -> list[ParseResult]
```

Parse multiple replays in parallel and return a result per replay.

Source: [src/gem/replays/batch.py:632](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L632)

### `parse_many_to_parquet`

```python
def parse_many_to_parquet(source: str | Path | Sequence[str | Path], output_dir: str | Path, *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None, include: Iterable[str] = (), tables: Iterable[str] | None = None, index: bool = False) -> list[Path]
```

Parse multiple replays and write each to its own parquet subdirectory.

Source: [src/gem/replays/batch.py:714](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L714)

### `read_parquet_table`

```python
def read_parquet_table(output_dir: str | Path, table: str) -> pd.DataFrame
```

Load one table across every replay written by :func:`parse_many_to_parquet`.

Source: [src/gem/replays/batch.py:876](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L876)

### Top-level classes

### `ParseResult`

```python
class ParseResult
```

Outcome of parsing a single replay.

Source: [src/gem/replays/batch.py:72](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L72)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `path` | `Path` | `-` |
| `match` | `ParsedMatch \| None` | `-` |
| `error` | `Exception \| None` | `-` |

#### Properties

##### `ok`

Signature: `def ParseResult.ok(self) -> bool`

Return ``True`` when parsing succeeded.

Source: [src/gem/replays/batch.py:86](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L86)

##### `complete`

Signature: `def ParseResult.complete(self) -> bool`

Return ``True`` when parsing succeeded and read the whole replay.

Source: [src/gem/replays/batch.py:91](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L91)
