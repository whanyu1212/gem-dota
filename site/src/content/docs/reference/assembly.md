# Results Assembly

Assembles extractor output into a `ParsedMatch`.

---

## Generated API

## Module `gem.results.assembly`

Match assembly — wires extractor outputs into a :class:`ParsedMatch`.

Source: [src/gem/results/assembly.py](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/assembly.py#L1)

### Top-level functions

### `build_parsed_match`

```python
def build_parsed_match(parser: ReplayParser | NativeReplayState, player_ext: PlayerExtractor | NativePlayerInputs, obj_ext: ObjectivesExtractor | NativeObjectiveInputs, ward_ext: WardsExtractor | list[WardEvent], courier_ext: CourierExtractor | NativeCourierInputs, draft_ext: DraftExtractor | NativeDraftInputs, combat_agg: _CombatAggregator, all_entries: list[CombatLogEntry], chat_entries: list[ChatEntry], smoke_events: list[SmokeEvent] | None = None, vision_modifier_events: list[VisionModifierEvent] | None = None, neutral_item_finds: list[NeutralItemFoundEvent] | None = None, interval_ext: IntervalExtractor | NativeIntervalInputs | None = None, hero_visibility_events: list[HeroVisibilityEvent] | None = None, vision_modifier_pairing_issues: list[VisionModifierPairingIssue] | None = None, entity_visibility_events: list[EntityVisibilityEvent] | None = None, buyback_spends: list[BuybackSpend] | None = None, chat_event_times: list[_ChatEventTime] | None = None, runes: list[Rune] | None = None, neutral_camp_ext: NeutralCampExtractor | NativeCampInputs | None = None, roster: _Roster | None = None) -> ParsedMatch
```

Assemble a :class:`ParsedMatch` from extractor state after a completed parse.

Source: [src/gem/results/assembly.py:1636](https://github.com/whanyu1212/gem-dota/blob/main/src/gem/results/assembly.py#L1636)
