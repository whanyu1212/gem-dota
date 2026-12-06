# Batch Processing

Batch parsing uses Python worker processes by default. With the native extension
installed, pass `backend="rust"` to parse replays on threads. Rust releases the GIL
during replay ingestion, and the threaded path works from stdin and from scripts
without an `if __name__ == "__main__":` guard.

::: info Memory
`parse_many_to_parquet` writes and discards each replay immediately, keeping memory
bounded by the worker count regardless of batch size. Load one table back across
replays with `read_parquet_table`. `parse_many_to_dataframe` is deprecated: it holds
every parsed match and every table in memory until concatenation.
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
        - parse_many_to_dataframe
      show_source: true

---

## Generated API

## Module `gem.replays.batch`

Bulk replay parsing — process many ``.dem`` files in parallel.

Source: [src/gem/replays/batch.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L1)

### Top-level functions

### `parse_many`

```python
def parse_many(source: str | Path | Sequence[str | Path], *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None, backend: Literal['python', 'rust'] = 'python') -> list[ParseResult]
```

Parse multiple replays in parallel and return a result per replay.

Source: [src/gem/replays/batch.py:176](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L176)

### `parse_many_to_dataframe`

```python
def parse_many_to_dataframe(source: str | Path | Sequence[str | Path], *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None, backend: Literal['python', 'rust'] = 'python') -> dict[str, pd.DataFrame]
```

Parse multiple replays and concatenate results into per-table DataFrames.

Source: [src/gem/replays/batch.py:249](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L249)

### `parse_many_to_parquet`

```python
def parse_many_to_parquet(source: str | Path | Sequence[str | Path], output_dir: str | Path, *, workers: int | None = None, recursive: bool = False, progress: bool = True, timeout: float | None = None, include: Iterable[str] = (), index: bool = False, backend: Literal['python', 'rust'] = 'python') -> list[Path]
```

Parse multiple replays and write each to its own parquet subdirectory.

Source: [src/gem/replays/batch.py:313](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L313)

### `read_parquet_table`

```python
def read_parquet_table(output_dir: str | Path, table: str) -> pd.DataFrame
```

Load one table across every replay written by :func:`parse_many_to_parquet`.

Source: [src/gem/replays/batch.py:460](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L460)

### Top-level classes

### `ParseResult`

```python
class ParseResult
```

Outcome of parsing a single replay.

Source: [src/gem/replays/batch.py:57](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L57)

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

Source: [src/gem/replays/batch.py:71](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L71)

##### `complete`

Signature: `def ParseResult.complete(self) -> bool`

Return ``True`` when parsing succeeded and read the whole replay.

Source: [src/gem/replays/batch.py:76](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/replays/batch.py#L76)
