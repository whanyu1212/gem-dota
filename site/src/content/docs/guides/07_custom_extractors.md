# Custom Extractors

Built-in collectors cover common match analysis needs, and `gem` also lets you attach
custom Python callbacks to `ReplayParser` when you need entity fields or events that
`ParsedMatch` does not collect.

::: info When to use a custom extractor
`gem.parse()` runs decoding, collectors, and post-parse assembly in the bundled Rust
engine (~1.3 s per replay). `ReplayParser` runs the pure-Python parser so your Python
callbacks can inspect live entity state, which is significantly slower.

If what you need is already in `match.combat_log`, `match.players`, or another
`ParsedMatch` field, post-process `gem.parse()` output directly. Write a custom
extractor when you need raw entity fields, custom sampling intervals, or events that
are not exposed on `ParsedMatch`.
:::

## Extension model

A custom extractor is a small stateful class with an `attach(parser)` method.
Instantiate `gem.parser.ReplayParser` directly and register its callbacks in `attach()`.

Available hooks:

- `parser.on_entity(handler)` — `(entity, op)` for entity lifecycle and field updates
- `parser.on_tick_start(handler)` — `(tick,)` at the start of each packet tick
- `parser.on_game_event(name, handler)` — typed Source 1 game events
- `parser.on_combat_log_entry(handler)` — normalized combat log entries
- `parser.on_chat_message(handler)` — all-chat and team-chat messages
- `parser.on_chat_event(handler)` — `CDOTAUserMsg_ChatEvent` user messages
- `parser.on_neutral_item_found(handler)` — neutral item find user messages
- `parser.on_game_start(handler)` — first game tick callback
- `parser.on_game_end(handler)` — final tick callback

There is no required abstract base class — follow the `attach(parser)` convention used
by the built-in Python extractors.

## Minimal extractor example

```python
from __future__ import annotations

from dataclasses import dataclass, field

from gem.parser import ReplayParser
from gem.state.entities import EntityOp


@dataclass
class HeroSpawnExtractor:
    """Collect first-seen hero entity indices."""

    spawns: list[tuple[int, str]] = field(default_factory=list)

    def attach(self, parser: ReplayParser) -> None:
        parser.on_entity(self._on_entity)

    def _on_entity(self, entity, op: EntityOp) -> None:
        if not (op & EntityOp.CREATED):
            return
        cls = entity.get_class_name()
        if "CDOTA_Unit_Hero_" not in cls:
            return
        self.spawns.append((entity.get_index(), cls))
```

## Attaching to the parser

```python
from gem.parser import ReplayParser

parser = ReplayParser("my_replay.dem")

hero_spawns = HeroSpawnExtractor()
hero_spawns.attach(parser)

parser.parse()   # ReplayParser.parse() returns None — read results off the extractor

print(f"Recorded {len(hero_spawns.spawns)} hero creations")
```

::: tip
`ReplayParser` is the low-level driver: you attach extractors and read their
collected state after `parse()`. If you want a fully-assembled `ParsedMatch` back,
use the high-level `gem.parse("my_replay.dem")` instead.
:::

## Pattern used by built-in extractors

Built-in Python extractors follow the same `attach()` style: register parser hooks,
collect state, then expose the result for post-processing.

Practical tips:

- keep callback logic lightweight (entity callbacks run on the hot path),
- guard early with class-name and `EntityOp` bitmask checks,
- store normalized values (ticks, IDs, NPC names) for easier post-processing.

## Debugging custom extractors

If a field lookup returns `None`:

1. confirm the class name and operation (`CREATED`, `UPDATED`, etc.),
2. inspect available fields on a live entity with `entity.to_map()`,
3. check the replay patch/version (Valve schema field names can change across patches).

For lower-level mechanics, see:

- [Entity State](02_entity_state.md)
- [How Proto Parsing Works](../cookbook/proto-parsing-pipeline.md)
- [Entities API Reference](../reference/entities.md)