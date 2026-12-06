"""Check that the public parser includes native neutral-item messages."""

import gem
from tests.test_native_core_messages import _synthetic_messages


def test_parse_collects_neutral_items(tmp_path):
    path = tmp_path / "neutral-items.dem"
    path.write_bytes(_synthetic_messages())

    match = gem.parse(path)

    assert match.neutral_item_finds == [
        gem.NeutralItemFoundEvent(
            tick=2,
            player_id=6,
            item_ability_id=1861,
            item_key="stonefeather_satchel",
            item_tier=4,
            tier_item_count=2,
            enhancement_ability_id=1865,
            enhancement_key="enhancement_vital",
            enhancement_level=1,
            trinket_level=1,
        )
    ]
