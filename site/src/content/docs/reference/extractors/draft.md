# Draft Extractor

Hero pick and ban events with resolution.

---

## Generated API

## Module `gem.extractors.draft`

Draft / hero pick extractor for Dota 2 replays.

Source: [src/gem/extractors/draft.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/extractors/draft.py#L1)

### Top-level functions

### `resolve_pick_team`

```python
def resolve_pick_team(event: DraftEvent, players: list[ParsedPlayer]) -> int
```

Resolve the team (2=Radiant, 3=Dire, or 0=unattributed) for a draft event.

Source: [src/gem/extractors/draft.py:125](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/extractors/draft.py#L125)

### Top-level classes

### `DraftEvent`

```python
class DraftEvent
```

A single hero ban or pick in the draft.

Source: [src/gem/extractors/draft.py:103](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/extractors/draft.py#L103)

#### Dataclass fields

| Name | Type | Default |
|---|---|---|
| `tick` | `int` | `-` |
| `slot_index` | `int` | `-` |
| `hero_id` | `int` | `-` |
| `hero_name` | `str` | `-` |
| `is_pick` | `bool` | `-` |
| `team` | `int` | `0` |

### `DraftExtractor`

```python
class DraftExtractor
```

Detects hero picks and bans from ``CDOTAGamerulesProxy`` and ``CDOTA_PlayerResource``.

Source: [src/gem/extractors/draft.py:164](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/extractors/draft.py#L164)

#### Methods

##### `attach`

Signature: `def DraftExtractor.attach(self, parser: ReplayParser) -> None`

Register callbacks with the parser.

Source: [src/gem/extractors/draft.py:208](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/extractors/draft.py#L208)

##### `finalize`

Signature: `def DraftExtractor.finalize(self) -> None`

Re-resolve all hero names using the fully-populated live map.

Source: [src/gem/extractors/draft.py:390](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/extractors/draft.py#L390)
