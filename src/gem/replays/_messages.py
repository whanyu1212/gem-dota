"""Turn replay notifications into the Python result records."""

from __future__ import annotations

from typing import TYPE_CHECKING

from gem.catalog import item_key_by_id
from gem.results.models import NeutralItemFoundEvent

if TYPE_CHECKING:
    from gem.proto.dota_usermessages_pb2 import CDOTAUserMsg_FoundNeutralItem


def neutral_item_found_event(
    tick: int, message: CDOTAUserMsg_FoundNeutralItem
) -> NeutralItemFoundEvent:
    """Resolve the item and enhancement keys in a neutral-item notification."""
    return NeutralItemFoundEvent(
        tick=tick,
        player_id=message.player_id,
        item_ability_id=message.item_ability_id,
        item_key=item_key_by_id(message.item_ability_id) or "",
        item_tier=message.item_tier,
        tier_item_count=message.tier_item_count,
        enhancement_ability_id=message.enhancement_ability_id,
        enhancement_key=item_key_by_id(message.enhancement_ability_id) or "",
        enhancement_level=message.enhancement_level,
        trinket_level=message.trinket_level,
    )
