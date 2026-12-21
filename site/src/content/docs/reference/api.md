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
def parse(path: str | Path, *, state: bool | StateConfig = False) -> ParsedMatch
```

Parse a Dota 2 replay in Rust and assemble structured match data.

Source: [src/gem/api.py:219](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L219)

### `find_player`

```python
def find_player(match: ParsedMatch, hero: str) -> ParsedPlayer | None
```

Look up a player by hero name.

Source: [src/gem/api.py:239](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L239)

### `parse_to_json`

```python
def parse_to_json(path: str | Path, *, analyze: bool = False, include_combat_log: bool = True, include_entity_visibility: bool = True, indent: int | None = None, sort_keys: bool = False) -> str
```

Parse a replay and return the result as JSON.

Source: [src/gem/api.py:259](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L259)

### `parse_to_dataframe`

```python
def parse_to_dataframe(path: str | Path, *, include: Iterable[str] = (), tables: Iterable[str] | None = None) -> dict[str, pd.DataFrame]
```

Parse a replay and return flat tabular projections as pandas DataFrames.

Source: [src/gem/api.py:297](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L297)

### `to_parquet`

```python
def to_parquet(match: ParsedMatch, output_dir: str | Path, *, include: Iterable[str] = (), tables: Iterable[str] | None = None, index: bool = False) -> list[Path]
```

Export DataFrame projections for a parsed match to parquet files.

Source: [src/gem/api.py:346](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L346)

### `parse_to_parquet`

```python
def parse_to_parquet(path: str | Path, output_dir: str | Path, *, include: Iterable[str] = (), tables: Iterable[str] | None = None, index: bool = False) -> list[Path]
```

Parse a replay and export DataFrame projections to parquet files.

Source: [src/gem/api.py:392](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/api.py#L392)
