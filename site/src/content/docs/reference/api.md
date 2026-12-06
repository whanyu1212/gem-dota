# Public API

High-level helpers exposed from `import gem`. The implementation lives in
`gem.api`; `gem.__init__` re-exports this supported package surface.

---

## Generated API

## Module `gem.api`

High-level public API for Dota 2 Source 2 replay parsing.

Source: [src/gem/api.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L1)

### Top-level functions

### `parse`

```python
def parse(path: str | Path) -> ParsedMatch
```

Parse a Dota 2 replay in Rust and assemble structured match data.

Source: [src/gem/api.py:211](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L211)

### `find_player`

```python
def find_player(match: ParsedMatch, hero: str) -> ParsedPlayer | None
```

Look up a player by hero name.

Source: [src/gem/api.py:226](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L226)

### `parse_to_json`

```python
def parse_to_json(path: str | Path, *, analyze: bool = False, indent: int | None = None, sort_keys: bool = False) -> str
```

Parse a replay and return the result as JSON.

Source: [src/gem/api.py:246](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L246)

### `parse_to_dataframe`

```python
def parse_to_dataframe(path: str | Path, *, include: Iterable[str] = ()) -> dict[str, pd.DataFrame]
```

Parse a replay and return flat tabular projections as pandas DataFrames.

Source: [src/gem/api.py:270](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L270)

### `to_parquet`

```python
def to_parquet(match: ParsedMatch, output_dir: str | Path, *, include: Iterable[str] = (), index: bool = False) -> list[Path]
```

Export DataFrame projections for a parsed match to parquet files.

Source: [src/gem/api.py:305](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L305)

### `parse_to_parquet`

```python
def parse_to_parquet(path: str | Path, output_dir: str | Path, *, include: Iterable[str] = (), index: bool = False) -> list[Path]
```

Parse a replay and export DataFrame projections to parquet files.

Source: [src/gem/api.py:347](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L347)
