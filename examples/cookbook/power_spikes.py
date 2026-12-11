"""Cookbook recipe: Power-spike item conversion and neutral item timings.

Joins ``ParsedPlayer.purchase_log`` (Blink Dagger, Black King Bar, Aghanim's
Scepter / Blessing, and Aghanim's Shard completions) with ``ParsedMatch.fights``,
non-illusion hero combat participation, enemy structures / boss kills, and
``ParsedMatch.neutral_item_finds`` over pause-aware game-clock windows.

Run on one replay or a folder of them:

    python examples/cookbook/power_spikes.py match.dem
    python examples/cookbook/power_spikes.py replays/*.dem
"""

from __future__ import annotations

import sys

import pandas as pd

import gem

WINDOW_S = 180

SPIKE_ITEMS: dict[str, str] = {
    "item_blink": "blink",
    "item_black_king_bar": "bkb",
    "item_ultimate_scepter": "scepter",
    "item_ultimate_scepter_2": "scepter",
    "item_aghanims_shard": "shard",
}

SPIKE_ORDER = ("blink", "bkb", "scepter", "shard")

SPIKE_COLUMNS = [
    "match_id",
    "time",
    "timing_s",
    "team",
    "hero",
    "item",
    "fight",
    "fight_delay_s",
    "fight_winner",
    "won_fight",
    "objective",
]

NEUTRAL_COLUMNS = [
    "match_id",
    "time",
    "timing_s",
    "team",
    "hero",
    "tier",
    "item",
    "enhancement",
]


def _team_label(team: int) -> str:
    return "radiant" if team == 2 else "dire"


def _short_hero(name: str) -> str:
    return name.removeprefix("npc_dota_hero_")


def _format_mmss(seconds: int) -> str:
    sign = "-" if seconds < 0 else ""
    total = abs(seconds)
    return f"{sign}{total // 60}:{total % 60:02d}"


def _hero_in_fight(match: gem.ParsedMatch, hero: str, fight: gem.Fight) -> bool:
    """Whether ``hero`` itself (not a summon or illusion) participated in ``fight``."""
    for entry in match.combat_log:
        if entry.tick < fight.start_tick:
            continue
        if entry.tick > fight.end_tick:
            break
        if (
            entry.log_type not in ("DAMAGE", "HEAL", "DEATH")
            or not entry.target_is_hero
            or entry.target_is_illusion
        ):
            continue
        if (
            entry.attacker_name == hero
            and entry.attacker_is_hero
            and not entry.attacker_is_illusion
        ):
            return True
        if entry.target_name == hero:
            return True
    return False


def _team_objectives(match: gem.ParsedMatch) -> dict[int, list[tuple[int, str]]]:
    """Collect (tick, kind) for structures and bosses credited to each team."""
    hero_to_team = {p.hero_name: p.team for p in match.players if p.hero_name}
    pid_to_team = {p.player_id: p.team for p in match.players}
    objs: dict[int, list[tuple[int, str]]] = {2: [], 3: []}

    for tower in match.towers:
        if tower.team in (2, 3):
            objs[3 if tower.team == 2 else 2].append((tower.tick, "tower"))
    for rax in match.barracks:
        if rax.team in (2, 3):
            objs[3 if rax.team == 2 else 2].append((rax.tick, "barracks"))
    for rosh in match.roshans:
        team = rosh.killer_team
        if team not in (2, 3):
            team = hero_to_team.get(rosh.killer_source) or hero_to_team.get(rosh.killer)
        if team in (2, 3):
            objs[team].append((rosh.tick, "roshan"))
    for tormentor in match.tormentors:
        team = tormentor.killer_team
        if team not in (2, 3):
            team = pid_to_team.get(tormentor.killer_player_id) or hero_to_team.get(tormentor.killer)
        if team in (2, 3):
            objs[team].append((tormentor.tick, "tormentor"))

    for team in (2, 3):
        objs[team].sort()
    return objs


def spike_table(match: gem.ParsedMatch, *, window_s: int = WINDOW_S) -> pd.DataFrame:
    """Return one row per first power-spike completion per player, joined with next fight and objective."""
    clock = match.game_clock
    if clock is None:
        return pd.DataFrame(columns=SPIKE_COLUMNS)

    team_objs = _team_objectives(match)
    rows: list[tuple[int, dict[str, object]]] = []

    for player in match.players:
        if player.team not in (2, 3) or not player.hero_name:
            continue
        team_name = _team_label(player.team)
        seen: set[str] = set()
        for entry in player.purchase_log:
            item = SPIKE_ITEMS.get(entry.value_name)
            if item is None or item in seen:
                continue
            seen.add(item)
            buy_s = clock.game_seconds_at(entry.tick)
            if buy_s is None:
                continue

            fight_idx: int | None = None
            fight_delay_s: int | None = None
            fight_winner: str | None = None
            won_fight: bool | None = None
            for idx, fight in enumerate(match.fights, start=1):
                if fight.start_tick < entry.tick:
                    continue
                fight_s = clock.game_seconds_at(fight.start_tick)
                if fight_s is None or fight_s - buy_s > window_s:
                    break
                if _hero_in_fight(match, player.hero_name, fight):
                    fight_idx = idx
                    fight_delay_s = fight_s - buy_s
                    fight_winner = fight.winner
                    if fight.winner in ("radiant", "dire"):
                        won_fight = fight.winner == team_name
                    break

            objective: str | None = None
            for obj_tick, obj_kind in team_objs[player.team]:
                if obj_tick < entry.tick:
                    continue
                obj_s = clock.game_seconds_at(obj_tick)
                if obj_s is not None and obj_s - buy_s <= window_s:
                    objective = obj_kind
                break

            rows.append(
                (
                    entry.tick,
                    {
                        "match_id": match.match_id,
                        "time": clock.format_tick(entry.tick),
                        "timing_s": buy_s,
                        "team": team_name,
                        "hero": _short_hero(player.hero_name),
                        "item": item,
                        "fight": fight_idx,
                        "fight_delay_s": fight_delay_s,
                        "fight_winner": fight_winner,
                        "won_fight": won_fight,
                        "objective": objective,
                    },
                )
            )

    rows.sort(key=lambda pair: pair[0])
    frame = pd.DataFrame([row for _, row in rows], columns=SPIKE_COLUMNS)
    if not frame.empty:
        frame["fight"] = frame["fight"].astype("Int64")
        frame["fight_delay_s"] = frame["fight_delay_s"].astype("Int64")
    return frame


