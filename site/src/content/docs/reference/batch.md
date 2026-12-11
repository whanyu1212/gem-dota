# Batch Processing

`parse_many()` runs the Rust engine on worker threads and releases the GIL
during replay ingestion and post-parse assembly. `parse_many_to_parquet()` runs
each replay's parse and Parquet export inside dedicated worker subprocesses when
`workers > 1` (breaking the Python GIL wall across PyO3 model materialization
and DataFrame/Parquet construction), and executes in-process when `workers == 1`.
Both work from stdin and from scripts without a `__main__` guard.

::: info Memory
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

    options:
      members:
        - ParseResult
        - parse_many
        - parse_many_to_parquet
        - read_parquet_table
      show_source: true

---

## Generated API

## Module `gem.replays.batch`

Bulk replay parsing — process many ``.dem`` files in parallel.

Source: [src/gem/replays/batch.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L1)

### Top-level functions

### `parse_many`

```python
def parse_many(source: str | Path | Sequence[str | Path], *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None) -> list[ParseResult]
```

Parse multiple replays in parallel and return a result per replay.

Source: [src/gem/replays/batch.py:629](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L629)

### `parse_many_to_parquet`

```python
def parse_many_to_parquet(source: str | Path | Sequence[str | Path], output_dir: str | Path, *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None, include: Iterable[str] = (), tables: Iterable[str] | None = None, index: bool = False) -> list[Path]
```

Parse multiple replays and write each to its own parquet subdirectory.

Source: [src/gem/replays/batch.py:701](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L701)

### `read_parquet_table`

```python
def read_parquet_table(output_dir: str | Path, table: str) -> pd.DataFrame
```

Load one table across every replay written by :func:`parse_many_to_parquet`.

Source: [src/gem/replays/batch.py:863](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L863)

### Top-level classes

### `ParseResult`

```python
class ParseResult
```

Outcome of parsing a single replay.

Source: [src/gem/replays/batch.py:70](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L70)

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

Source: [src/gem/replays/batch.py:84](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L84)

##### `complete`

Signature: `def ParseResult.complete(self) -> bool`

Return ``True`` when parsing succeeded and read the whole replay.

Source: [src/gem/replays/batch.py:89](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L89)