def neutral_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Return one row per crafted neutral item in ``match.neutral_item_finds``."""
    clock = match.game_clock
    if clock is None or not match.neutral_item_finds:
        return pd.DataFrame(columns=NEUTRAL_COLUMNS)

    by_pid = {player.player_id: player for player in match.players}
    rows: list[tuple[int, dict[str, object]]] = []

    for event in match.neutral_item_finds:
        owner = by_pid.get(event.player_id)
        if owner is None or owner.team not in (2, 3):
            continue
        timing_s = clock.game_seconds_at(event.tick)
        if timing_s is None:
            continue
        rows.append(
            (
                event.tick,
                {
                    "match_id": match.match_id,
                    "time": clock.format_tick(event.tick),
                    "timing_s": timing_s,
                    "team": _team_label(owner.team),
                    "hero": _short_hero(owner.hero_name),
                    "tier": event.item_tier + 1,
                    "item": event.item_key,
                    "enhancement": event.enhancement_key.removeprefix("enhancement_"),
                },
            )
        )

    rows.sort(key=lambda pair: pair[0])
    return pd.DataFrame([row for _, row in rows], columns=NEUTRAL_COLUMNS)


def summarize_spikes(
    spikes: pd.DataFrame, neutrals: pd.DataFrame, *, window_s: int = WINDOW_S
) -> str:
    """Return a concise conversion summary for power-spike purchases and neutral tiers."""
    if spikes.empty and neutrals.empty:
        return "No power-spike purchases or neutral item crafts found."

    lines: list[str] = []
    if not spikes.empty:
        n_matches = int(spikes["match_id"].nunique())
        fought = spikes["fight_delay_s"].notna()
        decided = spikes["won_fight"].notna()
        won = spikes["won_fight"] == True  # noqa: E712
        obj = spikes["objective"].notna()
        lines.append(
            f"{len(spikes)} power-spike completions across {n_matches} "
            f"match{'es' if n_matches != 1 else ''} "
            f"({int(fought.sum())} fought within {window_s} s, "
            f"won {int(won.sum())} of {int(decided.sum())} decided fights, "
            f"{int(obj.sum())} followed by an objective):"
        )
        for item in SPIKE_ORDER:
            sub = spikes[spikes["item"] == item]
            if sub.empty:
                continue
            med_s = round(float(sub["timing_s"].median()))
            sub_fought = int(sub["fight_delay_s"].notna().sum())
            sub_dec = int(sub["won_fight"].notna().sum())
            sub_won = int((sub["won_fight"] == True).sum())  # noqa: E712
            sub_obj = int(sub["objective"].notna().sum())
            win_pct = f"{100.0 * sub_won / sub_dec:5.1f}%" if sub_dec else "  n/a"
            lines.append(
                f"  {item:7s}: {len(sub):2d} completions (median {_format_mmss(med_s):>5s}), "
                f"fought {sub_fought:2d}/{len(sub):2d}, won {sub_won:2d}/{sub_dec:2d} ({win_pct}), "
                f"objective {sub_obj:2d}/{len(sub):2d}"
            )

    if not neutrals.empty:
        lines.append(f"Neutral crafts ({len(neutrals)} total):")
        for tier, grp in neutrals.groupby("tier"):
            med_s = round(float(grp["timing_s"].median()))
            top_item = str(grp["item"].value_counts().index[0])
            enh = grp["enhancement"][grp["enhancement"] != ""]
            top_enh = str(enh.value_counts().index[0]) if not enh.empty else "none"
            lines.append(
                f"  Tier {int(tier)}: {len(grp):2d} crafts (median {_format_mmss(med_s):>5s}), "
                f"top item {top_item}, top enhancement {top_enh}"
            )

    return "\n".join(lines)


def main(argv: list[str]) -> None:
    if not argv:
        sys.exit("usage: python examples/cookbook/power_spikes.py <replay.dem> [...]")

    if len(argv) == 1:
        matches = [gem.parse(argv[0])]
    else:
        matches = [result.match for result in gem.parse_many(argv) if result.match is not None]

    spike_frames = [f for f in (spike_table(match) for match in matches) if not f.empty]
    neutral_frames = [f for f in (neutral_table(match) for match in matches) if not f.empty]
    spikes = (
        pd.concat(spike_frames, ignore_index=True)
        if spike_frames
        else pd.DataFrame(columns=SPIKE_COLUMNS)
    )
    neutrals = (
        pd.concat(neutral_frames, ignore_index=True)
        if neutral_frames
        else pd.DataFrame(columns=NEUTRAL_COLUMNS)
    )

    if not spikes.empty:
        shown = [
            "match_id", "time", "team", "hero", "item",
            "fight", "fight_delay_s", "fight_winner", "objective",
        ]  # fmt: skip
        print(spikes[shown].to_string(index=False))
        print()
    print(summarize_spikes(spikes, neutrals))


if __name__ == "__main__":
    main(sys.argv[1:])
